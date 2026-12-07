//! The agents header in the views by labels: one line per Claude login that
//! has a live agent, with its five-hour and weekly usage
//! ("claude-cc-2  5h 35% ↻19:30 · нед 69% ↻пт"), read from the logins the
//! server reports with every Claude agent (`crate::agent_insight::LOGINS_TOKEN`).

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use crate::agent_insight::LoginStatus;

use super::render::{display_width, put_text};
use super::{ClientShellConfig, ClientShellSnapshot};

/// These logins come first, in this order; the others follow by name.
const LEADING_LOGINS: [&str; 3] = ["claude", "claude-cc", "claude-cc-2"];
const WARNING_FROM_PERCENT: u8 = 80;
const DANGER_FROM_PERCENT: u8 = 95;
const WEEKDAYS: [&str; 7] = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"];
/// 1970-01-01 was a Thursday.
const EPOCH_WEEKDAY: i64 = 3;
const DAY_SECS: u64 = 86_400;
const RESET_MARK: &str = "↻";
const UNKNOWN: &str = "–";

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
    /// Labels, separators, reset times and unknown values.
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
}

/// How much a line tells. The header takes the richest detail that fits
/// every line, so the login column stays aligned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Detail {
    /// "claude-cc" rather than "cc".
    full_login: bool,
    /// Spaces between the login column and the usage.
    gap: usize,
    five_hour_reset: bool,
    week_reset: bool,
}

