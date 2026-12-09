//! Keeps the closed-agents list (see `crate::closed_agents`) in step with the
//! panes: a Claude agent that reported how to resume it is recorded when its
//! pane goes away by any path or its process exits while the pane stays, and
//! leaves the list when its session runs in a pane again.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::agent_insight::AfterAgentExit;
use crate::api::schema::{
    AgentClosedAddParams, AgentClosedForgetParams, ClosedAgentInfo, ResponseResult,
};
use crate::terminal::TerminalId;

use super::api::responses::{encode_error, encode_success};
use super::App;

/// A Claude agent seen running in a pane, with what is recorded once it goes.
#[derive(Debug, Clone)]
pub(crate) struct LiveClaudeAgent {
    session_id: String,
    pane_id: String,
    workspace_id: String,
    cwd: String,
    argv: Vec<String>,
    tab_name: Option<String>,
    transcript: Option<PathBuf>,
}

impl LiveClaudeAgent {
    fn closed_at(&self, closed_at: u64) -> ClosedAgentInfo {
        ClosedAgentInfo {
            pane_id: self.pane_id.clone(),
            workspace_id: self.workspace_id.clone(),
            title: closed_agent_title(
                self.tab_name.as_deref(),
                self.transcript.as_deref(),
                &self.session_id,
            ),
            cwd: self.cwd.clone(),
            argv: self.argv.clone(),
            closed_at,
        }
    }
}

impl App {
    /// Records the agents gone since the last call and drops the ones running
    /// again from the list.
    pub(crate) fn sync_closed_agents(&mut self) {
        let live = self.live_claude_agents();
        let now = crate::pane_todo::unix_now();
        let mut changed = false;
        let gone = self
            .live_claude
            .iter()
            .filter(|(terminal_id, _)| !live.contains_key(*terminal_id))
            .filter(|(terminal_id, _)| !self.relaunching(terminal_id))
            .map(|(_, agent)| agent.clone())
            .collect::<Vec<_>>();
        for agent in gone {
            tracing::info!(session = %agent.session_id, pane = %agent.pane_id, "claude agent closed");
            changed |= self
                .state
                .closed_agents
                .insert(agent.session_id.clone(), agent.closed_at(now));
        }
        for agent in live.values() {
            changed |= self.state.closed_agents.remove(&agent.session_id).is_some();
        }
        self.live_claude = live;
        if changed {
            self.state.mark_session_dirty();
        }
    }

    /// The terminal of an agent seen running is gone; closing a pane need not
    /// mark the session dirty.
    pub(crate) fn claude_terminal_gone(&self) -> bool {
        self.live_claude
            .keys()
            .any(|terminal_id| !self.state.terminals.contains_key(terminal_id))
    }

    /// Forgets agents whose terminals are gone without recording them: their
    /// panes died with the server's host and come back on restore.
    pub(crate) fn forget_gone_claude_terminals(&mut self) {
        let terminals = &self.state.terminals;
        self.live_claude
            .retain(|terminal_id, _| terminals.contains_key(terminal_id));
    }

    fn relaunching(&self, terminal_id: &TerminalId) -> bool {
        self.state
            .terminals
            .get(terminal_id)
            .and_then(|terminal| terminal.pending_agent_exit.as_ref())
            .is_some_and(|pending| matches!(pending.then, AfterAgentExit::Relaunch(_)))
    }

    fn live_claude_agents(&self) -> HashMap<TerminalId, LiveClaudeAgent> {
        let mut live = HashMap::new();
        for (ws_idx, workspace) in self.state.workspaces.iter().enumerate() {
            for tab in &workspace.tabs {
                for (pane_id, pane) in &tab.panes {
                    let Some(terminal) = self.state.terminals.get(&pane.attached_terminal_id)
                    else {
                        continue;
                    };
                    let Some(resume) = terminal.reported_resume() else {
                        continue;
                    };
                    if crate::agent_insight::login_of_argv(&resume.argv).is_none() {
                        continue;
                    }
                    let Some(session_id) = crate::closed_agents::session_of_argv(&resume.argv)
                    else {
                        continue;
                    };
                    let Some(public_pane_id) = self.public_pane_id(ws_idx, *pane_id) else {
                        continue;
                    };
                    let transcript = terminal
                        .insight
                        .transcript_path
                        .clone()
                        .filter(|_| terminal.insight.session_id.as_deref() == Some(session_id));
                    live.insert(
                        pane.attached_terminal_id.clone(),
                        LiveClaudeAgent {
                            session_id: session_id.to_owned(),
                            pane_id: public_pane_id,
                            workspace_id: workspace.id.clone(),
                            cwd: terminal.cwd.display().to_string(),
                            argv: resume.argv.clone(),
                            tab_name: tab.custom_name.clone(),
                            transcript,
                        },
                    );
                }
            }
        }
        live
    }

