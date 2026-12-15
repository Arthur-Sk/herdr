//! What a Claude agent's own transcript says about where it stopped: its last
//! message, how full its context is, which model answered, and a usage limit
//! it ran into. Whether that turn waits for the person comes from the session's
//! waiting record, which a Claude Code Stop hook writes. The server reads both
//! and hands the result to the TUI as reserved agent tokens, so the frozen
//! client-shell codec is unchanged, and to API clients as `AgentInfo.insight`.
//!
//! A Codex agent's context rides on the same tokens (`crate::codex_context`).
//!
//! Also here: the Claude logins this machine has (`~/.claude` and every
//! `~/.claude-<id>` with credentials, run as `claude` / `claude-<id>`) and what
//! a status line recorded about their rate limits; the Codex CLI's limits ride
//! along with them (`crate::codex_limits`).

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// "1" when the session's waiting record says its last turn waits for the
/// person.
pub(crate) const QUESTION_TOKEN: &str = "herdr.question";
/// The end of the agent's last message, for the sidebar's hover card.
pub(crate) const EXCERPT_TOKEN: &str = "herdr.excerpt";
/// Tokens in the agent's context window after its last reply.
pub(crate) const CONTEXT_TOKEN: &str = "herdr.context";
/// The size of that window, when the agent's own log records it (Codex).
pub(crate) const CONTEXT_WINDOW_TOKEN: &str = "herdr.context_window";
/// The model of the agent's last reply.
pub(crate) const MODEL_TOKEN: &str = "herdr.model";
/// The command the agent runs under: `claude` or `claude-<id>`.
pub(crate) const LOGIN_TOKEN: &str = "herdr.login";
/// JSON list of every login with what is known of its limits (`LoginStatus`).
pub(crate) const LOGINS_TOKEN: &str = "herdr.logins";
/// JSON of the Codex CLI's rate limits (`crate::codex_limits::CodexLimits`),
/// while its session logs record any.
pub(crate) const CODEX_LIMITS_TOKEN: &str = "herdr.codex_limits";
/// A usage limit stops the agent: when it resets in Unix seconds, or "login"
/// when the login itself expired.
pub(crate) const LIMIT_TOKEN: &str = "herdr.limit";
/// "1" while the server will send the continue prompt once the limit resets.
pub(crate) const CONTINUE_TOKEN: &str = "herdr.limit.continue";
/// JSON argv that resumes the agent's session under its login.
pub(crate) const RESUME_TOKEN: &str = "herdr.resume";
/// When the agent ended the turn its last message closes, in Unix seconds.
pub(crate) const STOPPED_AT_TOKEN: &str = "herdr.stopped_at";

/// Every token above, which only the server may set.
pub(crate) const ALL_TOKENS: [&str; 12] = [
    QUESTION_TOKEN,
    EXCERPT_TOKEN,
    CONTEXT_TOKEN,
    CONTEXT_WINDOW_TOKEN,
    MODEL_TOKEN,
    LOGIN_TOKEN,
    LOGINS_TOKEN,
    CODEX_LIMITS_TOKEN,
    LIMIT_TOKEN,
    CONTINUE_TOKEN,
    RESUME_TOKEN,
    STOPPED_AT_TOKEN,
];

/// How much of a transcript's end is read; a longer read follows when the last
/// reply sits further back (a huge tool result after it).
const TAIL_BYTES: u64 = 1 << 20;
const LONG_TAIL_BYTES: u64 = 8 << 20;
/// The hover card's excerpt, in characters.
const EXCERPT_CHARS: usize = 700;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TranscriptInsight {
    /// The final message of the turn the agent last ended, when nothing (a
    /// person's prompt, a tool call) came after it.
    pub(crate) last_message: Option<LastMessage>,
    /// Tokens in context after the last reply; none right after a compaction.
    pub(crate) context_tokens: Option<u64>,
    pub(crate) model: Option<String>,
    /// The newest event is a usage-limit error.
    pub(crate) limit: Option<LimitHit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastMessage {
    /// The transcript entry's uuid, so a dismissed question stays dismissed.
    pub(crate) uuid: String,
    pub(crate) excerpt: String,
    /// When the message was written, in Unix seconds.
    pub(crate) at: Option<u64>,
}

/// What the Stop hook recorded when the session last ended a turn
/// (`<waiting dir>/<session id>.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WaitingRecord {
    /// When the turn ended, in Unix seconds.
    pub(crate) at: u64,
    /// The turn ended waiting for the person.
    pub(crate) waiting: bool,
}

