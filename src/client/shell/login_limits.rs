//! The logins in the pinned section of the sidebar: a table with a line per
//! Claude login that has a live agent, its five-hour and weekly usage and
//! when each resets, under a dim header naming the columns, and a last line
//! for the Codex CLI. The server reports the logins with every Claude agent
//! (`crate::agent_insight::LOGINS_TOKEN`), and Codex's limits beside them
//! (`crate::agent_insight::CODEX_LIMITS_TOKEN`).
//!
//! ```text
//!              5ч  сброс   нед  сброс
//! claude       9%  23:40   65%  11.12
//! claude-cc     –          99%  10.12
//! claude-cc-2   ⏸  19:30   80%  17:00
//! codex                    19%  21.12
//! ```

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use crate::agent_insight::LoginStatus;
use crate::codex_limits::{CodexLimits, CodexWindow};

use super::render::{display_width, put_text};
use super::{ClientShellConfig, ClientShellSnapshot};

/// These logins come first, in this order; the others follow by name.
const LEADING_LOGINS: [&str; 3] = ["claude", "claude-cc", "claude-cc-2"];
const WARNING_FROM_PERCENT: u8 = 80;
const DANGER_FROM_PERCENT: u8 = 95;
const DAY_SECS: u64 = 86_400;
const UNKNOWN: &str = "–";
const PERCENT_WIDTH: usize = 4;
/// "23:40", "14.12", "login".
const TIME_WIDTH: usize = 5;
const COLUMN_GAP: usize = 2;
const CODEX_LINE: &str = "codex";
const FIVE_HOUR_MINUTES: u64 = 300;
const WEEK_MINUTES: u64 = 10_080;
const DAY_MINUTES: u64 = 1_440;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UsageLevel {
    Normal,
    Warning,
    Danger,
}

impl UsageLevel {
    pub(super) fn of(percent: u8) -> Self {
        if percent >= DANGER_FROM_PERCENT {
            Self::Danger
        } else if percent >= WARNING_FROM_PERCENT {
            Self::Warning
        } else {
            Self::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Login,
    /// The header, reset times, unknown values and the space between columns.
    Muted,
    Usage(UsageLevel),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    pub(super) text: String,
    pub(super) tone: Tone,
}

impl Piece {
    fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }

    fn blank() -> Self {
        Self::new("", Tone::Muted)
    }

    fn width(&self) -> usize {
        display_width(&self.text) as usize
    }
}

/// A login's cells, or the header's, before the columns are sized.
struct Row {
    login: String,
    five_hour: Piece,
    five_hour_reset: Piece,
    week: Piece,
    week_reset: Piece,
}

impl Row {
    fn header() -> Self {
        let name = |text: &str| Piece::new(text, Tone::Muted);
        Self {
            login: String::new(),
            five_hour: name("5ч"),
            five_hour_reset: name("сброс"),
            week: name("нед"),
            week_reset: name("сброс"),
        }
    }
}

/// Which columns a table keeps and how it spends the width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Detail {
    /// A blank column before the logins, in line with the agents' icons.
    margin: bool,
    /// "claude-cc" rather than "cc".
    full_login: bool,
    five_hour_reset: bool,
    week_reset: bool,
}

/// The richest first: shorter logins before fewer columns.
fn details() -> impl Iterator<Item = Detail> {
    [(true, true), (true, false), (false, false)]
        .into_iter()
        .flat_map(|(five_hour_reset, week_reset)| {
            [true, false].into_iter().flat_map(move |full_login| {
                [true, false].into_iter().map(move |margin| Detail {
                    margin,
                    full_login,
                    five_hour_reset,
                    week_reset,
                })
            })
        })
}

/// The logins with a live agent, in the header's order.
pub(super) fn shown_logins(mut statuses: Vec<LoginStatus>) -> Vec<LoginStatus> {
    statuses.retain(|status| status.agents > 0);
    statuses.sort_by(|left, right| {
        login_rank(&left.login)
            .cmp(&login_rank(&right.login))
            .then_with(|| left.login.cmp(&right.login))
    });
    statuses
}