    pub(crate) fn handle_agent_closed_list(&mut self, id: String) -> String {
        encode_success(
            id,
            ResponseResult::ClosedAgents {
                agents: self.state.closed_agents.newest_first(),
            },
        )
    }

    pub(crate) fn handle_agent_closed_forget(
        &mut self,
        id: String,
        params: AgentClosedForgetParams,
    ) -> String {
        let changed = match (params.key, params.all) {
            (Some(key), false) => self.state.closed_agents.remove(&key).is_some(),
            (None, true) => self.state.closed_agents.clear(),
            _ => {
                return encode_error(
                    id,
                    "invalid_params",
                    "forget needs either a key or all: true",
                )
            }
        };
        if changed {
            self.state.mark_session_dirty();
        }
        self.handle_agent_closed_list(id)
    }

    /// Takes closed agents another list kept (a client's layout file): ones
    /// not running now and not known here already.
    pub(crate) fn handle_agent_closed_add(
        &mut self,
        id: String,
        params: AgentClosedAddParams,
    ) -> String {
        let running = self
            .live_claude_agents()
            .into_values()
            .map(|agent| agent.session_id)
            .collect::<std::collections::HashSet<_>>();
        let mut changed = false;
        for agent in params.agents {
            if crate::agent_insight::login_of_argv(&agent.argv).is_none() {
                continue;
            }
            let Some(session) = crate::closed_agents::session_of_argv(&agent.argv) else {
                continue;
            };
            if running.contains(session) || self.state.closed_agents.contains(session) {
                continue;
            }
            let session = session.to_owned();
            changed |= self.state.closed_agents.insert(session, agent);
        }
        if changed {
            self.state.mark_session_dirty();
        }
        self.handle_agent_closed_list(id)
    }
}

/// What the person knows a closed agent by: the tab's own name, else its
/// session's title, else the start of its session id.
pub(crate) fn closed_agent_title(
    tab_name: Option<&str>,
    transcript: Option<&std::path::Path>,
    session_id: &str,
) -> String {
    tab_name
        .filter(|name| !name.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| transcript.and_then(crate::agent_insight::transcript_title))
        .or_else(|| transcript_title_of(session_id))
        .unwrap_or_else(|| format!("claude {}", session_id.chars().take(8).collect::<String>()))
}

pub(crate) fn transcript_title_of(session_id: &str) -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let path = crate::agent_insight::find_transcript(std::path::Path::new(&home), session_id)?;
    crate::agent_insight::transcript_title(&path)
}

#[cfg(test)]
mod tests {
    use crate::api::schema::{AgentClosedAddParams, AgentClosedForgetParams, ClosedAgentInfo};
    use crate::app::{App, Mode};
    use crate::detect::{Agent, AgentState};
    use crate::events::AppEvent;
    use crate::layout::PaneId;
    use crate::workspace::Workspace;

    fn app_with_workspaces(names: &[&str]) -> App {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &crate::config::Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = names.iter().map(|name| Workspace::test_new(name)).collect();
        app.state.ensure_test_terminals();
        app.state.active = Some(0);
        app.state.mode = Mode::Terminal;
        app
    }

    fn report_claude(app: &mut App, pane_id: PaneId, session: &str) {
        app.state.handle_app_event(AppEvent::AgentProcessDetected {
            pane_id,
            agent: Agent::Claude,
            observed_at: std::time::Instant::now(),
        });
        app.state.handle_app_event(AppEvent::AgentResumeReported {
            pane_id,
            source: "herdr:claude".into(),
            agent_label: "claude".into(),
            seq: None,
            argv: vec!["claude-cc".into(), "--resume".into(), session.into()],
        });
    }

    fn closed(app: &App) -> Vec<String> {
        app.state
            .closed_agents
            .newest_first()
            .into_iter()
            .map(|agent| agent.argv[2].clone())
            .collect()
    }

    #[test]
    fn a_claude_agent_is_recorded_when_its_tab_closes_and_leaves_when_it_runs_again() {
        let mut app = app_with_workspaces(&["one", "two"]);
        let tab_idx = app.state.workspaces[0].test_add_tab(Some("auth fix"));
        app.state.ensure_test_terminals();
        let pane_id = app.state.workspaces[0].tabs[tab_idx].root_pane;
        report_claude(&mut app, pane_id, "session-a");
        app.sync_session_save_schedule();
        assert!(closed(&app).is_empty());

        let public_pane_id = app.public_pane_id(0, pane_id).unwrap();
        app.state.workspaces[0].switch_tab(tab_idx);
        app.state.close_tab();
        app.state.session_dirty = false;
        app.sync_session_save_schedule();

        let agent = app.state.closed_agents.get("session-a").unwrap().clone();
        assert_eq!(agent.title, "auth fix");
        assert_eq!(agent.pane_id, public_pane_id);
        assert_eq!(agent.workspace_id, app.state.workspaces[0].id);
        assert_eq!(agent.argv, ["claude-cc", "--resume", "session-a"]);

        let other_pane = app.state.workspaces[1].tabs[0].root_pane;
        app.state.active = Some(1);
        report_claude(&mut app, other_pane, "session-a");
        app.sync_session_save_schedule();
        assert!(closed(&app).is_empty());
    }