/// The waiting record of `session_id` in `dir`. None without a readable one,
/// or for a session id that is no plain file name.
pub(crate) fn read_waiting(dir: &Path, session_id: &str) -> Option<WaitingRecord> {
    let plain = !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return None;
    }
    let text = std::fs::read_to_string(dir.join(format!("{session_id}.json"))).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    Some(WaitingRecord {
        at: value
            .get("ts")
            .and_then(serde_json::Value::as_str)
            .and_then(parse_iso_timestamp)?,
        waiting: value.get("waiting")?.as_bool()?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitHit {
    /// A usage limit, lifted at this Unix time when the message said.
    Usage { resets_at: Option<u64> },
    /// The login itself expired: `/login` again or run under another login.
    Login,
}

impl LimitHit {
    pub(crate) fn token_value(self) -> String {
        match self {
            Self::Usage {
                resets_at: Some(at),
            } => at.to_string(),
            Self::Usage { resets_at: None } => "0".to_owned(),
            Self::Login => "login".to_owned(),
        }
    }

    pub(crate) fn from_token(value: &str) -> Option<Self> {
        match value {
            "login" => Some(Self::Login),
            "0" => Some(Self::Usage { resets_at: None }),
            value => value.parse().ok().map(|at| Self::Usage {
                resets_at: Some(at),
            }),
        }
    }

    /// Still holding the agent at `now`: a limit with a known reset is over once
    /// that time passes.
    pub(crate) fn holds_at(self, now: u64) -> bool {
        match self {
            Self::Usage {
                resets_at: Some(at),
            } => now < at,
            Self::Usage { resets_at: None } | Self::Login => true,
        }
    }
}

/// Reads what `path`'s transcript says. None when the file can't be read.
pub(crate) fn read_transcript_insight(
    path: &Path,
    utc_offset_secs: i64,
) -> Option<TranscriptInsight> {
    let (text, whole) = read_tail(path, TAIL_BYTES)?;
    let insight = parse_transcript_tail(&text, !whole, utc_offset_secs);
    if insight.model.is_some() || whole {
        return Some(insight);
    }
    let (text, whole) = read_tail(path, LONG_TAIL_BYTES)?;
    Some(parse_transcript_tail(&text, !whole, utc_offset_secs))
}

/// The last `max` bytes of a file, and whether that is all of it.
pub(crate) fn read_tail(path: &Path, max: u64) -> Option<(String, bool)> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::with_capacity((len - start) as usize);
    file.take(max).read_to_end(&mut bytes).ok()?;
    Some((String::from_utf8_lossy(&bytes).into_owned(), start == 0))
}

/// Reads transcript lines from the newest back. `cut` says the first line may
/// be the cut-off end of a longer one.
pub(crate) fn parse_transcript_tail(
    text: &str,
    cut: bool,
    utc_offset_secs: i64,
) -> TranscriptInsight {
    let mut lines = text.lines().collect::<Vec<_>>();
    if cut && !lines.is_empty() {
        lines.remove(0);
    }
    let mut insight = TranscriptInsight::default();
    // Whether the newest events after the last reply are settled: the limit by
    // the newest message of any kind, the last message by the newest reply.
    let mut limit_decided = false;
    let mut message_decided = false;
    let mut turn_open = false;
    let mut compacted = false;
    for line in lines.iter().rev() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if entry
            .get("isSidechain")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            continue;
        }
        match entry.get("type").and_then(serde_json::Value::as_str) {
            Some("assistant") => {
                let message = entry.get("message");
                let text = message_text(message);
                if entry
                    .get("isApiErrorMessage")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
                {
                    if !limit_decided {
                        read_limit(
                            &mut insight.limit,
                            &mut limit_decided,
                            limit_from_text(&text, entry_timestamp(&entry), utc_offset_secs),
                        );
                    }
                    continue;
                }
                limit_decided = true;
                let model = message
                    .and_then(|message| message.get("model"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|model| !model.starts_with('<'));
                if insight.model.is_none() {
                    insight.model = model.map(str::to_owned);
                }
                if insight.context_tokens.is_none() && !compacted {
                    insight.context_tokens = message
                        .and_then(|message| message.get("usage"))
                        .map(context_tokens)
                        .filter(|tokens| *tokens > 0);
                }
                if !message_decided {
                    message_decided = true;
                    let calls_tool = message_has_block(message, "tool_use");
                    if !turn_open && !calls_tool && !text.trim().is_empty() {
                        insight.last_message = Some(LastMessage {
                            uuid: entry
                                .get("uuid")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                            excerpt: excerpt(&text),
                            at: entry
                                .get("timestamp")
                                .and_then(serde_json::Value::as_str)
                                .and_then(parse_iso_timestamp),
                        });
                    }
                }
                if insight.model.is_some() && (insight.context_tokens.is_some() || compacted) {
                    break;
                }
            }
            Some("user") => {
                if entry.get("isMeta").and_then(serde_json::Value::as_bool) == Some(true) {
                    continue;
                }
                if !says_nothing_of_the_limit(entry.get("message")) {
                    limit_decided = true;
                }
                if !message_decided {
                    turn_open = true;
                }
            }
            Some("system")
                if !limit_decided
                    && entry.get("subtype").and_then(serde_json::Value::as_str)
                        == Some("local_command") =>
            {
                if let Some(limit) = command_limit(&entry, utc_offset_secs) {
                    read_limit(&mut insight.limit, &mut limit_decided, limit);
                }
            }
            Some("system")
                if !limit_decided
                    && entry.get("subtype").and_then(serde_json::Value::as_str)
                        == Some("informational") =>
            {
                if let Some(limit) = notice_limit(&entry, utc_offset_secs) {
                    read_limit(&mut insight.limit, &mut limit_decided, Some(limit));
                }
            }
            Some("system")
                if entry.get("subtype").and_then(serde_json::Value::as_str)
                    == Some("compact_boundary")
                    && insight.context_tokens.is_none() =>
            {
                compacted = true;
                if !message_decided {
                    turn_open = true;
                    message_decided = true;
                }
            }
            _ => {}
        }
    }
    insight
}

/// Reads what an entry says of the limit, newest first, into `limit` until
/// `decided`. A usage limit that names no time ("Goal paused · usage limit
/// reached · continues automatically when it resets") takes the time of the
/// limit entry it follows, if that one names it.
fn read_limit(limit: &mut Option<LimitHit>, decided: &mut bool, said: Option<LimitHit>) {
    const UNTIMED: Option<LimitHit> = Some(LimitHit::Usage { resets_at: None });
    if said == UNTIMED {
        *limit = UNTIMED;
        return;
    }
    if *limit != UNTIMED || matches!(said, Some(LimitHit::Usage { resets_at: Some(_) })) {
        *limit = said;
    }
    *decided = true;
}

/// Entries Claude Code writes as the person's while a limit stops the agent,
/// with no call to the API behind them: a slash command and its output, a `!`
/// shell command, a background task's notice (queued until the limit lifts).
/// The newest of them says nothing of whether the limit still holds.
const LIMIT_SILENT_PREFIXES: [&str; 6] = [
    "<command-name>",
    "<command-message>",
    "<local-command-",
    "<bash-input>",
    "<bash-std",
    "<task-notification>",
];