fn login_rank(login: &str) -> usize {
    LEADING_LOGINS
        .iter()
        .position(|leading| *leading == login)
        .unwrap_or(LEADING_LOGINS.len())
}

/// The header, a line per login and Codex's line, at the richest detail that
/// fits `width` columns; the poorest when nothing fits, to be clipped. None
/// for no lines.
pub(super) fn fitting_lines(
    logins: &[LoginStatus],
    codex: Option<&CodexLimits>,
    width: usize,
    now: u64,
    utc_offset_secs: i64,
) -> Vec<Vec<Piece>> {
    let rows = logins
        .iter()
        .map(|status| login_row(status, now, utc_offset_secs))
        .chain(codex.map(|limits| codex_row(limits, now, utc_offset_secs)))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Vec::new();
    }
    let detail = details()
        .find(|detail| table_width(&rows, *detail) <= width)
        .or_else(|| details().last())
        .expect("a detail");
    let login_width = login_column_width(&rows, detail);
    std::iter::once(&Row::header())
        .chain(&rows)
        .map(|row| table_line(row, login_width, detail))
        .collect()
}

fn login_name(login: &str, detail: Detail) -> &str {
    if detail.full_login {
        login
    } else {
        super::agent_insight_view::short_login(login)
    }
}

/// The longest login, and a space after it when a five-hour cell fills its
/// column.
fn login_column_width(rows: &[Row], detail: Detail) -> usize {
    let longest = rows
        .iter()
        .map(|row| display_width(login_name(&row.login, detail)) as usize)
        .max()
        .unwrap_or(0);
    let full = rows
        .iter()
        .any(|row| row.five_hour.width() >= PERCENT_WIDTH);
    longest + usize::from(full)
}

fn table_width(rows: &[Row], detail: Detail) -> usize {
    let time_column = COLUMN_GAP + TIME_WIDTH;
    usize::from(detail.margin)
        + login_column_width(rows, detail)
        + PERCENT_WIDTH
        + usize::from(detail.five_hour_reset) * time_column
        + COLUMN_GAP
        + PERCENT_WIDTH
        + usize::from(detail.week_reset) * time_column
}

fn table_line(row: &Row, login_width: usize, detail: Detail) -> Vec<Piece> {
    let mut line = Vec::new();
    let pad = |line: &mut Vec<Piece>, cells: usize| {
        if cells > 0 {
            line.push(Piece::new(" ".repeat(cells), Tone::Muted));
        }
    };
    pad(&mut line, usize::from(detail.margin));
    let login = login_name(&row.login, detail);
    if !login.is_empty() {
        line.push(Piece::new(login, Tone::Login));
    }
    pad(
        &mut line,
        login_width.saturating_sub(display_width(login) as usize),
    );
    let percent = |line: &mut Vec<Piece>, piece: &Piece| {
        pad(line, PERCENT_WIDTH.saturating_sub(piece.width()));
        line.push(piece.clone());
    };
    let time = |line: &mut Vec<Piece>, piece: &Piece| {
        pad(line, COLUMN_GAP);
        line.push(piece.clone());
        pad(line, TIME_WIDTH.saturating_sub(piece.width()));
    };
    percent(&mut line, &row.five_hour);
    if detail.five_hour_reset {
        time(&mut line, &row.five_hour_reset);
    }
    pad(&mut line, COLUMN_GAP);
    percent(&mut line, &row.week);
    if detail.week_reset {
        time(&mut line, &row.week_reset);
    }
    while line
        .last()
        .is_some_and(|piece| piece.text.trim().is_empty())
    {
        line.pop();
    }
    line
}

