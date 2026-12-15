//! The Codex CLI's rate limits as its newest session log last recorded them:
//! the `token_count` events in `sessions/YYYY/MM/DD/rollout-*.jsonl` under
//! `$CODEX_HOME`, else `~/.codex`. Only those logs are read, never Codex's
//! credentials or config.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How much of a log's end is searched for its last limits; a longer read
/// follows when a large item comes after them.
const TAIL_BYTES: u64 = 256 << 10;
const LONG_TAIL_BYTES: u64 = 8 << 20;
/// A log that records no limits yet, such as a session that just started,
/// defers to the next newest, up to this many logs.
const LOGS_SEARCHED: usize = 8;
/// The year, month and day directories under `sessions`.
const LOG_DIR_DEPTH: usize = 3;
/// The limit of the Codex plan itself; other limits a log names are left out.
const CODEX_LIMIT_ID: &str = "codex";

/// One rate-limit window: the share used, its length and when it resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CodexWindow {
    pub(crate) percent: u8,
    pub(crate) minutes: u64,
    pub(crate) resets_at: u64,
}

/// The windows of the last limits Codex recorded, the shortest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CodexLimits {
    pub(crate) windows: Vec<CodexWindow>,
}

/// The limits a log line records: a `token_count` event of Codex's own limit
/// with at least one window.
fn limits_of_line(line: &str) -> Option<CodexLimits> {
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
    let limits = [
        payload.get("rate_limits"),
        payload.pointer("/info/rate_limits"),
    ]
    .into_iter()
    .flatten()
    .find(|limits| limits.is_object())?;
    if limits
        .get("limit_id")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|id| id != CODEX_LIMIT_ID)
    {
        return None;
    }
    let mut windows = ["primary", "secondary"]
        .into_iter()
        .filter_map(|name| window_of(limits.get(name)?))
        .collect::<Vec<_>>();
    windows.sort_by_key(|window| window.minutes);
    (!windows.is_empty()).then_some(CodexLimits { windows })
}

fn window_of(value: &serde_json::Value) -> Option<CodexWindow> {
    let number = |key: &str| value.get(key)?.as_f64();
    let minutes = number("window_minutes")? as u64;
    (minutes > 0).then_some(CodexWindow {
        percent: number("used_percent")?.clamp(0.0, 255.0) as u8,
        minutes,
        resets_at: number("resets_at")? as u64,
    })
}

fn last_limits(text: &str) -> Option<CodexLimits> {
    text.lines().rev().find_map(limits_of_line)
}

/// The last limits the log at `path` records.
fn read_log(path: &Path) -> Option<CodexLimits> {
    let (text, whole) = crate::agent_insight::read_tail(path, TAIL_BYTES)?;
    if let Some(limits) = last_limits(&text) {
        return Some(limits);
    }
    if whole {
        return None;
    }
    let (text, _) = crate::agent_insight::read_tail(path, LONG_TAIL_BYTES)?;
    last_limits(&text)
}

/// A log's size and modification time.
pub(crate) type Stamp = (u64, SystemTime);

/// Every session log under `codex_home`, with its stamp.
pub(crate) fn session_logs(codex_home: &Path) -> Vec<(PathBuf, Stamp)> {
    let mut logs = Vec::new();
    find_logs(&codex_home.join("sessions"), LOG_DIR_DEPTH, &mut logs);
    logs
}

fn find_logs(dir: &Path, depth: usize, logs: &mut Vec<(PathBuf, Stamp)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            if depth > 0 {
                find_logs(&path, depth - 1, logs);
            }
            continue;
        }
        let is_log = path
            .extension()
            .is_some_and(|extension| extension == "jsonl")
            && entry.file_name().to_string_lossy().starts_with("rollout-");
        if let Some(metadata) = is_log.then(|| entry.metadata().ok()).flatten() {
            let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
            logs.push((path, (metadata.len(), modified)));
        }
    }
}

#[derive(Debug)]
struct Log {
    stamp: Stamp,
    limits: Option<CodexLimits>,
}

