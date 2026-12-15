//! Keeps what each Claude terminal's transcript says fresh (see
//! `crate::agent_insight`): the server wakes every couple of seconds while a
//! Claude agent runs, rereads only transcripts that changed, and reports a
//! change so clients get a new snapshot. A Codex terminal's own session log
//! is kept fresh the same way (`crate::codex_context`). The logins' usage
//! records and the Codex CLI's limits are reread on a slower cadence.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::App;
use crate::agent_insight::{AgentInsightState, LimitHit, LoginStatus, UsageRecords, UsageWindow};
use crate::api::schema::{AgentInsightInfo, AgentInsightLimit, AgentInsightLimitKind};
use crate::codex_limits::{CodexLimits, CodexLimitsReader};

const REFRESH_EVERY: Duration = Duration::from_secs(2);
/// While an asked-for exit or a continue waits, the server checks this often.
const FOLLOWUP_EVERY: Duration = Duration::from_millis(250);
/// A working agent's transcript grows all the time; read it at most this often.
const WORKING_REREAD: Duration = Duration::from_secs(5);
/// How long a session whose transcript was not found waits for the next search.
const SEARCH_AGAIN: Duration = Duration::from_secs(30);
const USAGE_REREAD: Duration = Duration::from_secs(30);
const LOGINS_REREAD: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub(crate) struct AgentInsightTimers {
    pub(crate) next_refresh: Option<Instant>,
    /// Where each Claude session's waiting record lives (`<session id>.json`).
    pub(crate) waiting_dir: PathBuf,
    last_reread: Option<Instant>,
    logins: Vec<String>,
    logins_read_at: Option<Instant>,
    usage_records: UsageRecords,
    usage_records_read_at: Option<Instant>,
    codex_limits: CodexLimitsReader,
    /// Where Codex keeps its session logs; `$CODEX_HOME`, else `~/.codex`,
    /// when unset.
    pub(crate) codex_home: Option<PathBuf>,
}

impl AgentInsightTimers {
    pub(crate) fn new(waiting_dir: PathBuf) -> Self {
        Self {
            waiting_dir,
            ..Self::default()
        }
    }
}

pub(crate) fn waiting_dir_from_config(config: &crate::config::Config) -> PathBuf {
    crate::worktree::expand_tilde_path(&config.session.agent_waiting_dir)
}

impl App {
    /// The transcript a Claude session's hook reported for this pane.
    pub(crate) fn note_agent_transcript(
        &mut self,
        ws_idx: usize,
        pane_id: crate::layout::PaneId,
        session_id: &str,
        path: PathBuf,
    ) {
        let Some(terminal) = self.terminal_of_pane_mut(ws_idx, pane_id) else {
            return;
        };
        let state = &mut terminal.insight;
        if state.session_id.as_deref() != Some(session_id) {
            *state = AgentInsightState {
                session_id: Some(session_id.to_owned()),
                ..AgentInsightState::default()
            };
        }
        if state.transcript_path.as_ref() != Some(&path) {
            state.transcript_path = Some(path);
            state.stamp = None;
        }
        self.agent_insight.next_refresh = Some(Instant::now());
    }

    pub(crate) fn terminal_of_pane_mut(
        &mut self,
        ws_idx: usize,
        pane_id: crate::layout::PaneId,
    ) -> Option<&mut crate::terminal::TerminalState> {
        let terminal_id = self
            .state
            .workspaces
            .get(ws_idx)?
            .terminal_id(pane_id)?
            .clone();
        self.state.terminals.get_mut(&terminal_id)
    }

    pub(crate) fn agent_insight_deadline(&self) -> Option<Instant> {
        let at = self.agent_insight.next_refresh?;
        // The first cycle waits for a Claude or Codex agent: a server without
        // one has nothing to wake for.
        (self.agent_insight.last_reread.is_some()
            || self
                .state
                .terminals
                .values()
                .any(|terminal| is_read_agent(terminal.effective_agent_label())))
        .then_some(at)
    }