fn login_row(status: &LoginStatus, now: u64, utc_offset_secs: i64) -> Row {
    let current = |resets_at: Option<u64>| resets_at.is_none_or(|at| at > now);
    let held = || {
        Piece::new(
            super::agent_sidebar::LIMIT_ICON,
            Tone::Usage(UsageLevel::Danger),
        )
    };
    let five_hour_percent = status
        .five_hour_percent
        .filter(|_| current(status.five_hour_resets_at));
    let limited_until = status
        .limited_until
        .filter(|until| *until == 0 || *until > now);
    let (five_hour, five_hour_reset) = match (status.login_expired, limited_until) {
        (true, _) => (held(), Piece::new("login", Tone::Usage(UsageLevel::Danger))),
        (false, Some(0)) => match five_hour_percent {
            Some(percent) => (percent_piece(percent), held()),
            None => (held(), Piece::blank()),
        },
        (false, Some(until)) => (
            held(),
            Piece::new(limit_lifts(until, now, utc_offset_secs), Tone::Muted),
        ),
        (false, None) => match five_hour_percent {
            Some(percent) => (
                percent_piece(percent),
                status.five_hour_resets_at.map_or_else(Piece::blank, |at| {
                    Piece::new(clock(at, utc_offset_secs), Tone::Muted)
                }),
            ),
            None => (Piece::new(UNKNOWN, Tone::Muted), Piece::blank()),
        },
    };
    let (week, week_reset) = match status
        .week_percent
        .filter(|_| current(status.week_resets_at))
    {
        Some(percent) => (
            percent_piece(percent),
            status.week_resets_at.map_or_else(Piece::blank, |at| {
                Piece::new(week_resets(at, now, utc_offset_secs), Tone::Muted)
            }),
        ),
        None => (Piece::new(UNKNOWN, Tone::Muted), Piece::blank()),
    };
    Row {
        login: status.login.clone(),
        five_hour,
        five_hour_reset,
        week,
        week_reset,
    }
}

/// Codex's shorter window under "5ч" and its longer under "нед"; a single
/// window stands by its length. A missing window leaves its cells blank, a
/// passed one shows "–", and a length the column does not name follows the
/// line's name.
fn codex_row(limits: &CodexLimits, now: u64, utc_offset_secs: i64) -> Row {
    let mut windows = limits.windows.clone();
    windows.sort_by_key(|window| window.minutes);
    let (five_hour, week) = match windows.as_slice() {
        [] => (None, None),
        [only] if only.minutes < DAY_MINUTES => (Some(*only), None),
        [only] => (None, Some(*only)),
        [shorter, .., longer] => (Some(*shorter), Some(*longer)),
    };
    let cells = |window: Option<CodexWindow>| match window {
        None => (Piece::blank(), Piece::blank()),
        Some(window) if window.resets_at <= now => {
            (Piece::new(UNKNOWN, Tone::Muted), Piece::blank())
        }
        Some(window) => {
            let resets = if window.minutes < DAY_MINUTES {
                clock(window.resets_at, utc_offset_secs)
            } else {
                week_resets(window.resets_at, now, utc_offset_secs)
            };
            (
                percent_piece(window.percent),
                Piece::new(resets, Tone::Muted),
            )
        }
    };
    let lengths = [(five_hour, FIVE_HOUR_MINUTES), (week, WEEK_MINUTES)]
        .into_iter()
        .filter_map(|(window, named)| {
            window
                .filter(|window| window.minutes != named)
                .map(|window| window_length(window.minutes))
        })
        .collect::<Vec<_>>();
    let login = if lengths.is_empty() {
        CODEX_LINE.to_owned()
    } else {
        format!("{CODEX_LINE} {}", lengths.join("/"))
    };
    let (five_hour, five_hour_reset) = cells(five_hour);
    let (week, week_reset) = cells(week);
    Row {
        login,
        five_hour,
        five_hour_reset,
        week,
        week_reset,
    }
}

/// "2ч", "3д", "90м".
fn window_length(minutes: u64) -> String {
    if minutes.is_multiple_of(DAY_MINUTES) {
        format!("{}д", minutes / DAY_MINUTES)
    } else if minutes.is_multiple_of(60) {
        format!("{}ч", minutes / 60)
    } else {
        format!("{minutes}м")
    }
}