fn says_nothing_of_the_limit(message: Option<&serde_json::Value>) -> bool {
    let text = message_text(message);
    let text = text.trim_start();
    LIMIT_SILENT_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// What a local command's output says of the limit: `/compact` failing on it
/// ("Error during compaction: You've hit your 5-hour limit · resets 3:20pm")
/// holds the agent, a successful `/login` lifts it. None for any other command.
fn command_limit(entry: &serde_json::Value, utc_offset_secs: i64) -> Option<Option<LimitHit>> {
    let content = entry.get("content").and_then(serde_json::Value::as_str)?;
    if content.contains("<local-command-stderr>") {
        return limit_from_text(content, entry_timestamp(entry), utc_offset_secs).map(Some);
    }
    content.contains("Login successful").then_some(None)
}

/// What a notice Claude Code writes after a turn says of the limit: "Usage
/// limit reached · set to continue automatically at 7:30pm" holds the agent.
/// None for any other notice.
fn notice_limit(entry: &serde_json::Value, utc_offset_secs: i64) -> Option<LimitHit> {
    let content = entry.get("content").and_then(serde_json::Value::as_str)?;
    limit_from_text(content, entry_timestamp(entry), utc_offset_secs)
}

fn entry_timestamp(entry: &serde_json::Value) -> Option<u64> {
    entry
        .get("timestamp")
        .and_then(serde_json::Value::as_str)
        .and_then(parse_iso_timestamp)
}

fn message_text(message: Option<&serde_json::Value>) -> String {
    let Some(content) = message.and_then(|message| message.get("content")) else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block.get("type").and_then(serde_json::Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(serde_json::Value::as_str))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn message_has_block(message: Option<&serde_json::Value>, kind: &str) -> bool {
    message
        .and_then(|message| message.get("content"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|blocks| {
            blocks
                .iter()
                .any(|block| block.get("type").and_then(serde_json::Value::as_str) == Some(kind))
        })
}

fn context_tokens(usage: &serde_json::Value) -> u64 {
    [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "output_tokens",
    ]
    .into_iter()
    .filter_map(|key| usage.get(key).and_then(serde_json::Value::as_u64))
    .sum()
}

fn paragraphs(text: &str) -> Vec<&str> {
    let mut paragraphs = Vec::new();
    let mut start = None;
    let mut end = 0;
    for (offset, line) in line_offsets(text) {
        if line.trim().is_empty() {
            if let Some(from) = start.take() {
                paragraphs.push(&text[from..end]);
            }
        } else {
            start.get_or_insert(offset);
            end = offset + line.len();
        }
    }
    if let Some(from) = start {
        paragraphs.push(&text[from..end]);
    }
    paragraphs
}

fn line_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    text.split('\n').map(move |line| {
        let at = offset;
        offset += line.len() + 1;
        (at, line)
    })
}

/// The end of a message for the hover card: whole last paragraphs that fit,
/// or the tail of a longer last one. Markdown emphasis is dropped.
pub(crate) fn excerpt(text: &str) -> String {
    let clean = |paragraph: &str| paragraph.replace("**", "").replace('`', "");
    let mut taken = Vec::new();
    let mut length = 0;
    for paragraph in paragraphs(text).into_iter().rev() {
        let paragraph = clean(paragraph);
        let chars = paragraph.chars().count();
        if !taken.is_empty() && length + chars > EXCERPT_CHARS {
            break;
        }
        length += chars;
        taken.push(paragraph);
        if length >= EXCERPT_CHARS {
            break;
        }
    }
    taken.reverse();
    let joined = taken.join("\n\n").trim_end().to_owned();
    let chars = joined.chars().count();
    if chars <= EXCERPT_CHARS {
        return joined;
    }
    let tail = joined
        .chars()
        .skip(chars - EXCERPT_CHARS)
        .collect::<String>();
    format!("…{}", tail.trim_start())
}

/// Reads a limit message: "You've hit your 5-hour limit · resets 6:30pm
/// (Europe/Riga)", "… · resets Nov 20, 3pm", "Usage limit reached · set to
/// continue automatically at 7:30pm", the older "usage limit
/// reached|<unix>", and "Login reached its time limit · Please run /login".
/// Other API errors (network, overload) are no limit.
pub(crate) fn limit_from_text(
    text: &str,
    at: Option<u64>,
    utc_offset_secs: i64,
) -> Option<LimitHit> {
    let lower = text.to_lowercase();
    if lower.contains("/login") || lower.contains("oauth token has expired") {
        return Some(LimitHit::Login);
    }
    if !lower.contains("limit") {
        return None;
    }
    if !(lower.contains("hit your") || lower.contains("limit reached") || lower.contains("resets"))
    {
        return None;
    }
    if let Some((_, rest)) = text.split_once('|') {
        if let Ok(at) = rest.trim().parse::<u64>() {
            return Some(LimitHit::Usage {
                resets_at: Some(at),
            });
        }
    }
    let resets_at = ["resets", "automatically at"].iter().find_map(|marker| {
        let index = lower.find(marker)?;
        parse_reset_time(&lower[index + marker.len()..], at?, utc_offset_secs)
    });
    Some(LimitHit::Usage { resets_at })
}

/// "6:30pm", "12am", "18:30", optionally after a date: "nov 20, 3pm",
/// "nov 20 at 3pm". The next such local time after `at`.
fn parse_reset_time(text: &str, at: u64, utc_offset_secs: i64) -> Option<u64> {
    static TIME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"^\s*(?:(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})(?:,|\s+at)?\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?",
        )
        .expect("reset time pattern")
    });
    let captures = TIME.captures(text)?;
    let mut hour = captures.get(3)?.as_str().parse::<i64>().ok()?;
    let minute = captures
        .get(4)
        .map_or(Some(0), |minute| minute.as_str().parse::<i64>().ok())?;
    match captures.get(5).map(|meridiem| meridiem.as_str()) {
        Some("am") if hour == 12 => hour = 0,
        Some("pm") if hour < 12 => hour += 12,
        _ => {}
    }
    if hour > 23 || minute > 59 {
        return None;
    }
    let local_at = at as i64 + utc_offset_secs;
    let clock = hour * 3600 + minute * 60;
    let local = match (captures.get(1), captures.get(2)) {
        (Some(month), Some(day)) => {
            let month = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ]
            .iter()
            .position(|name| *name == month.as_str())? as u8
                + 1;
            let day = day.as_str().parse::<u8>().ok()?;
            let today = time::OffsetDateTime::from_unix_timestamp(local_at).ok()?;
            let mut year = today.year();
            loop {
                let date =
                    time::Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day)
                        .ok()?;
                let local = date.midnight().assume_utc().unix_timestamp() + clock;
                if local > local_at || year > today.year() {
                    break local;
                }
                year += 1;
            }
        }
        _ => {
            let day_start = local_at - local_at.rem_euclid(86_400);
            let mut local = day_start + clock;
            if local <= local_at {
                local += 86_400;
            }
            local
        }
    };
    u64::try_from(local - utc_offset_secs).ok()
}