    /// Starts the refresh cycle; later cycles schedule themselves while a
    /// Claude or Codex agent runs.
    pub(crate) fn schedule_agent_insight_refresh(&mut self) {
        self.agent_insight
            .next_refresh
            .get_or_insert_with(Instant::now);
    }

    /// Rereads changed transcripts and usage records. True when something a
    /// client shows changed.
    pub(crate) fn refresh_agent_insights(&mut self, now: Instant) -> bool {
        if self.agent_insight_deadline().is_none_or(|at| now < at) {
            return false;
        }
        let mut changed = self.run_agent_followups(now);
        let followups = self.has_agent_followups();
        if self
            .agent_insight
            .last_reread
            .is_some_and(|at| now.duration_since(at) < REFRESH_EVERY)
        {
            self.agent_insight.next_refresh = Some(now + FOLLOWUP_EVERY);
            return changed;
        }
        self.agent_insight.last_reread = Some(now);
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            self.agent_insight.next_refresh = None;
            return false;
        };
        let utc_offset = crate::pane_todo::cached_local_utc_offset_secs();
        let unix_now = crate::pane_todo::unix_now();
        let codex_home = self
            .agent_insight
            .codex_home
            .clone()
            .or_else(|| crate::integration::codex_dir().ok());
        let mut any_claude = false;
        let mut any_codex = false;
        for terminal in self.state.terminals.values_mut() {
            let codex_session = (terminal.effective_agent_label() == Some("codex"))
                .then(|| terminal.codex_session_id())
                .flatten();
            match (codex_session, codex_home.as_deref()) {
                (Some(session_id), Some(codex_home)) => {
                    any_codex = true;
                    let working = terminal.state == crate::detect::AgentState::Working;
                    changed |=
                        terminal
                            .codex_context
                            .refresh(codex_home, &session_id, working, now);
                }
                _ => changed |= terminal.codex_context.clear(),
            }
            let session_id = (terminal.effective_agent_label() == Some("claude"))
                .then(|| terminal.claude_session_id())
                .flatten();
            let Some(session_id) = session_id else {
                if terminal.insight.session_id.is_some() {
                    terminal.insight = AgentInsightState::default();
                    changed = true;
                }
                continue;
            };
            any_claude = true;
            let working = terminal.state == crate::detect::AgentState::Working;
            changed |= refresh_terminal(
                &mut terminal.insight,
                &home,
                &self.agent_insight.waiting_dir,
                &session_id,
                working,
                now,
                unix_now,
                utc_offset,
            );
        }
        if self
            .agent_insight
            .logins_read_at
            .is_none_or(|at| now.duration_since(at) >= LOGINS_REREAD)
        {
            self.agent_insight.logins_read_at = Some(now);
            let logins = crate::agent_insight::discover_logins(&home);
            if logins != self.agent_insight.logins {
                self.agent_insight.logins = logins;
                changed = true;
            }
        }
        if self
            .agent_insight
            .usage_records_read_at
            .is_none_or(|at| now.duration_since(at) >= USAGE_REREAD)
        {
            self.agent_insight.usage_records_read_at = Some(now);
            changed |= self.agent_insight.usage_records.refresh(&home);
            if let Some(codex_home) = &codex_home {
                changed |= self.agent_insight.codex_limits.refresh(codex_home);
            }
        }
        self.agent_insight.next_refresh = if followups {
            Some(now + FOLLOWUP_EVERY)
        } else {
            (any_claude || any_codex).then_some(now + REFRESH_EVERY)
        };
        changed
    }

    /// The logins a Claude agent can be relaunched under, with their usage from
    /// every session's record and the limits their running agents hit.
    pub(crate) fn claude_login_statuses(&self) -> Vec<LoginStatus> {
        let now = crate::pane_todo::unix_now();
        let mut statuses = self
            .agent_insight
            .logins
            .iter()
            .map(|login| {
                let usage = self.agent_insight.usage_records.of_login(login);
                let five_hour = UsageWindow::current(usage.five_hour, now);
                let week = UsageWindow::current(usage.week, now);
                LoginStatus {
                    login: login.clone(),
                    five_hour_percent: five_hour.map(|window| window.percent),
                    five_hour_resets_at: five_hour.map(|window| window.resets_at),
                    week_percent: week.map(|window| window.percent),
                    week_resets_at: week.map(|window| window.resets_at),
                    ..LoginStatus::default()
                }
            })
            .collect::<Vec<_>>();
        for terminal in self.state.terminals.values() {
            if terminal.insight.session_id.is_none() {
                continue;
            }
            let Some(login) = terminal_login(terminal) else {
                continue;
            };
            let Some(status) = statuses.iter_mut().find(|status| status.login == login) else {
                continue;
            };
            status.agents += 1;
            match terminal.insight.insight.limit {
                Some(crate::agent_insight::LimitHit::Login) => status.login_expired = true,
                Some(hit @ crate::agent_insight::LimitHit::Usage { resets_at })
                    if hit.holds_at(now) =>
                {
                    let until = resets_at.unwrap_or(0);
                    status.limited_until =
                        Some(status.limited_until.map_or(until, |known| known.max(until)));
                }
                _ => {}
            }
        }
        statuses
    }

    /// The Codex CLI's limits as its newest session log records them.
    pub(crate) fn codex_limits(&self) -> Option<&CodexLimits> {
        self.agent_insight.codex_limits.limits()
    }

    /// The reserved tokens a Claude agent's row carries (see
    /// `crate::agent_insight`), and a Codex agent's of its context.
    pub(crate) fn agent_insight_tokens(
        &self,
        terminal: &crate::terminal::TerminalState,
        logins_json: &str,
        codex_limits_json: Option<&str>,
    ) -> Vec<(String, String)> {
        use crate::agent_insight as insight;

        let state = &terminal.insight;
        if state.session_id.is_none() {
            return codex_context_tokens(terminal);
        }
        let mut tokens = vec![(insight::LOGINS_TOKEN.to_owned(), logins_json.to_owned())];
        if let Some(codex_limits_json) = codex_limits_json {
            tokens.push((
                insight::CODEX_LIMITS_TOKEN.to_owned(),
                codex_limits_json.to_owned(),
            ));
        }
        let found = &state.insight;
        if let Some(message) = &found.last_message {
            tokens.push((insight::EXCERPT_TOKEN.to_owned(), message.excerpt.clone()));
            if let Some(at) = message.at {
                tokens.push((insight::STOPPED_AT_TOKEN.to_owned(), at.to_string()));
            }
        }
        if state.open_question().is_some() {
            tokens.push((insight::QUESTION_TOKEN.to_owned(), "1".to_owned()));
        }
        if let Some(context) = found.context_tokens {
            tokens.push((insight::CONTEXT_TOKEN.to_owned(), context.to_string()));
        }
        if let Some(model) = &found.model {
            tokens.push((insight::MODEL_TOKEN.to_owned(), model.clone()));
        }
        if let Some(hit) = holding_limit(state) {
            tokens.push((insight::LIMIT_TOKEN.to_owned(), hit.token_value()));
            if state.continue_text.is_some() {
                tokens.push((insight::CONTINUE_TOKEN.to_owned(), "1".to_owned()));
            }
        }
        if let Some(resume) = terminal.reported_resume() {
            if let Some(login) = crate::agent_insight::login_of_argv(&resume.argv) {
                tokens.push((insight::LOGIN_TOKEN.to_owned(), login.to_owned()));
            }
            if let Ok(argv) = serde_json::to_string(&resume.argv) {
                tokens.push((insight::RESUME_TOKEN.to_owned(), argv));
            }
        }
        tokens
    }
}

