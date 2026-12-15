//! How full a Codex agent's context is, as its own session log records it:
//! the last `token_count` event of `sessions/YYYY/MM/DD/rollout-*-<thread
//! id>.jsonl` under `$CODEX_HOME`, else `~/.codex`, gives the tokens in context
//! and the model's window, the last `turn_context` the model. Only that log is
//! read, never Codex's credentials or config.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::codex_limits::Stamp;

/// How much of a log's end is searched; a longer read follows when the last
/// usage sits further back (a large tool output after it).
const TAIL_BYTES: u64 = 256 << 10;
const LONG_TAIL_BYTES: u64 = 8 << 20;
/// A working agent's log grows all the time; read it at most this often.
const WORKING_REREAD: Duration = Duration::from_secs(5);
/// Codex writes a session's log only once its first turn starts.
const SEARCH_AGAIN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CodexContext {
    /// Tokens in context after the last turn: the count Codex's own "context
    /// left" is taken from.
    pub(crate) tokens: u64,
    pub(crate) window: Option<u64>,
    pub(crate) model: Option<String>,
}

/// The tokens in context and the window a `token_count` event with usage
/// records.
fn usage_of_line(line: &str) -> Option<(u64, Option<u64>)> {
    if !line.contains("\"token_count\"") {
        return None;
    }
    let entry = serde_json::from_str::<serde_json::Value>(line).ok()?;
    let payload = entry.get("payload")?;
    if entry.get("type")?.as_str()? != "event_msg"
        || payload.get("type")?.as_str()? != "token_count"
    {
        return None;
    }
    let info = payload.get("info")?;
    let tokens = info.pointer("/last_token_usage/total_tokens")?.as_u64()?;
    let window = info
        .get("model_context_window")
        .and_then(serde_json::Value::as_u64)
        .filter(|window| *window > 0);
    Some((tokens, window))
}

fn model_of_line(line: &str) -> Option<String> {
    if !line.contains("\"turn_context\"") {
        return None;
    }
    let entry = serde_json::from_str::<serde_json::Value>(line).ok()?;
    if entry.get("type")?.as_str()? != "turn_context" {
        return None;
    }
    entry
        .pointer("/payload/model")?
        .as_str()
        .filter(|model| !model.is_empty())
        .map(str::to_owned)
}

/// Reads log lines from the newest back. `cut` says the first line may be the
/// cut-off end of a longer one.
fn parse_log_tail(text: &str, cut: bool) -> Option<CodexContext> {
    let mut lines = text.lines().collect::<Vec<_>>();
    if cut && !lines.is_empty() {
        lines.remove(0);
    }
    let mut usage = None;
    let mut model = None;
    for line in lines.iter().rev() {
        if usage.is_none() {
            usage = usage_of_line(line);
        }
        if model.is_none() {
            model = model_of_line(line);
        }
        if usage.is_some() && model.is_some() {
            break;
        }
    }
    let (tokens, window) = usage?;
    Some(CodexContext {
        tokens,
        window,
        model,
    })
}

/// What the log at `path` records. A model known from an earlier read spares
/// the longer read when only the model is missing.
fn read_log(path: &Path, model_known: bool) -> Option<CodexContext> {
    let (text, whole) = crate::agent_insight::read_tail(path, TAIL_BYTES)?;
    let context = parse_log_tail(&text, !whole);
    let complete = context
        .as_ref()
        .is_some_and(|context| context.model.is_some() || model_known);
    if complete || whole {
        return context;
    }
    let (text, whole) = crate::agent_insight::read_tail(path, LONG_TAIL_BYTES)?;
    parse_log_tail(&text, !whole).or(context)
}

/// The log of the Codex session `session_id`: Codex names it after the thread.
fn find_log(codex_home: &Path, session_id: &str) -> Option<PathBuf> {
    let plain = !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return None;
    }
    let suffix = format!("-{session_id}.jsonl");
    crate::codex_limits::session_logs(codex_home)
        .into_iter()
        .filter(|(path, _)| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(&suffix))
        })
        .max_by(|(_, left), (_, right)| left.1.cmp(&right.1))
        .map(|(path, _)| path)
}