/// Codex's limits from the most recently modified log that records any; a
/// log is reread only when its size or modification time changed.
#[derive(Debug, Default)]
pub(crate) struct CodexLimitsReader {
    logs: HashMap<PathBuf, Log>,
    limits: Option<CodexLimits>,
}

impl CodexLimitsReader {
    /// Rereads the logs under `codex_home` that changed. True when the limits
    /// changed.
    pub(crate) fn refresh(&mut self, codex_home: &Path) -> bool {
        let mut found = session_logs(codex_home);
        found.sort_by(|(left_path, left), (right_path, right)| {
            right.1.cmp(&left.1).then_with(|| right_path.cmp(left_path))
        });
        let mut logs = HashMap::new();
        let mut limits = None;
        for (path, stamp) in found.into_iter().take(LOGS_SEARCHED) {
            let log = match self.logs.remove(&path) {
                Some(log) if log.stamp == stamp => log,
                _ => Log {
                    stamp,
                    limits: read_log(&path),
                },
            };
            limits = log.limits.clone();
            logs.insert(path, log);
            if limits.is_some() {
                break;
            }
        }
        self.logs = logs;
        let changed = limits != self.limits;
        self.limits = limits;
        changed
    }

    pub(crate) fn limits(&self) -> Option<&CodexLimits> {
        self.limits.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_count(rate_limits: serde_json::Value, under_info: bool) -> String {
        let payload = if under_info {
            serde_json::json!({"type": "token_count", "info": {"rate_limits": rate_limits}})
        } else {
            serde_json::json!({"type": "token_count", "info": null, "rate_limits": rate_limits})
        };
        serde_json::json!({"timestamp": "2026-12-14T10:47:50.412Z", "type": "event_msg", "payload": payload})
            .to_string()
    }

    fn window_json(percent: f64, minutes: u64, resets_at: u64) -> serde_json::Value {
        serde_json::json!({"used_percent": percent, "window_minutes": minutes, "resets_at": resets_at})
    }

    fn limits_json(primary: serde_json::Value, secondary: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "limit_id": "codex",
            "primary": primary,
            "secondary": secondary,
            "plan_type": "plus",
        })
    }

    fn window(percent: u8, minutes: u64, resets_at: u64) -> CodexWindow {
        CodexWindow {
            percent,
            minutes,
            resets_at,
        }
    }

    #[test]
    fn reads_the_windows_of_a_token_count_in_either_place() {
        let weekly_only = limits_json(window_json(19.0, 10_080, 9_000), serde_json::Value::Null);
        assert_eq!(
            limits_of_line(&token_count(weekly_only.clone(), false)),
            Some(CodexLimits {
                windows: vec![window(19, 10_080, 9_000)]
            })
        );
        assert_eq!(
            limits_of_line(&token_count(weekly_only, true)),
            Some(CodexLimits {
                windows: vec![window(19, 10_080, 9_000)]
            })
        );
        let both = limits_json(
            window_json(7.9, 300, 2_000),
            window_json(42.0, 10_080, 9_000),
        );
        assert_eq!(
            limits_of_line(&token_count(both, false)),
            Some(CodexLimits {
                windows: vec![window(7, 300, 2_000), window(42, 10_080, 9_000)]
            })
        );
        let longer_first = limits_json(
            window_json(42.0, 10_080, 9_000),
            window_json(5.0, 300, 2_000),
        );
        assert_eq!(
            limits_of_line(&token_count(longer_first, false)).map(|limits| limits
                .windows
                .iter()
                .map(|w| w.minutes)
                .collect::<Vec<_>>()),
            Some(vec![300, 10_080])
        );
    }

    #[test]
    fn token_counts_without_codex_windows_record_nothing() {
        assert_eq!(
            limits_of_line(&token_count(serde_json::Value::Null, false)),
            None
        );
        let no_windows = limits_json(serde_json::Value::Null, serde_json::Value::Null);
        assert_eq!(limits_of_line(&token_count(no_windows, false)), None);
        let mut other_limit = limits_json(window_json(80.0, 300, 2_000), serde_json::Value::Null);
        other_limit["limit_id"] = "premium".into();
        assert_eq!(limits_of_line(&token_count(other_limit, false)), None);
        let unknown_length = limits_json(
            serde_json::json!({"used_percent": 3.0, "resets_at": 2_000}),
            serde_json::Value::Null,
        );
        assert_eq!(limits_of_line(&token_count(unknown_length, false)), None);
        let mention = r#"{"type":"response_item","payload":{"type":"message","content":"a \"token_count\""}}"#;
        assert_eq!(limits_of_line(mention), None);
        assert_eq!(
            limits_of_line(r#"{"type":"event_msg","payload":{"type":"token_count""#),
            None
        );
    }

    #[test]
    fn the_last_token_count_with_windows_wins() {
        let text = [
            token_count(
                limits_json(window_json(10.0, 10_080, 9_000), serde_json::Value::Null),
                false,
            ),
            token_count(
                limits_json(window_json(12.0, 10_080, 9_000), serde_json::Value::Null),
                false,
            ),
            token_count(serde_json::Value::Null, false),
            r#"{"type":"response_item","payload":{"type":"message"}}"#.to_owned(),
        ]
        .join("\n");
        assert_eq!(
            last_limits(&text),
            Some(CodexLimits {
                windows: vec![window(12, 10_080, 9_000)]
            })
        );
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "herdr-codex-{name}-{}-{:?}",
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

    fn write_log(path: &Path, lines: &[String], modified_secs: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
        set_modified(path, modified_secs);
    }

    fn set_modified(path: &Path, modified_secs: u64) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(modified_secs)),
            )
            .unwrap();
    }

    fn weekly(percent: f64) -> String {
        token_count(
            limits_json(window_json(percent, 10_080, 9_000), serde_json::Value::Null),
            false,
        )
    }

    fn weekly_percent(reader: &CodexLimitsReader) -> Option<u8> {
        reader.limits().map(|limits| limits.windows[0].percent)
    }

    #[test]
    fn the_newest_log_that_records_limits_decides() {
        let codex = TempDir::new("newest");
        let sessions = codex.0.join("sessions");
        let mut reader = CodexLimitsReader::default();
        assert!(!reader.refresh(&codex.0));
        assert_eq!(reader.limits(), None);

        let older = sessions.join("2026/12/13/rollout-2026-12-13T09-00-00-a.jsonl");
        let newer = sessions.join("2026/12/14/rollout-2026-12-14T09-00-00-b.jsonl");
        write_log(&older, &[weekly(10.0)], 1_000);
        write_log(&newer, &[weekly(20.0)], 2_000);
        std::fs::write(sessions.join("2026/12/14/notes.jsonl"), weekly(99.0)).unwrap();
        assert!(reader.refresh(&codex.0));
        assert_eq!(weekly_percent(&reader), Some(20));
        assert!(!reader.refresh(&codex.0));

        let started = sessions.join("2026/12/14/rollout-2026-12-14T10-00-00-c.jsonl");
        write_log(
            &started,
            &[r#"{"type":"session_meta","payload":{}}"#.to_owned()],
            3_000,
        );
        assert!(!reader.refresh(&codex.0));
        assert_eq!(weekly_percent(&reader), Some(20));

        write_log(&older, &[weekly(10.0), weekly(30.0)], 4_000);
        assert!(reader.refresh(&codex.0));
        assert_eq!(weekly_percent(&reader), Some(30));

        // Same size and time: the log is not read again.
        write_log(&older, &[weekly(10.0), weekly(40.0)], 4_000);
        assert!(!reader.refresh(&codex.0));
        assert_eq!(weekly_percent(&reader), Some(30));

        std::fs::remove_dir_all(&sessions).unwrap();
        assert!(reader.refresh(&codex.0));
        assert_eq!(reader.limits(), None);
    }
}