fn details() -> impl Iterator<Item = Detail> {
    [true, false]
        .into_iter()
        .flat_map(|full_login| {
            [true, false].into_iter().flat_map(move |week_reset| {
                [2, 1].into_iter().map(move |gap| Detail {
                    full_login,
                    gap,
                    five_hour_reset: true,
                    week_reset,
                })
            })
        })
        .chain(std::iter::once(Detail {
            full_login: false,
            gap: 1,
            five_hour_reset: false,
            week_reset: false,
        }))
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

/// The lines for `logins` at the richest detail that fits `width` columns;
/// the poorest when nothing fits, to be clipped.
pub(super) fn fitting_lines(
    logins: &[LoginStatus],
    width: usize,
    now: u64,
    utc_offset_secs: i64,
) -> Vec<Vec<Piece>> {
    let mut lines = Vec::new();
    for detail in details() {
        let login_width = logins
            .iter()
            .map(|status| display_width(login_name(&status.login, detail)) as usize)
            .max()
            .unwrap_or(0);
        lines = logins
            .iter()
            .map(|status| login_line(status, login_width, detail, now, utc_offset_secs))
            .collect::<Vec<_>>();
        if lines.iter().all(|line| line_width(line) <= width) {
            break;
        }
    }
    lines
}

fn line_width(line: &[Piece]) -> usize {
    line.iter()
        .map(|piece| display_width(&piece.text) as usize)
        .sum()
}

fn login_name(login: &str, detail: Detail) -> &str {
    if detail.full_login {
        login
    } else {
        super::agent_insight_view::short_login(login)
    }
}

fn login_line(
    status: &LoginStatus,
    login_width: usize,
    detail: Detail,
    now: u64,
    utc_offset_secs: i64,
) -> Vec<Piece> {
    let login = login_name(&status.login, detail);
    let padding = login_width.saturating_sub(display_width(login) as usize) + detail.gap;
    let mut line = vec![
        Piece::new(format!("{login}{}", " ".repeat(padding)), Tone::Login),
        Piece::new("5h ", Tone::Muted),
    ];
    let limited_until = status
        .limited_until
        .filter(|until| *until == 0 || *until > now);
    let current = |resets_at: Option<u64>| resets_at.is_none_or(|at| at > now);
    if status.login_expired {
        line.push(Piece::new("login", Tone::Usage(UsageLevel::Danger)));
    } else if let Some(until) = limited_until {
        line.push(Piece::new(
            super::agent_sidebar::LIMIT_ICON,
            Tone::Usage(UsageLevel::Danger),
        ));
        if detail.five_hour_reset && until > 0 {
            line.push(Piece::new(
                format!(" {RESET_MARK}{}", limit_lifts(until, now, utc_offset_secs)),
                Tone::Muted,
            ));
        }
    } else if let Some(percent) = status
        .five_hour_percent
        .filter(|_| current(status.five_hour_resets_at))
    {
        line.push(percent_piece(percent));
        if let Some(at) = status
            .five_hour_resets_at
            .filter(|_| detail.five_hour_reset)
        {
            line.push(Piece::new(
                format!(" {RESET_MARK}{}", clock(at, utc_offset_secs)),
                Tone::Muted,
            ));
        }
    } else {
        line.push(Piece::new(UNKNOWN, Tone::Muted));
    }
    line.push(Piece::new(" · нед ", Tone::Muted));
    match status
        .week_percent
        .filter(|_| current(status.week_resets_at))
    {
        Some(percent) => {
            line.push(percent_piece(percent));
            if let Some(at) = status.week_resets_at.filter(|_| detail.week_reset) {
                line.push(Piece::new(
                    format!(" {RESET_MARK}{}", week_resets(at, now, utc_offset_secs)),
                    Tone::Muted,
                ));
            }
        }
        None => line.push(Piece::new(UNKNOWN, Tone::Muted)),
    }
    line
}

fn percent_piece(percent: u8) -> Piece {
    Piece::new(format!("{percent}%"), Tone::Usage(UsageLevel::of(percent)))
}

fn clock(at: u64, utc_offset_secs: i64) -> String {
    let seconds = (at as i64 + utc_offset_secs).rem_euclid(DAY_SECS as i64);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn weekday(at: u64, utc_offset_secs: i64) -> &'static str {
    let days = (at as i64 + utc_offset_secs).div_euclid(DAY_SECS as i64);
    WEEKDAYS[(days + EPOCH_WEEKDAY).rem_euclid(7) as usize]
}

/// "19:30" within a day, else "пт 15:00".
fn limit_lifts(at: u64, now: u64, utc_offset_secs: i64) -> String {
    if at <= now + DAY_SECS {
        clock(at, utc_offset_secs)
    } else {
        format!(
            "{} {}",
            weekday(at, utc_offset_secs),
            clock(at, utc_offset_secs)
        )
    }
}

/// "19:30" within a day, else the day: "пт".
fn week_resets(at: u64, now: u64, utc_offset_secs: i64) -> String {
    if at <= now + DAY_SECS {
        clock(at, utc_offset_secs)
    } else {
        weekday(at, utc_offset_secs).to_owned()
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

/// Draws a line per login with a live agent from the top of `area` and
/// returns how many lines they take.
pub(super) fn render_login_limits(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
) -> u16 {
    let logins = shown_logins(super::agent_insight_view::login_statuses(&snapshot.agents));
    let left = area.x.saturating_add(1);
    let lines = fitting_lines(
        &logins,
        area.right().saturating_sub(left) as usize,
        crate::pane_todo::unix_now(),
        crate::pane_todo::cached_local_utc_offset_secs(),
    );
    let shown = lines.len().min(area.height as usize);
    for (index, line) in lines.iter().take(shown).enumerate() {
        let y = area.y + index as u16;
        let mut x = left;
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
    shown as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-07 10:00:00 UTC, a Monday.
    const NOW: u64 = 1_796_637_600;
    const RIGA: i64 = 2 * 3600;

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

    fn widest(status: LoginStatus) -> String {
        line_text(&fitting_lines(&[status], usize::MAX, NOW, RIGA)[0])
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
    fn a_line_shows_both_windows_with_their_resets_and_levels() {
        let status = LoginStatus {
            five_hour_percent: Some(35),
            five_hour_resets_at: Some(NOW + 3 * 3600 + 30 * 60),
            week_percent: Some(81),
            week_resets_at: Some(NOW + 4 * DAY_SECS),
            ..login("claude-cc-2", 1)
        };
        let line = &fitting_lines(&[status], usize::MAX, NOW, RIGA)[0];
        assert_eq!(line_text(line), "claude-cc-2  5h 35% ↻15:30 · нед 81% ↻пт");
        let tones = line
            .iter()
            .filter(|piece| piece.text.ends_with('%'))
            .map(|piece| piece.tone)
            .collect::<Vec<_>>();
        assert_eq!(
            tones,
            [
                Tone::Usage(UsageLevel::Normal),
                Tone::Usage(UsageLevel::Warning)
            ]
        );
    }

    #[test]
    fn unknown_and_passed_windows_read_as_a_dash() {
        assert_eq!(widest(login("claude", 1)), "claude  5h – · нед –");
        let passed = LoginStatus {
            five_hour_percent: Some(97),
            five_hour_resets_at: Some(NOW - 60),
            week_percent: Some(40),
            ..login("claude", 1)
        };
        assert_eq!(widest(passed), "claude  5h – · нед 40%");
    }

    #[test]
    fn a_limit_or_an_expired_login_takes_the_five_hour_place() {
        let limited = LoginStatus {
            five_hour_percent: Some(100),
            limited_until: Some(NOW + 2 * DAY_SECS),
            ..login("claude-cc", 1)
        };
        let line = &fitting_lines(&[limited], usize::MAX, NOW, RIGA)[0];
        assert_eq!(line_text(line), "claude-cc  5h ⏸ ↻ср 12:00 · нед –");
        assert_eq!(line[2].tone, Tone::Usage(UsageLevel::Danger));
        let expired = LoginStatus {
            login_expired: true,
            ..login("claude-cc", 1)
        };
        assert_eq!(widest(expired), "claude-cc  5h login · нед –");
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

    #[test]
    fn narrow_headers_shorten_names_and_drop_resets_together() {
        let status = |name: &str| LoginStatus {
            five_hour_percent: Some(35),
            five_hour_resets_at: Some(NOW + 3600),
            week_percent: Some(69),
            week_resets_at: Some(NOW + 4 * DAY_SECS),
            ..login(name, 1)
        };
        let logins = [status("claude"), status("claude-cc-2")];
        let texts = |width: usize| {
            fitting_lines(&logins, width, NOW, RIGA)
                .iter()
                .map(|line| line_text(line))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(34),
            [
                "claude 5h 35% ↻13:00 · нед 69% ↻пт",
                "cc-2   5h 35% ↻13:00 · нед 69% ↻пт",
            ]
        );
        assert_eq!(
            texts(36),
            [
                "claude       5h 35% ↻13:00 · нед 69%",
                "claude-cc-2  5h 35% ↻13:00 · нед 69%",
            ]
        );
        assert_eq!(
            texts(10),
            ["claude 5h 35% · нед 69%", "cc-2   5h 35% · нед 69%"]
        );
    }
}