fn file_stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

/// What the server keeps per terminal about the Codex session in it.
#[derive(Debug, Clone, Default)]
pub(crate) struct CodexContextState {
    /// The session the rest belongs to; a new session starts afresh.
    session_id: Option<String>,
    log: Option<PathBuf>,
    stamp: Option<Stamp>,
    read_at: Option<Instant>,
    searched_at: Option<Instant>,
    pub(crate) context: Option<CodexContext>,
}

impl CodexContextState {
    /// Rereads the session's log under `codex_home` when it changed. True when
    /// the context changed.
    pub(crate) fn refresh(
        &mut self,
        codex_home: &Path,
        session_id: &str,
        working: bool,
        now: Instant,
    ) -> bool {
        let mut changed = false;
        if self.session_id.as_deref() != Some(session_id) {
            changed = self.clear();
            self.session_id = Some(session_id.to_owned());
        }
        let log_gone = self.log.as_ref().is_none_or(|path| !path.is_file());
        if log_gone
            && self
                .searched_at
                .is_none_or(|at| now.duration_since(at) >= SEARCH_AGAIN)
        {
            self.searched_at = Some(now);
            self.log = find_log(codex_home, session_id);
            self.stamp = None;
        }
        let Some(path) = self.log.clone() else {
            return changed;
        };
        let stamp = file_stamp(&path);
        let due = stamp != self.stamp
            && (!working
                || self
                    .read_at
                    .is_none_or(|at| now.duration_since(at) >= WORKING_REREAD));
        if !due {
            return changed;
        }
        let known_model = self
            .context
            .as_ref()
            .and_then(|context| context.model.clone());
        let Some(mut context) = read_log(&path, known_model.is_some()) else {
            return changed;
        };
        self.stamp = stamp;
        self.read_at = Some(now);
        if context.model.is_none() {
            context.model = known_model;
        }
        if self.context.as_ref() != Some(&context) {
            self.context = Some(context);
            changed = true;
        }
        changed
    }