/// "2026-11-17T10:43:57.064Z" as Unix seconds.
pub(crate) fn parse_iso_timestamp(value: &str) -> Option<u64> {
    let value = value.strip_suffix('Z')?;
    let (date, clock) = value.split_once('T')?;
    let mut date = date.split('-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let clock = clock.split('.').next()?;
    let mut clock = clock.split(':').map(str::parse::<i64>);
    let (hour, minute, second) = (
        clock.next()?.ok()?,
        clock.next()?.ok()?,
        clock.next()?.ok()?,
    );
    let date = time::Date::from_calendar_date(
        i32::try_from(year).ok()?,
        time::Month::try_from(u8::try_from(month).ok()?).ok()?,
        u8::try_from(day).ok()?,
    )
    .ok()?;
    let unix = date.midnight().assume_utc().unix_timestamp() + hour * 3600 + minute * 60 + second;
    u64::try_from(unix).ok()
}

/// A Claude session's transcript under any login's projects directory (all
/// logins usually share `~/.claude/projects`).
pub(crate) fn find_transcript(home: &Path, session_id: &str) -> Option<PathBuf> {
    let name = format!("{session_id}.jsonl");
    for config_dir in login_config_dirs(home) {
        let Ok(projects) = std::fs::read_dir(config_dir.join("projects")) else {
            continue;
        };
        for project in projects.flatten() {
            let candidate = project.path().join(&name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn login_config_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![home.join(".claude")];
    if let Ok(entries) = std::fs::read_dir(home) {
        let mut others = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.starts_with(".claude-").then(|| entry.path())
            })
            .filter(|path| path.is_dir())
            .collect::<Vec<_>>();
        others.sort();
        dirs.extend(others);
    }
    dirs
}

/// The logins this machine has: `claude` for `~/.claude` and `claude-<id>` for
/// each `~/.claude-<id>`, wherever credentials are stored.
pub(crate) fn discover_logins(home: &Path) -> Vec<String> {
    login_config_dirs(home)
        .into_iter()
        .filter(|dir| dir.join(".credentials.json").is_file())
        .filter_map(|dir| {
            let name = dir.file_name()?.to_str()?;
            Some(format!("claude{}", name.strip_prefix(".claude")?))
        })
        .collect()
}

/// The login a Claude resume command runs under: its program, when that is
/// `claude` or a `claude-<id>` wrapper.
pub(crate) fn login_of_argv(argv: &[String]) -> Option<&str> {
    let program = argv.first()?;
    let name = program.rsplit('/').next()?;
    (name == "claude" || name.starts_with("claude-")).then_some(name)
}

/// What a status line recorded of a session's rate limits
/// (`<login dir>/usage/<session>.json`, written from Claude Code's
/// `rate_limits`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct UsageRecord {
    pub(crate) recorded_at: u64,
    pub(crate) five_hour_percent: Option<u8>,
    pub(crate) five_hour_resets_at: Option<u64>,
    pub(crate) week_percent: Option<u8>,
    pub(crate) week_resets_at: Option<u64>,
}

pub(crate) fn read_usage(home: &Path, session_id: &str) -> Option<UsageRecord> {
    let name = format!("{session_id}.json");
    login_config_dirs(home)
        .into_iter()
        .filter_map(|dir| std::fs::read_to_string(dir.join("usage").join(&name)).ok())
        .filter_map(|text| parse_usage(&text))
        .max_by_key(|record| record.recorded_at)
}

fn parse_usage(text: &str) -> Option<UsageRecord> {
    usage_of_value(&serde_json::from_str::<serde_json::Value>(text).ok()?)
}

fn usage_of_value(value: &serde_json::Value) -> Option<UsageRecord> {
    let percent = |window: &str| {
        value
            .pointer(&format!("/{window}/used_percentage"))
            .and_then(serde_json::Value::as_f64)
            .map(|percent| percent.clamp(0.0, 255.0) as u8)
    };
    let resets_at = |window: &str| {
        value
            .pointer(&format!("/{window}/resets_at"))
            .and_then(serde_json::Value::as_f64)
            .map(|at| at as u64)
    };
    Some(UsageRecord {
        recorded_at: value.get("recorded_at")?.as_u64()?,
        five_hour_percent: percent("five_hour"),
        five_hour_resets_at: resets_at("five_hour"),
        week_percent: percent("seven_day"),
        week_resets_at: resets_at("seven_day"),
    })
}

/// A usage record with the login that wrote it.
fn parse_login_usage(text: &str) -> Option<(String, UsageRecord)> {
    let value = serde_json::from_str::<serde_json::Value>(text).ok()?;
    let login = value.get("login")?.as_str()?.to_owned();
    Some((login, usage_of_value(&value)?))
}

/// One rate-limit window of a login: the share used and when it resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UsageWindow {
    pub(crate) percent: u8,
    pub(crate) resets_at: u64,
}

impl UsageWindow {
    /// The window that resets last; within one window the share used only grows.
    fn fold(known: Option<Self>, percent: Option<u8>, resets_at: Option<u64>) -> Option<Self> {
        let Some((percent, resets_at)) = percent.zip(resets_at) else {
            return known;
        };
        let seen = Self { percent, resets_at };
        Some(match known {
            Some(known) if known.resets_at > resets_at => known,
            Some(known) if known.resets_at == resets_at => Self {
                percent: known.percent.max(percent),
                resets_at,
            },
            _ => seen,
        })
    }

    /// The window while it has not reset yet.
    pub(crate) fn current(window: Option<Self>, now: u64) -> Option<Self> {
        window.filter(|window| window.resets_at > now)
    }
}

/// What every usage record of one login says of its limits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LoginUsage {
    pub(crate) five_hour: Option<UsageWindow>,
    pub(crate) week: Option<UsageWindow>,
}

impl LoginUsage {
    fn add(&mut self, record: &UsageRecord) {
        self.five_hour = UsageWindow::fold(
            self.five_hour,
            record.five_hour_percent,
            record.five_hour_resets_at,
        );
        self.week = UsageWindow::fold(self.week, record.week_percent, record.week_resets_at);
    }
}

#[derive(Debug)]
struct UsageFile {
    stamp: Option<(u64, std::time::SystemTime)>,
    record: Option<(String, UsageRecord)>,
}

/// Every session's usage record, in a pane or not; a file is reread only when it changed.
#[derive(Debug, Default)]
pub(crate) struct UsageRecords {
    files: std::collections::HashMap<PathBuf, UsageFile>,
    by_login: std::collections::HashMap<String, LoginUsage>,
}

impl UsageRecords {
    /// Rereads the records that changed. True when a login's usage changed.
    pub(crate) fn refresh(&mut self, home: &Path) -> bool {
        let mut files = std::collections::HashMap::with_capacity(self.files.len());
        for dir in login_config_dirs(home) {
            let Ok(entries) = std::fs::read_dir(dir.join("usage")) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|extension| extension != "json") {
                    continue;
                }
                let stamp = std::fs::metadata(&path).ok().map(|metadata| {
                    (
                        metadata.len(),
                        metadata.modified().unwrap_or(std::time::UNIX_EPOCH),
                    )
                });
                let file = match self.files.remove(&path) {
                    Some(file) if file.stamp == stamp => file,
                    _ => UsageFile {
                        stamp,
                        record: std::fs::read_to_string(&path)
                            .ok()
                            .and_then(|text| parse_login_usage(&text)),
                    },
                };
                files.insert(path, file);
            }
        }
        self.files = files;
        let mut by_login = std::collections::HashMap::<String, LoginUsage>::new();
        for (login, record) in self.files.values().filter_map(|file| file.record.as_ref()) {
            by_login.entry(login.clone()).or_default().add(record);
        }
        let changed = by_login != self.by_login;
        self.by_login = by_login;
        changed
    }

    pub(crate) fn of_login(&self, login: &str) -> LoginUsage {
        self.by_login.get(login).copied().unwrap_or_default()
    }
}

/// One login as the relaunch picker shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct LoginStatus {
    pub(crate) login: String,
    /// Agents running under it now.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) agents: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) five_hour_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) five_hour_resets_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) week_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) week_resets_at: Option<u64>,
    /// An agent under it hit a limit: when it lifts, or 0 when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) limited_until: Option<u64>,
    /// An agent under it was told to log in again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) login_expired: bool,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// A Claude session that exited in a pane and left the shell prompt after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExitedSession {
    pub(crate) session_id: String,
    /// The command that ran it, when the pane still shows it, else the resume
    /// command Claude printed.
    pub(crate) argv: Vec<String>,
}