fn percent_piece(percent: u8) -> Piece {
    Piece::new(format!("{percent}%"), Tone::Usage(UsageLevel::of(percent)))
}

fn clock(at: u64, utc_offset_secs: i64) -> String {
    let seconds = (at as i64 + utc_offset_secs).rem_euclid(DAY_SECS as i64);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn local_day(at: u64, utc_offset_secs: i64) -> i64 {
    (at as i64 + utc_offset_secs).div_euclid(DAY_SECS as i64)
}

/// "14.12". A weekday with an hour ("ср 03") reads as a date.
fn date(at: u64, utc_offset_secs: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(at as i64 + utc_offset_secs).map_or_else(
        |_| clock(at, utc_offset_secs),
        |date| format!("{:02}.{:02}", date.day(), u8::from(date.month())),
    )
}

/// "19:30" within a day, like a five-hour reset, else "14.12".
fn limit_lifts(at: u64, now: u64, utc_offset_secs: i64) -> String {
    if at <= now + DAY_SECS {
        clock(at, utc_offset_secs)
    } else {
        date(at, utc_offset_secs)
    }
}

/// "17:00" later today, else "14.12": a time past today's clock would read
/// as gone.
fn week_resets(at: u64, now: u64, utc_offset_secs: i64) -> String {
    if local_day(at, utc_offset_secs) == local_day(now, utc_offset_secs) {
        clock(at, utc_offset_secs)
    } else {
        date(at, utc_offset_secs)
    }
}

fn style(tone: Tone, config: &ClientShellConfig) -> Style {
    let palette = &config.palette;
    match tone {
        Tone::Login => Style::default().fg(palette.subtext0),
        Tone::Muted => Style::default().fg(palette.overlay0),
        Tone::Usage(UsageLevel::Normal) => Style::default().fg(palette.text),
        Tone::Usage(UsageLevel::Warning) => Style::default().fg(palette.peach),
        Tone::Usage(UsageLevel::Danger) => Style::default()
            .fg(palette.red)
            .add_modifier(Modifier::BOLD),
    }
}

/// The logins' table fitted to a sidebar's width, measured before it is
/// drawn.
pub(super) struct LoginTable {
    lines: Vec<Vec<Piece>>,
}

impl LoginTable {
    pub(super) fn of(snapshot: &ClientShellSnapshot, width: u16) -> Self {
        let logins = shown_logins(super::agent_insight_view::login_statuses(&snapshot.agents));
        let codex = super::agent_insight_view::codex_limits(&snapshot.agents);
        Self {
            lines: fitting_lines(
                &logins,
                codex.as_ref(),
                width as usize,
                crate::pane_todo::unix_now(),
                crate::pane_todo::cached_local_utc_offset_secs(),
            ),
        }
    }

    /// The lines it shows in at most `max`: short of lines, the header goes
    /// first.
    fn shown(&self, max: u16) -> &[Vec<Piece>] {
        let header = usize::from(self.lines.len() > max as usize);
        let shown = self.lines.len().saturating_sub(header).min(max as usize);
        &self.lines[header..header + shown]
    }

    pub(super) fn height(&self, max: u16) -> u16 {
        self.shown(max).len() as u16
    }

    /// Draws the table from the top of `area`.
    pub(super) fn render(&self, buffer: &mut Buffer, area: Rect, config: &ClientShellConfig) {
        for (index, line) in self.shown(area.height).iter().enumerate() {
            let y = area.y + index as u16;
            let mut x = area.x;
            for piece in line {
                if x >= area.right() {
                    break;
                }
                put_text(
                    buffer,
                    x,
                    y,
                    area.right() - x,
                    &piece.text,
                    style(piece.tone, config),
                );
                x = x.saturating_add(display_width(&piece.text));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-07 10:00:00 UTC, a Monday: 12:00 in Riga.
    const NOW: u64 = 1_796_637_600;
    const RIGA: i64 = 2 * 3600;
    const HOUR: u64 = 3600;

    fn login(name: &str, agents: usize) -> LoginStatus {
        LoginStatus {
            login: name.to_owned(),
            agents,
            ..LoginStatus::default()
        }
    }

    fn line_text(line: &[Piece]) -> String {
        line.iter().map(|piece| piece.text.as_str()).collect()
    }

    fn texts(logins: &[LoginStatus], width: usize) -> Vec<String> {
        fitting_lines(logins, None, width, NOW, RIGA)
            .iter()
            .map(|line| line_text(line))
            .collect()
    }

    /// The table Arthur drew for the sidebar 36 wide.
    fn three_logins() -> Vec<LoginStatus> {
        vec![
            LoginStatus {
                five_hour_percent: Some(9),
                five_hour_resets_at: Some(NOW + 11 * HOUR + 40 * 60),
                week_percent: Some(65),
                week_resets_at: Some(NOW + 3 * DAY_SECS + 21 * HOUR),
                ..login("claude", 1)
            },
            LoginStatus {
                week_percent: Some(99),
                week_resets_at: Some(NOW + 3 * DAY_SECS + 9 * HOUR),
                ..login("claude-cc", 1)
            },
            LoginStatus {
                five_hour_percent: Some(100),
                limited_until: Some(NOW + 7 * HOUR + 30 * 60),
                week_percent: Some(80),
                week_resets_at: Some(NOW + 5 * HOUR),
                ..login("claude-cc-2", 1)
            },
        ]
    }

    #[test]
    fn usage_warns_from_80_and_is_danger_from_95() {
        assert_eq!(UsageLevel::of(0), UsageLevel::Normal);
        assert_eq!(UsageLevel::of(79), UsageLevel::Normal);
        assert_eq!(UsageLevel::of(80), UsageLevel::Warning);
        assert_eq!(UsageLevel::of(94), UsageLevel::Warning);
        assert_eq!(UsageLevel::of(95), UsageLevel::Danger);
        assert_eq!(UsageLevel::of(100), UsageLevel::Danger);
    }

    #[test]
    fn the_logins_stand_in_columns_under_a_header() {
        // The sidebar 36 wide leaves 35 cells; 42 wide, 41 and a margin.
        assert_eq!(
            texts(&three_logins(), 35),
            [
                "             5ч  сброс   нед  сброс",
                "claude       9%  23:40   65%  11.12",
                "claude-cc     –          99%  10.12",
                "claude-cc-2   ⏸  19:30   80%  17:00",
            ]
        );
        assert_eq!(
            texts(&three_logins(), 41),
            [
                "              5ч  сброс   нед  сброс",
                " claude       9%  23:40   65%  11.12",
                " claude-cc     –          99%  10.12",
                " claude-cc-2   ⏸  19:30   80%  17:00",
            ]
        );
        let lines = fitting_lines(&three_logins(), None, 35, NOW, RIGA);
        let tone = |row: usize, text: &str| {
            lines[row]
                .iter()
                .find(|piece| piece.text == text)
                .unwrap_or_else(|| panic!("{text:?} in {:?}", line_text(&lines[row])))
                .tone
        };
        assert!(lines[0].iter().all(|piece| piece.tone == Tone::Muted));
        assert_eq!(tone(1, "9%"), Tone::Usage(UsageLevel::Normal));
        assert_eq!(tone(1, "23:40"), Tone::Muted);
        assert_eq!(tone(2, "99%"), Tone::Usage(UsageLevel::Danger));
        assert_eq!(tone(3, "⏸"), Tone::Usage(UsageLevel::Danger));
        assert_eq!(tone(3, "80%"), Tone::Usage(UsageLevel::Warning));
    }

    #[test]
    fn narrow_tables_shorten_logins_then_drop_the_week_reset_then_the_five_hour_one() {
        assert_eq!(
            texts(&three_logins(), 30),
            [
                "        5ч  сброс   нед  сброс",
                "claude  9%  23:40   65%  11.12",
                "cc       –          99%  10.12",
                "cc-2     ⏸  19:30   80%  17:00",
            ]
        );
        assert_eq!(
            texts(&three_logins(), 25),
            [
                "         5ч  сброс   нед",
                " claude  9%  23:40   65%",
                " cc       –          99%",
                " cc-2     ⏸  19:30   80%",
            ]
        );
        assert_eq!(
            texts(&three_logins(), 16),
            [
                "        5ч   нед",
                "claude  9%   65%",
                "cc       –   99%",
                "cc-2     ⏸   80%",
            ]
        );
    }

    #[test]
    fn a_limit_without_a_time_keeps_the_five_hour_usage() {
        let held = LoginStatus {
            five_hour_percent: Some(35),
            five_hour_resets_at: Some(NOW + HOUR),
            limited_until: Some(0),
            ..login("claude-cc-2", 1)
        };
        let lines = fitting_lines(&[held], None, 35, NOW, RIGA);
        assert_eq!(line_text(&lines[1]), "claude-cc-2 35%  ⏸         –");
        let tones = lines[1]
            .iter()
            .filter(|piece| !piece.text.trim().is_empty())
            .map(|piece| (piece.text.as_str(), piece.tone))
            .collect::<Vec<_>>();
        assert_eq!(
            tones[1..3],
            [
                ("35%", Tone::Usage(UsageLevel::Normal)),
                ("⏸", Tone::Usage(UsageLevel::Danger))
            ]
        );
        let held = LoginStatus {
            limited_until: Some(0),
            ..login("claude-cc-2", 1)
        };
        assert_eq!(texts(&[held], 35)[1], "claude-cc-2   ⏸            –");
    }

    #[test]
    fn an_expired_login_a_far_limit_and_unknown_or_passed_windows() {
        let expired = LoginStatus {
            login_expired: true,
            ..login("claude-cc", 1)
        };
        assert_eq!(texts(&[expired], 35)[1], " claude-cc   ⏸  login     –");
        let weekly = LoginStatus {
            limited_until: Some(NOW + 2 * DAY_SECS),
            ..login("claude-cc", 1)
        };
        assert_eq!(texts(&[weekly], 35)[1], " claude-cc   ⏸  09.12     –");
        let passed = LoginStatus {
            five_hour_percent: Some(97),
            five_hour_resets_at: Some(NOW - 60),
            week_percent: Some(40),
            week_resets_at: Some(NOW + 6 * DAY_SECS + HOUR),
            ..login("claude", 1)
        };
        assert_eq!(texts(&[passed], 35)[1], " claude   –          40%  13.12");
    }

    #[test]
    fn a_week_reset_shows_a_clock_only_later_today() {
        let late = NOW + 11 * HOUR + 23 * 60;
        let resets = |at: u64| week_resets(at, late, RIGA);
        assert_eq!(resets(late + 30 * 60), "23:53");
        assert_eq!(resets(late + 3 * HOUR + 37 * 60), "08.12");
        assert_eq!(resets(late + DAY_SECS + 3 * HOUR + 37 * 60), "09.12");
    }

    #[test]
    fn a_full_five_hour_window_keeps_a_space_after_the_login() {
        let full = LoginStatus {
            five_hour_percent: Some(100),
            ..login("claude-cc-2", 1)
        };
        assert_eq!(texts(&[full], 36)[1], "claude-cc-2 100%            –");
    }

    fn codex(windows: &[(u8, u64, u64)]) -> CodexLimits {
        CodexLimits {
            windows: windows
                .iter()
                .map(|&(percent, minutes, resets_at)| CodexWindow {
                    percent,
                    minutes,
                    resets_at,
                })
                .collect(),
        }
    }

    fn with_codex(logins: &[LoginStatus], limits: &CodexLimits, width: usize) -> Vec<String> {
        fitting_lines(logins, Some(limits), width, NOW, RIGA)
            .iter()
            .map(|line| line_text(line))
            .collect()
    }

    #[test]
    fn codex_closes_the_table_in_the_logins_columns() {
        let weekly = codex(&[(19, WEEK_MINUTES, NOW + 4 * DAY_SECS)]);
        assert_eq!(
            with_codex(&three_logins(), &weekly, 35),
            [
                "             5ч  сброс   нед  сброс",
                "claude       9%  23:40   65%  11.12",
                "claude-cc     –          99%  10.12",
                "claude-cc-2   ⏸  19:30   80%  17:00",
                "codex                    19%  11.12",
            ]
        );
        let both = codex(&[
            (82, WEEK_MINUTES, NOW + 4 * DAY_SECS),
            (7, FIVE_HOUR_MINUTES, NOW + 2 * HOUR + 5 * 60),
        ]);
        assert_eq!(
            with_codex(&three_logins(), &both, 35)[4],
            "codex        7%  14:05   82%  11.12"
        );
        let lines = fitting_lines(&three_logins(), Some(&both), 35, NOW, RIGA);
        let tone = |text: &str| {
            lines[4]
                .iter()
                .find(|piece| piece.text == text)
                .map(|piece| piece.tone)
        };
        assert_eq!(tone("codex"), Some(Tone::Login));
        assert_eq!(tone("7%"), Some(Tone::Usage(UsageLevel::Normal)));
        assert_eq!(tone("82%"), Some(Tone::Usage(UsageLevel::Warning)));
        assert_eq!(tone("14:05"), Some(Tone::Muted));
    }

    #[test]
    fn codex_alone_still_has_the_header() {
        let weekly = codex(&[(19, WEEK_MINUTES, NOW + 4 * DAY_SECS)]);
        assert_eq!(
            with_codex(&[], &weekly, 35),
            [
                "        5ч  сброс   нед  сброс",
                " codex              19%  11.12"
            ]
        );
        assert!(fitting_lines(&[], None, 35, NOW, RIGA).is_empty());
    }

    #[test]
    fn a_passed_codex_window_shows_a_dash_and_a_missing_one_stays_blank() {
        let passed = codex(&[
            (97, FIVE_HOUR_MINUTES, NOW - 60),
            (42, WEEK_MINUTES, NOW + 4 * DAY_SECS),
        ]);
        assert_eq!(
            with_codex(&three_logins(), &passed, 35)[4],
            "codex         –          42%  11.12"
        );
        let weekly_passed = codex(&[(19, WEEK_MINUTES, NOW)]);
        assert_eq!(
            with_codex(&[], &weekly_passed, 35)[1],
            " codex                –"
        );
    }

    #[test]
    fn a_codex_window_of_another_length_is_named_after_codex() {
        let hourly = codex(&[(30, 60, NOW + HOUR)]);
        assert_eq!(with_codex(&[], &hourly, 35)[1], " codex 1ч 30%  13:00");
        let odd = codex(&[
            (30, 120, NOW + HOUR),
            (50, 3 * DAY_MINUTES, NOW + 2 * DAY_SECS),
        ]);
        assert_eq!(
            with_codex(&[], &odd, 35)[1],
            "codex 2ч/3д 30%  13:00   50%  09.12"
        );
        assert_eq!(window_length(90), "90м");
    }

    #[test]
    fn only_logins_with_live_agents_show_in_a_fixed_order() {
        let shown = shown_logins(vec![
            login("claude-per", 1),
            login("claude-cc-2", 2),
            login("claude-abc", 1),
            login("claude-cc", 0),
            login("claude", 1),
        ]);
        assert_eq!(
            shown
                .iter()
                .map(|status| status.login.as_str())
                .collect::<Vec<_>>(),
            ["claude", "claude-cc-2", "claude-abc", "claude-per"]
        );
    }
}