    /// Forgets the session, as when the terminal no longer runs Codex. True
    /// when a context was known.
    pub(crate) fn clear(&mut self) -> bool {
        let had_context = self.context.is_some();
        *self = Self::default();
        had_context
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_count(total: u64, window: Option<u64>) -> String {
        serde_json::json!({
            "timestamp": "2026-12-15T08:20:00.864Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "total_token_usage": {"input_tokens": 92_257_678, "total_tokens": 92_516_847},
                    "last_token_usage": {"input_tokens": 0, "total_tokens": total},
                    "model_context_window": window,
                },
                "rate_limits": null,
            },
        })
        .to_string()
    }

    fn limits_only() -> String {
        serde_json::json!({
            "type": "event_msg",
            "payload": {"type": "token_count", "info": null, "rate_limits": {"limit_id": "codex"}},
        })
        .to_string()
    }

    fn turn_context(model: &str) -> String {
        serde_json::json!({
            "type": "turn_context",
            "payload": {"turn_id": "t1", "model": model, "effort": "xhigh"},
        })
        .to_string()
    }

    fn tool_output() -> String {
        r#"{"type":"response_item","payload":{"type":"function_call_output","output":"a \"token_count\" and a \"turn_context\""}}"#.to_owned()
    }

    #[test]
    fn the_last_usage_and_the_last_model_decide() {
        let text = [
            turn_context("gpt-6.2"),
            token_count(120_000, Some(258_400)),
            turn_context("gpt-6.3-astra"),
            token_count(152_108, Some(258_400)),
            limits_only(),
            tool_output(),
        ]
        .join("\n");
        assert_eq!(
            parse_log_tail(&text, false),
            Some(CodexContext {
                tokens: 152_108,
                window: Some(258_400),
                model: Some("gpt-6.3-astra".to_owned()),
            })
        );
    }

    #[test]
    fn a_compaction_leaves_its_own_count() {
        let text = [
            turn_context("gpt-6.3-astra"),
            token_count(240_000, Some(258_400)),
            token_count(56_224, Some(258_400)),
        ]
        .join("\n");
        assert_eq!(
            parse_log_tail(&text, false).map(|context| context.tokens),
            Some(56_224)
        );
    }

    #[test]
    fn a_log_without_usage_records_nothing() {
        let text = [turn_context("gpt-6.3-astra"), limits_only(), tool_output()].join("\n");
        assert_eq!(parse_log_tail(&text, false), None);
        assert_eq!(
            parse_log_tail(&token_count(1_000, None), false),
            Some(CodexContext {
                tokens: 1_000,
                window: None,
                model: None,
            })
        );
        // The cut-off first line of a tail is no event.
        assert_eq!(parse_log_tail(&token_count(1_000, None), true), None);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "herdr-codex-context-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_log(path: &Path, lines: &[String]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    const THREAD: &str = "01a274d8-eb07-7582-a23f-aa8b518175df";

    #[test]
    fn the_session_log_is_found_by_its_thread_and_reread_when_it_changes() {
        let codex = TempDir::new("refresh");
        let sessions = codex.0.join("sessions");
        let other = sessions.join(
            "2026/12/14/rollout-2026-12-14T10-00-00-01a27000-0000-7000-8000-000000000000.jsonl",
        );
        write_log(&other, &[token_count(9_000, Some(258_400))]);
        let mut state = CodexContextState::default();
        let start = Instant::now();
        assert!(!state.refresh(&codex.0, THREAD, false, start));
        assert_eq!(state.context, None);

        let log = sessions.join(format!(
            "2026/12/14/rollout-2026-12-14T15-58-22-{THREAD}.jsonl"
        ));
        write_log(
            &log,
            &[
                turn_context("gpt-6.3-astra"),
                token_count(100_000, Some(258_400)),
            ],
        );
        // Not looked for again before the search interval passes.
        assert!(!state.refresh(&codex.0, THREAD, false, start + Duration::from_secs(1)));
        let later = start + SEARCH_AGAIN;
        assert!(state.refresh(&codex.0, THREAD, false, later));
        assert_eq!(
            state.context,
            Some(CodexContext {
                tokens: 100_000,
                window: Some(258_400),
                model: Some("gpt-6.3-astra".to_owned()),
            })
        );
        assert!(!state.refresh(&codex.0, THREAD, false, later));

        // A turn without a turn_context in reach keeps the model.
        write_log(&log, &[token_count(150_000, Some(258_400))]);
        assert!(state.refresh(&codex.0, THREAD, false, later));
        assert_eq!(
            state
                .context
                .as_ref()
                .map(|context| (context.tokens, context.model.as_deref())),
            Some((150_000, Some("gpt-6.3-astra")))
        );

        // A working agent's log is reread at most every few seconds.
        write_log(&log, &[token_count(160_000, Some(258_400)), tool_output()]);
        assert!(!state.refresh(&codex.0, THREAD, true, later + Duration::from_secs(1)));
        assert!(state.refresh(&codex.0, THREAD, true, later + WORKING_REREAD));
        assert_eq!(
            state.context.as_ref().map(|context| context.tokens),
            Some(160_000)
        );

        // Another session starts afresh.
        assert!(state.refresh(
            &codex.0,
            "01a27000-0000-7000-8000-000000000000",
            false,
            later
        ));
        assert_eq!(
            state.context.as_ref().map(|context| context.tokens),
            Some(9_000)
        );
        assert!(state.clear());
        assert!(!state.clear());
    }

    #[test]
    fn a_session_id_that_is_no_plain_name_finds_nothing() {
        let codex = TempDir::new("plain");
        let log = codex
            .0
            .join("sessions/2026/12/14/rollout-2026-12-14T15-58-22-x.jsonl");
        write_log(&log, &[token_count(1_000, None)]);
        assert_eq!(find_log(&codex.0, "x"), Some(log));
        assert_eq!(find_log(&codex.0, "../x"), None);
        assert_eq!(find_log(&codex.0, ""), None);
    }
}