/// The agents whose own records the server reads.
fn is_read_agent(label: Option<&str>) -> bool {
    matches!(label, Some("claude" | "codex"))
}

/// What a Codex agent's row carries: its context, the model's window and the
/// model.
fn codex_context_tokens(terminal: &crate::terminal::TerminalState) -> Vec<(String, String)> {
    use crate::agent_insight as insight;

    let Some(context) = &terminal.codex_context.context else {
        return Vec::new();
    };
    let mut tokens = vec![(
        insight::CONTEXT_TOKEN.to_owned(),
        context.tokens.to_string(),
    )];
    if let Some(window) = context.window {
        tokens.push((insight::CONTEXT_WINDOW_TOKEN.to_owned(), window.to_string()));
    }
    if let Some(model) = &context.model {
        tokens.push((insight::MODEL_TOKEN.to_owned(), model.clone()));
    }
    tokens
}

pub(crate) fn terminal_login(terminal: &crate::terminal::TerminalState) -> Option<&str> {
    terminal
        .reported_resume()
        .and_then(|resume| crate::agent_insight::login_of_argv(&resume.argv))
}

/// A limit that holds the agent now; a usage limit without a reset time takes
/// the five-hour reset its status line recorded.
fn holding_limit(state: &AgentInsightState) -> Option<LimitHit> {
    let hit = state
        .insight
        .limit
        .filter(|hit| hit.holds_at(crate::pane_todo::unix_now()))?;
    Some(match hit {
        LimitHit::Usage { resets_at: None } => LimitHit::Usage {
            resets_at: state.usage.and_then(|usage| usage.five_hour_resets_at),
        },
        hit => hit,
    })
}