/// Reads a pane's recent text for a Claude session that exited cleanly: its
/// "Resume this session with:" note, then nothing but an idle shell prompt.
/// A session that failed to start shows an error instead and is left alone.
pub(crate) fn exited_session(text: &str) -> Option<ExitedSession> {
    static RESUME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?:--resume|-r)\s+([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})",
        )
        .expect("resume pattern")
    });
    let lines = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();
    let (prompt, before) = lines.split_last()?;
    let prompt = prompt.trim();
    if !(prompt.ends_with('$') || prompt.ends_with('#') || prompt.ends_with('%')) {
        return None;
    }
    let printed = before.last()?;
    let note = before.get(before.len().checked_sub(2)?)?;
    if !note
        .trim()
        .eq_ignore_ascii_case("resume this session with:")
    {
        return None;
    }
    let session_id = RESUME.captures(printed)?.get(1)?.as_str().to_owned();
    let typed = before.iter().rev().skip(2).find_map(|line| {
        let (_, command) = line.rsplit_once("$ ")?;
        let argv = command
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        (login_of_argv(&argv).is_some() && command.contains(session_id.as_str())).then_some(argv)
    });
    let argv = typed.unwrap_or_else(|| {
        printed
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    login_of_argv(&argv)?;
    Some(ExitedSession { session_id, argv })
}

/// The newest title a transcript gives its session: one set with /rename, or
/// the one Claude generated.
pub(crate) fn transcript_title(path: &Path) -> Option<String> {
    let (text, whole) = read_tail(path, TAIL_BYTES)?;
    let mut lines = text.lines().collect::<Vec<_>>();
    if !whole && !lines.is_empty() {
        lines.remove(0);
    }
    let mut generated = None;
    for line in lines.iter().rev() {
        if !line.contains("-title") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match entry.get("type").and_then(serde_json::Value::as_str) {
            Some("custom-title") => {
                if let Some(title) = entry.get("customTitle").and_then(serde_json::Value::as_str) {
                    return Some(title.to_owned());
                }
            }
            Some("ai-title") if generated.is_none() => {
                generated = entry
                    .get("aiTitle")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
            }
            _ => {}
        }
    }
    generated
}

/// What to do once a Claude agent asked to exit has gone (fork).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AfterAgentExit {
    /// Type this command into the shell the agent leaves.
    Relaunch(Vec<String>),
    /// Close the pane.
    Finish,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingAgentExit {
    pub(crate) then: AfterAgentExit,
    pub(crate) requested_at: std::time::Instant,
    pub(crate) exited_at: Option<std::time::Instant>,
    /// Enter was sent again because "/exit" stayed in the prompt.
    pub(crate) retried: bool,
}

/// What the server keeps per terminal about the Claude session in it.
#[derive(Debug, Clone, Default)]
pub(crate) struct AgentInsightState {
    /// The session the rest belongs to; a new session starts afresh.
    pub(crate) session_id: Option<String>,
    /// The transcript, as the session's hook reported it or as found by id.
    pub(crate) transcript_path: Option<PathBuf>,
    /// Size and modification time of the transcript when last read.
    pub(crate) stamp: Option<(u64, std::time::SystemTime)>,
    pub(crate) read_at: Option<std::time::Instant>,
    /// When the transcript was last looked for by session id.
    pub(crate) searched_at: Option<std::time::Instant>,
    /// Whether the clients were last told the limit holds.
    pub(crate) limit_shown: bool,
    pub(crate) insight: TranscriptInsight,
    pub(crate) usage: Option<UsageRecord>,
    pub(crate) usage_read_at: Option<std::time::Instant>,
    /// The session's waiting record, and its file's size and modification
    /// time when last read.
    pub(crate) waiting: Option<WaitingRecord>,
    pub(crate) waiting_stamp: Option<(u64, std::time::SystemTime)>,
    /// The uuid of a question the person chose not to answer.
    pub(crate) dismissed_question: Option<String>,
    /// What to send once the current limit lifts.
    pub(crate) continue_text: Option<String>,
}

impl AgentInsightState {
    /// The question to show: a waiting record written no earlier than the
    /// last message says the turn waits, and the person did not dismiss it.
    pub(crate) fn open_question(&self) -> Option<&LastMessage> {
        let record = self.waiting.filter(|record| record.waiting)?;
        self.insight
            .last_message
            .as_ref()
            .filter(|message| message.at.is_none_or(|at| record.at >= at))
            .filter(|message| self.dismissed_question.as_deref() != Some(message.uuid.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(value: serde_json::Value) -> String {
        value.to_string()
    }

    fn reply(uuid: &str, text: &str, input: u64) -> String {
        line(serde_json::json!({
            "type": "assistant",
            "uuid": uuid,
            "timestamp": "2026-11-17T10:00:00.000Z",
            "message": {
                "model": "claude-opus-5-5",
                "content": [{"type": "text", "text": text}],
                "usage": {"input_tokens": input, "cache_read_input_tokens": 1000, "output_tokens": 10},
            },
        }))
    }

    fn prompt(text: &str) -> String {
        line(serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": text},
        }))
    }

    fn limit_error(text: &str) -> String {
        line(serde_json::json!({
            "type": "assistant",
            "isApiErrorMessage": true,
            "timestamp": "2026-11-17T10:00:00.000Z",
            "message": {"model": "<synthetic>", "content": [{"type": "text", "text": text}]},
        }))
    }

    fn tail(lines: &[String]) -> TranscriptInsight {
        parse_transcript_tail(&lines.join("\n"), false, 0)
    }

    #[test]
    fn the_reply_that_ends_a_turn_is_the_last_message() {
        let insight = tail(&[
            prompt("сделай"),
            reply(
                "u1",
                "Готово.\n\nВарианты: **A** или **B**. Какой берём?",
                5000,
            ),
            line(serde_json::json!({"type": "system", "subtype": "turn_duration"})),
            line(serde_json::json!({"type": "cost-state"})),
        ]);
        let message = insight.last_message.expect("last message");
        assert_eq!(message.uuid, "u1");
        assert_eq!(
            message.excerpt,
            "Готово.\n\nВарианты: A или B. Какой берём?"
        );
        assert_eq!(insight.context_tokens, Some(6010));
        assert_eq!(insight.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(insight.limit, None);
    }

    #[test]
    fn a_prompt_after_the_reply_means_the_turn_is_not_waiting() {
        let insight = tail(&[reply("u1", "Какой берём?", 10), prompt("а")]);
        assert_eq!(insight.last_message, None);
        assert_eq!(insight.context_tokens, Some(1020));
    }

    /// A background task's notice starts a turn too: the reply that ends it
    /// is judged afresh.
    #[test]
    fn a_turn_the_agent_starts_itself_replaces_the_question() {
        let insight = tail(&[
            reply("u1", "Какой берём?", 10),
            prompt("<task-notification><status>completed</status></task-notification>"),
            reply("u2", "Пайплайн зелёный, влил.", 20),
        ]);
        let message = insight.last_message.expect("last message");
        assert_eq!(message.uuid, "u2");
    }

    #[test]
    fn a_tool_call_is_no_final_message() {
        let call = line(serde_json::json!({
            "type": "assistant",
            "uuid": "u2",
            "message": {"model": "claude-opus-5-5", "content": [{"type": "tool_use", "name": "Bash"}],
                        "usage": {"input_tokens": 7}},
        }));
        assert_eq!(
            tail(&[reply("u1", "Что делаем?", 1), call]).last_message,
            None
        );
    }

    #[test]
    fn a_compaction_hides_the_old_context_size() {
        let insight = tail(&[
            reply("u1", "Готово.", 300_000),
            line(serde_json::json!({"type": "system", "subtype": "compact_boundary"})),
            line(
                serde_json::json!({"type": "user", "isCompactSummary": true, "message": {"content": "summary"}}),
            ),
        ]);
        assert_eq!(insight.context_tokens, None);
        assert_eq!(insight.last_message, None);
        assert_eq!(insight.model.as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn the_newest_limit_error_holds_the_agent_until_a_prompt_follows() {
        // 10:00 UTC; 6:30pm at UTC+2 is 16:30 UTC.
        let error = limit_error("You've hit your 5-hour limit · resets 6:30pm (Europe/Riga)");
        let insight = parse_transcript_tail(
            &[reply("u1", "x", 1), error.clone()].join("\n"),
            false,
            7200,
        );
        let at = parse_iso_timestamp("2026-11-17T16:30:00.000Z").unwrap();
        assert_eq!(
            insight.limit,
            Some(LimitHit::Usage {
                resets_at: Some(at)
            })
        );
        let insight = tail(&[reply("u1", "x", 1), error, prompt("продолжай")]);
        assert_eq!(insight.limit, None);
    }

    fn local_command(content: &str) -> String {
        line(serde_json::json!({
            "type": "system",
            "subtype": "local_command",
            "timestamp": "2026-11-17T10:00:00.000Z",
            "content": content,
        }))
    }

    /// Seen on 2026-11-23: background agents reported in while the limit held
    /// (Claude Code queued their notices without calling the API), then the
    /// person ran /compact, which failed on the same limit. The row left the
    /// limit group for idle.
    #[test]
    fn commands_and_queued_notices_keep_the_limit() {
        let error = limit_error("You've hit your 5-hour limit · resets 3:20pm (Europe/Riga)");
        let held = Some(LimitHit::Usage {
            resets_at: Some(parse_iso_timestamp("2026-11-17T13:20:00.000Z").unwrap()),
        });
        let insight = parse_transcript_tail(
            &[
                reply("u1", "x", 1),
                error,
                prompt("<task-notification>\n<status>failed</status>\n</task-notification>"),
                line(serde_json::json!({
                    "type": "user", "isMeta": true,
                    "message": {"content": "<local-command-caveat>The command below…</local-command-caveat>"},
                })),
                prompt(
                    "<command-name>/compact</command-name>\n            <command-message>compact</command-message>",
                ),
                local_command(
                    "<local-command-stderr>Error during compaction: You've hit your 5-hour limit · resets 3:20pm (Europe/Riga)</local-command-stderr>",
                ),
                prompt("<bash-input>ls</bash-input>"),
                prompt("<bash-stdout>a</bash-stdout><bash-stderr></bash-stderr>"),
            ]
            .join("\n"),
            false,
            7200,
        );
        assert_eq!(insight.limit, held);
    }

    fn notice(content: &str) -> String {
        line(serde_json::json!({
            "type": "system",
            "subtype": "informational",
            "content": content,
            "isMeta": false,
            "timestamp": "2026-12-07T16:06:22.157Z",
            "level": "notice",
        }))
    }

    /// Claude Code 2.1.337 writes the stop as a notice after the turn's last
    /// reply instead of an API error.
    #[test]
    fn a_usage_limit_notice_holds_the_agent_until_a_prompt_or_reply_follows() {
        let limit = notice("Usage limit reached · set to continue automatically at 7:30pm");
        // 16:06 UTC is 18:06 in Riga (UTC+2); 7:30pm there is 17:30 UTC.
        let insight = parse_transcript_tail(
            &[
                reply("u1", "Лимит исчерпан, остановился.", 1),
                line(serde_json::json!({"type": "system", "subtype": "stop_hook_summary"})),
                limit.clone(),
                line(serde_json::json!({"type": "system", "subtype": "turn_duration"})),
            ]
            .join("\n"),
            false,
            7200,
        );
        assert_eq!(
            insight.limit,
            Some(LimitHit::Usage {
                resets_at: Some(parse_iso_timestamp("2026-12-07T17:30:00.000Z").unwrap()),
            })
        );
        assert_eq!(
            insight.last_message.map(|message| message.uuid),
            Some("u1".to_owned())
        );
        let held = |after: String| {
            tail(&[
                reply("u1", "x", 1),
                limit.clone(),
                prompt("<task-notification><status>completed</status></task-notification>"),
                after,
            ])
            .limit
        };
        assert_eq!(held(prompt("продолжай")), None);
        assert_eq!(held(reply("u2", "Продолжаю.", 1)), None);
        assert!(held(prompt("<bash-input>ls</bash-input>")).is_some());
        // Other notices say nothing of a limit.
        let insight = tail(&[
            reply("u1", "x", 1),
            notice("Artifact comment monitor for https://claude.ai/artifact/x didn't resume"),
        ]);
        assert_eq!(insight.limit, None);
    }

    /// Station's transcript on 2026-12-07: a goal paused on the limit with a
    /// notice that names no time, after the API error that does.
    #[test]
    fn a_limit_notice_without_a_time_keeps_the_time_of_the_limit_before_it() {
        let system = |at: &str, content: &str| {
            line(serde_json::json!({
                "type": "system", "subtype": "informational", "timestamp": at,
                "content": content, "isMeta": false, "level": "notice",
            }))
        };
        let lines = [
            reply("u1", "x", 1),
            system(
                "2026-12-07T15:56:31.328Z",
                "Usage limit reached · set to continue automatically at 7:30pm",
            ),
            line(serde_json::json!({
                "type": "user", "timestamp": "2026-12-07T15:57:41.837Z",
                "message": {"role": "user", "content": "<task-notification>\n<summary>Goal check-in: continuing after the last turn ended early</summary>\n</task-notification>"},
            })),
            line(serde_json::json!({
                "type": "user", "isMeta": true, "timestamp": "2026-12-07T15:57:41.863Z",
                "message": {"role": "user", "content": "[Earlier usage-limit notes no longer apply. Continue working normally. Don't mention this to the user.]"},
            })),
            line(serde_json::json!({
                "type": "assistant", "isApiErrorMessage": true, "timestamp": "2026-12-07T15:57:42.232Z",
                "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "You've hit your 5-hour limit · resets 7:30pm (Europe/Riga)"}]},
            })),
            system(
                "2026-12-07T15:57:42.235Z",
                "Goal paused · usage limit reached · continues automatically when it resets",
            ),
            system(
                "2026-12-07T17:23:10.424Z",
                "Automatic continue cancelled · /rate-limit-options to wait again",
            ),
        ];
        let limit = parse_transcript_tail(&lines.join("\n"), false, 7200).limit;
        let at = parse_iso_timestamp("2026-12-07T17:30:00.000Z").unwrap();
        assert_eq!(
            limit,
            Some(LimitHit::Usage {
                resets_at: Some(at)
            })
        );
        assert!(!limit.unwrap().holds_at(at));
        // With no timed limit before it, the notice holds without a time.
        let untimed = tail(&[
            reply("u1", "x", 1),
            notice("Goal paused · usage limit reached · continues automatically when it resets"),
        ]);
        assert_eq!(untimed.limit, Some(LimitHit::Usage { resets_at: None }));
        // A prompt between them ends the older limit.
        let untimed = tail(&[
            limit_error("You've hit your 5-hour limit · resets 7:30pm (Europe/Riga)"),
            prompt("продолжай"),
            notice("Goal paused · usage limit reached · continues automatically when it resets"),
        ]);
        assert_eq!(untimed.limit, Some(LimitHit::Usage { resets_at: None }));
    }

    #[test]
    fn a_command_that_ran_into_the_limit_holds_the_agent() {
        let insight = tail(&[
            reply("u1", "x", 1),
            prompt("<command-name>/compact</command-name>"),
            local_command(
                "<local-command-stderr>Error during compaction: You've hit your weekly limit · resets Nov 20, 3pm (Europe/Riga)</local-command-stderr>",
            ),
        ]);
        assert_eq!(
            insight.limit,
            Some(LimitHit::Usage {
                resets_at: Some(parse_iso_timestamp("2026-11-20T15:00:00.000Z").unwrap()),
            })
        );
        // Other commands say nothing either way.
        let insight = tail(&[
            reply("u1", "x", 1),
            limit_error("You've hit your session limit · resets 11am"),
            local_command("<local-command-stdout>Set model to Opus</local-command-stdout>"),
        ]);
        assert!(matches!(insight.limit, Some(LimitHit::Usage { .. })));
    }

    #[test]
    fn a_login_lifts_an_expired_login() {
        let expired = limit_error("Login reached its time limit · Please run /login");
        assert_eq!(
            tail(&[reply("u1", "x", 1), expired.clone()]).limit,
            Some(LimitHit::Login)
        );
        let insight = tail(&[
            reply("u1", "x", 1),
            expired,
            local_command("<command-name>/login</command-name>"),
            local_command("<local-command-stdout>Login successful</local-command-stdout>"),
        ]);
        assert_eq!(insight.limit, None);
    }

    #[test]
    fn reads_limit_messages() {
        let at = parse_iso_timestamp("2026-11-17T10:00:00.000Z").unwrap();
        let hit = |text| limit_from_text(text, Some(at), 7200);
        let utc = |value| Some(parse_iso_timestamp(value).unwrap());
        assert_eq!(
            hit("You've hit your 5-hour limit · resets 12am (Europe/Riga)"),
            Some(LimitHit::Usage {
                resets_at: utc("2026-11-17T22:00:00.000Z")
            })
        );
        assert_eq!(
            hit("You've hit your weekly limit · resets Nov 20, 3pm (Europe/Riga)"),
            Some(LimitHit::Usage {
                resets_at: utc("2026-11-20T13:00:00.000Z")
            })
        );
        // 11:00 local has passed at 12:00 local: tomorrow.
        assert_eq!(
            hit("You've hit your session limit · resets 11am"),
            Some(LimitHit::Usage {
                resets_at: utc("2026-11-18T09:00:00.000Z")
            })
        );
        assert_eq!(
            hit("Usage limit reached · set to continue automatically at 7:30pm"),
            Some(LimitHit::Usage {
                resets_at: utc("2026-11-17T17:30:00.000Z")
            })
        );
        assert_eq!(
            hit("Claude AI usage limit reached|1794913200"),
            Some(LimitHit::Usage {
                resets_at: Some(1_794_913_200)
            })
        );
        assert_eq!(
            hit("Login reached its time limit · Please run /login"),
            Some(LimitHit::Login)
        );
        assert_eq!(
            hit("API Error: Can't reach the API server — check your internet or DNS (ENOTFOUND)"),
            None
        );
    }

    fn waiting_state(waiting: Option<WaitingRecord>) -> AgentInsightState {
        AgentInsightState {
            session_id: Some("s1".into()),
            insight: TranscriptInsight {
                last_message: Some(LastMessage {
                    uuid: "a1".into(),
                    excerpt: "Готово. Какой берём?".into(),
                    at: Some(1_000),
                }),
                ..TranscriptInsight::default()
            },
            waiting,
            ..AgentInsightState::default()
        }
    }

    /// Whether a turn waits for the person is the Stop hook's call; a
    /// question mark in the text alone asks nothing.
    #[test]
    fn only_a_waiting_record_no_older_than_the_last_message_asks() {
        let record = |at, waiting| Some(WaitingRecord { at, waiting });
        assert!(waiting_state(None).open_question().is_none());
        assert_eq!(
            waiting_state(record(1_000, true))
                .open_question()
                .map(|message| message.uuid.as_str()),
            Some("a1")
        );
        assert!(
            waiting_state(record(999, true)).open_question().is_none(),
            "a record of an earlier turn"
        );
        assert!(waiting_state(record(1_005, false))
            .open_question()
            .is_none());
        let mut dismissed = waiting_state(record(1_005, true));
        dismissed.dismissed_question = Some("a1".into());
        assert!(dismissed.open_question().is_none());
    }

    #[test]
    fn reads_waiting_records() {
        let dir = TempHome::new("waiting");
        std::fs::write(
            dir.path().join("s1.json"),
            r#"{"ts":"2026-12-07T15:55:26Z","session_id":"s1","login":"claude-cc","pane":"w7:p19","waiting":true,"excerpt":"Что нужно от тебя: …"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("s2.json"),
            r#"{"ts":"2026-12-07T15:55:26Z"}"#,
        )
        .unwrap();
        assert_eq!(
            read_waiting(dir.path(), "s1"),
            Some(WaitingRecord {
                at: parse_iso_timestamp("2026-12-07T15:55:26Z").unwrap(),
                waiting: true,
            })
        );
        assert_eq!(read_waiting(dir.path(), "s2"), None);
        assert_eq!(read_waiting(dir.path(), "missing"), None);
        assert_eq!(read_waiting(dir.path(), "../waiting/s1"), None);
    }

    #[test]
    fn a_long_last_paragraph_keeps_its_end() {
        let text = format!("start {}", "слово ".repeat(300));
        let excerpt = excerpt(&text);
        assert!(excerpt.starts_with('…'));
        assert!(excerpt.chars().count() <= EXCERPT_CHARS + 1);
        assert!(excerpt.ends_with("слово"));
    }

    #[test]
    fn finds_a_cleanly_exited_session() {
        let text = "arthur@host:/srv$ claude-cc --dangerously-skip-permissions --resume 708adf44-b806-4086-be41-b3de3eca78fb\n\
            ╭ some tui output\n\
            \n\
            Resume this session with:\n\
            claude --effort high --dangerously-skip-permissions --resume 708adf44-b806-4086-be41-b3de3eca78fb\n\
            arthur@host:/srv$ \n\n";
        assert_eq!(
            exited_session(text),
            Some(ExitedSession {
                session_id: "708adf44-b806-4086-be41-b3de3eca78fb".into(),
                argv: vec![
                    "claude-cc".into(),
                    "--dangerously-skip-permissions".into(),
                    "--resume".into(),
                    "708adf44-b806-4086-be41-b3de3eca78fb".into(),
                ],
            })
        );
        // Typing after the prompt, or no resume note: not an exited session.
        assert_eq!(
            exited_session(&text.replace("/srv$ \n\n", "/srv$ ls")),
            None
        );
        assert_eq!(
            exited_session("arthur@host:/srv$ claude --resume 708adf44-b806-4086-be41-b3de3eca78fb\nError: EACCES\narthur@host:/srv$"),
            None
        );
        // Only the printed command: it is used as is.
        let printed = "Resume this session with:\nclaude --resume 708adf44-b806-4086-be41-b3de3eca78fb\nuser@h:~$";
        assert_eq!(
            exited_session(printed).map(|session| session.argv),
            Some(vec![
                "claude".into(),
                "--resume".into(),
                "708adf44-b806-4086-be41-b3de3eca78fb".into()
            ])
        );
    }

    #[test]
    fn limit_tokens_round_trip() {
        for hit in [
            LimitHit::Login,
            LimitHit::Usage { resets_at: None },
            LimitHit::Usage {
                resets_at: Some(42),
            },
        ] {
            assert_eq!(LimitHit::from_token(&hit.token_value()), Some(hit));
        }
        assert!(LimitHit::Usage {
            resets_at: Some(42)
        }
        .holds_at(41));
        assert!(!LimitHit::Usage {
            resets_at: Some(42)
        }
        .holds_at(42));
    }

    struct TempHome(PathBuf);

    impl TempHome {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "herdr-insight-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_logins_and_usage() {
        let home = TempHome::new("logins");
        for dir in [".claude", ".claude-cc", ".claude-aija-w4", ".claude-old"] {
            std::fs::create_dir_all(home.path().join(dir)).unwrap();
        }
        for dir in [".claude", ".claude-cc", ".claude-aija-w4"] {
            std::fs::write(home.path().join(dir).join(".credentials.json"), "{}").unwrap();
        }
        assert_eq!(
            discover_logins(home.path()),
            ["claude", "claude-aija-w4", "claude-cc"]
        );
        let usage = home.path().join(".claude-cc/usage");
        std::fs::create_dir_all(&usage).unwrap();
        std::fs::write(
            usage.join("s1.json"),
            r#"{"recorded_at":100,"five_hour":{"used_percentage":91.6,"resets_at":2000},"seven_day":{"used_percentage":42,"resets_at":9000}}"#,
        )
        .unwrap();
        assert_eq!(
            read_usage(home.path(), "s1"),
            Some(UsageRecord {
                recorded_at: 100,
                five_hour_percent: Some(91),
                five_hour_resets_at: Some(2000),
                week_percent: Some(42),
                week_resets_at: Some(9000),
            })
        );
        let projects = home.path().join(".claude/projects/-var-www");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join("s1.jsonl"), "").unwrap();
        assert_eq!(
            find_transcript(home.path(), "s1"),
            Some(projects.join("s1.jsonl"))
        );
        assert_eq!(
            login_of_argv(&["claude-cc".into(), "--resume".into()]),
            Some("claude-cc")
        );
        assert_eq!(login_of_argv(&["codex".into()]), None);
    }

    fn write_record(
        dir: &Path,
        session: &str,
        login: Option<&str>,
        five_hour: (u8, u64),
        week: (u8, u64),
    ) {
        let mut record = serde_json::json!({
            "recorded_at": 100,
            "session_id": session,
            "five_hour": {"used_percentage": five_hour.0, "resets_at": five_hour.1},
            "seven_day": {"used_percentage": week.0, "resets_at": week.1},
        });
        if let Some(login) = login {
            record["login"] = login.into();
        }
        std::fs::write(dir.join(format!("{session}.json")), record.to_string()).unwrap();
    }

    fn window(percent: u8, resets_at: u64) -> Option<UsageWindow> {
        Some(UsageWindow { percent, resets_at })
    }

    #[test]
    fn login_usage_is_the_highest_record_of_each_latest_window() {
        let home = TempHome::new("login-usage");
        let usage = home.path().join(".claude-per/usage");
        std::fs::create_dir_all(&usage).unwrap();
        write_record(&usage, "idle", Some("claude"), (10, 5000), (88, 9000));
        write_record(&usage, "other", Some("claude"), (0, 5000), (100, 9000));
        write_record(
            &usage,
            "last-window",
            Some("claude"),
            (97, 3000),
            (99, 8000),
        );
        write_record(&usage, "cc", Some("claude-cc"), (50, 6000), (3, 9500));
        write_record(&usage, "no-login", None, (90, 7000), (100, 9900));
        std::fs::write(usage.join("cc.json.tmp"), "{\"login\":\"claude-cc\"}").unwrap();

        let mut records = UsageRecords::default();
        assert!(records.refresh(home.path()));
        assert_eq!(
            records.of_login("claude"),
            LoginUsage {
                five_hour: window(10, 5000),
                week: window(100, 9000),
            }
        );
        assert_eq!(
            records.of_login("claude-cc"),
            LoginUsage {
                five_hour: window(50, 6000),
                week: window(3, 9500),
            }
        );
        assert_eq!(records.of_login("claude-cc-2"), LoginUsage::default());
        assert!(!records.refresh(home.path()));

        write_record(&usage, "cc", Some("claude-cc"), (50, 6000), (45, 9500));
        std::fs::remove_file(usage.join("other.json")).unwrap();
        assert!(records.refresh(home.path()));
        assert_eq!(records.of_login("claude").week, window(88, 9000));
        assert_eq!(records.of_login("claude-cc").week, window(45, 9500));

        assert_eq!(
            UsageWindow::current(window(88, 9000), 8999),
            window(88, 9000)
        );
        assert_eq!(UsageWindow::current(window(88, 9000), 9000), None);
    }
}