    #[test]
    fn a_claude_agent_whose_process_exits_is_recorded_while_its_pane_stays() {
        let mut app = app_with_workspaces(&["one"]);
        let pane_id = app.state.workspaces[0].tabs[0].root_pane;
        report_claude(&mut app, pane_id, "session-b");
        app.sync_session_save_schedule();

        app.state.handle_app_event(AppEvent::StateChanged {
            pane_id,
            agent: Some(Agent::Claude),
            state: AgentState::Idle,
            visible_blocker: false,
            visible_working: false,
            process_exited: true,
            observed_at: std::time::Instant::now(),
        });
        app.sync_session_save_schedule();

        assert_eq!(closed(&app), ["session-b"]);
        assert_eq!(app.state.workspaces[0].tabs[0].panes.len(), 1);
    }

    #[test]
    fn panes_lost_with_the_host_and_agents_without_a_claude_login_are_not_recorded() {
        let mut app = app_with_workspaces(&["one"]);
        let first = app.state.workspaces[0].tabs[0].root_pane;
        let tab_idx = app.state.workspaces[0].test_add_tab(None);
        app.state.ensure_test_terminals();
        let second = app.state.workspaces[0].tabs[tab_idx].root_pane;
        report_claude(&mut app, first, "session-c");
        app.state.handle_app_event(AppEvent::AgentResumeReported {
            pane_id: second,
            source: "prime-agent".into(),
            agent_label: "prime-agent".into(),
            seq: Some(1),
            argv: vec!["prime-agent".into(), "--resume".into(), "session-d".into()],
        });
        app.sync_session_save_schedule();

        app.state.workspaces[0].switch_tab(tab_idx);
        app.state.close_tab();
        app.state.workspaces[0].switch_tab(0);
        app.state.close_tab();
        app.forget_gone_claude_terminals();
        app.sync_session_save_schedule();

        assert!(closed(&app).is_empty());
    }

    #[test]
    fn the_list_is_forgotten_by_key_or_whole_and_takes_closed_agents_from_a_client() {
        let mut app = app_with_workspaces(&["one"]);
        let pane_id = app.state.workspaces[0].tabs[0].root_pane;
        report_claude(&mut app, pane_id, "running");
        app.sync_session_save_schedule();
        let info = |session: &str, closed_at: u64| ClosedAgentInfo {
            pane_id: String::new(),
            workspace_id: "w1".into(),
            title: session.into(),
            cwd: "/tmp".into(),
            argv: vec!["claude".into(), "--resume".into(), session.into()],
            closed_at,
        };
        let mut not_claude = info("plain", 1);
        not_claude.argv[0] = "bash".into();

        let response = app.handle_agent_closed_add(
            "add".into(),
            AgentClosedAddParams {
                agents: vec![
                    info("old", 10),
                    info("older", 5),
                    info("running", 7),
                    not_claude,
                ],
            },
        );
        assert!(response.contains("closed_agents"), "{response}");
        assert_eq!(closed(&app), ["old", "older"]);

        let mut kept = info("old", 99);
        kept.title = "renamed".into();
        app.handle_agent_closed_add("again".into(), AgentClosedAddParams { agents: vec![kept] });
        assert_eq!(app.state.closed_agents.get("old").unwrap().closed_at, 10);

        app.handle_agent_closed_forget(
            "one".into(),
            AgentClosedForgetParams {
                key: Some("old".into()),
                all: false,
            },
        );
        assert_eq!(closed(&app), ["older"]);
        let refused = app.handle_agent_closed_forget(
            "neither".into(),
            AgentClosedForgetParams {
                key: None,
                all: false,
            },
        );
        assert!(refused.contains("invalid_params"), "{refused}");
        app.handle_agent_closed_forget(
            "all".into(),
            AgentClosedForgetParams {
                key: None,
                all: true,
            },
        );
        assert!(closed(&app).is_empty());
    }

    #[test]
    fn a_closed_agent_is_known_by_its_tab_then_its_transcript_then_its_session() {
        let transcript =
            std::env::temp_dir().join(format!("herdr-closed-title-{}.jsonl", std::process::id()));
        std::fs::write(
            &transcript,
            concat!(
                r#"{"type":"custom-title","customTitle":"Fix the login flow"}"#,
                "\n"
            ),
        )
        .unwrap();
        let from_transcript = super::closed_agent_title(Some(" "), Some(&transcript), "x");
        std::fs::remove_file(&transcript).ok();

        assert_eq!(
            super::closed_agent_title(Some("auth fix"), None, "x"),
            "auth fix"
        );
        assert_eq!(from_transcript, "Fix the login flow");
        assert_eq!(
            super::closed_agent_title(None, None, "0123456789-herdr-no-such-session"),
            "claude 01234567"
        );
    }
}