/// What the API reports of a Claude agent's transcript. As in the sidebar, a
/// working agent neither waits for the person nor is held by a limit, and a
/// limit that holds the agent outranks its question. Of a Codex agent, only
/// its context and model.
pub(crate) fn agent_insight_info(
    terminal: &crate::terminal::TerminalState,
) -> Option<AgentInsightInfo> {
    let state = &terminal.insight;
    if state.session_id.is_none() {
        return codex_insight_info(terminal);
    }
    let working = terminal.state == crate::detect::AgentState::Working;
    let limit = holding_limit(state).filter(|_| !working);
    Some(AgentInsightInfo {
        waiting_for_human: !working && limit.is_none() && state.open_question().is_some(),
        excerpt: state
            .insight
            .last_message
            .as_ref()
            .map(|message| message.excerpt.clone()),
        limit: limit.map(|hit| match hit {
            LimitHit::Usage { resets_at } => AgentInsightLimit {
                kind: AgentInsightLimitKind::Usage,
                resets_at,
            },
            LimitHit::Login => AgentInsightLimit {
                kind: AgentInsightLimitKind::Login,
                resets_at: None,
            },
        }),
        login: terminal_login(terminal).map(str::to_owned),
        context_tokens: state.insight.context_tokens,
        context_window: None,
        model: state.insight.model.clone(),
        resume_argv: terminal.reported_resume().map(|resume| resume.argv.clone()),
        stopped_at: state
            .insight
            .last_message
            .as_ref()
            .and_then(|message| message.at)
            .filter(|_| !working),
    })
}

fn codex_insight_info(terminal: &crate::terminal::TerminalState) -> Option<AgentInsightInfo> {
    let context = terminal.codex_context.context.as_ref()?;
    Some(AgentInsightInfo {
        waiting_for_human: false,
        excerpt: None,
        limit: None,
        login: None,
        context_tokens: Some(context.tokens),
        context_window: context.window,
        model: context.model.clone(),
        resume_argv: None,
        stopped_at: None,
    })
}

fn refresh_terminal(
    state: &mut AgentInsightState,
    home: &Path,
    waiting_dir: &Path,
    session_id: &str,
    working: bool,
    now: Instant,
    unix_now: u64,
    utc_offset: i64,
) -> bool {
    let mut changed = false;
    if state.session_id.as_deref() != Some(session_id) {
        *state = AgentInsightState {
            session_id: Some(session_id.to_owned()),
            ..AgentInsightState::default()
        };
        changed = true;
    }
    let path_gone = state
        .transcript_path
        .as_ref()
        .is_none_or(|path| !path.is_file());
    if path_gone
        && state
            .searched_at
            .is_none_or(|at| now.duration_since(at) >= SEARCH_AGAIN)
    {
        state.searched_at = Some(now);
        state.transcript_path = crate::agent_insight::find_transcript(home, session_id);
        state.stamp = None;
    }
    if let Some(path) = state.transcript_path.clone() {
        let stamp = file_stamp(&path);
        let due = stamp != state.stamp
            && (!working
                || state
                    .read_at
                    .is_none_or(|at| now.duration_since(at) >= WORKING_REREAD));
        if due {
            if let Some(insight) = crate::agent_insight::read_transcript_insight(&path, utc_offset)
            {
                state.stamp = stamp;
                state.read_at = Some(now);
                if insight != state.insight {
                    state.insight = insight;
                    changed = true;
                }
            }
        }
    }
    let waiting_stamp = file_stamp(&waiting_dir.join(format!("{session_id}.json")));
    if waiting_stamp != state.waiting_stamp {
        state.waiting_stamp = waiting_stamp;
        let waiting = crate::agent_insight::read_waiting(waiting_dir, session_id);
        if waiting != state.waiting {
            state.waiting = waiting;
            changed = true;
        }
    }
    if state
        .usage_read_at
        .is_none_or(|at| now.duration_since(at) >= USAGE_REREAD)
    {
        state.usage_read_at = Some(now);
        let usage = crate::agent_insight::read_usage(home, session_id);
        if usage != state.usage {
            state.usage = usage;
            changed = true;
        }
    }
    // A limit that just lifted changes the row even with nothing reread.
    let limit_holds = state
        .insight
        .limit
        .is_some_and(|hit| hit.holds_at(unix_now));
    if limit_holds != state.limit_shown {
        state.limit_shown = limit_holds;
        changed = true;
    }
    changed
}

/// Size and modification time of a file, to tell when it changed.
fn file_stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    std::fs::metadata(path).ok().map(|metadata| {
        (
            metadata.len(),
            metadata.modified().unwrap_or(std::time::UNIX_EPOCH),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        agent_insight::UsageRecord,
        config::Config,
        detect::{Agent, AgentState},
        workspace::Workspace,
    };

    struct TempHome(PathBuf);

    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_week(dir: &Path, session: &str, percent: u8, resets_at: u64) {
        let record = serde_json::json!({
            "recorded_at": crate::pane_todo::unix_now(),
            "session_id": session,
            "login": "claude",
            "seven_day": {"used_percentage": percent, "resets_at": resets_at},
        });
        std::fs::write(dir.join(format!("{session}.json")), record.to_string()).unwrap();
    }

    #[test]
    fn a_login_shows_the_highest_week_of_all_its_sessions_not_only_running_ones() {
        let home = TempHome(std::env::temp_dir().join(format!(
            "herdr-login-statuses-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let usage = home.0.join(".claude-per/usage");
        std::fs::create_dir_all(&usage).unwrap();
        let resets_at = crate::pane_todo::unix_now() + 86_400;
        write_week(&usage, "idle", 88, resets_at);
        write_week(&usage, "elsewhere", 100, resets_at);

        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = vec![Workspace::test_new("agent")];
        app.state.ensure_test_terminals();
        let terminal = app.state.terminals.values_mut().next().unwrap();
        terminal.set_detected_state(Some(Agent::Claude), AgentState::Idle);
        assert!(terminal.record_reported_resume(
            "herdr:claude",
            "claude",
            None,
            vec!["claude".into(), "--resume".into(), "idle".into()],
        ));
        terminal.insight.session_id = Some("idle".into());
        terminal.insight.usage = Some(UsageRecord {
            week_percent: Some(88),
            week_resets_at: Some(resets_at),
            ..UsageRecord::default()
        });
        app.agent_insight.logins = vec!["claude".into(), "claude-cc".into()];
        assert!(app.agent_insight.usage_records.refresh(&home.0));

        assert_eq!(
            app.claude_login_statuses(),
            [
                LoginStatus {
                    login: "claude".into(),
                    agents: 1,
                    week_percent: Some(100),
                    week_resets_at: Some(resets_at),
                    ..LoginStatus::default()
                },
                LoginStatus {
                    login: "claude-cc".into(),
                    ..LoginStatus::default()
                },
            ]
        );
    }
}
