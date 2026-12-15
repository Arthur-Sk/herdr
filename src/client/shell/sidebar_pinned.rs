//! The pinned section at the bottom of the sidebar, below the spaces and the
//! agents list in every view: the logins' limits, the head, then the pinned
//! agents, each part under a rule and one line per agent. The rule above the
//! pins names their order (see `pin_sort`), which a click on it switches. It
//! never scrolls, and the agents in it leave the list above (see `agent_pins`).

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use super::agent_sidebar::AgentRow;
use super::login_limits::LoginTable;
use super::render::{display_width, put_text};
use super::{ClientShellConfig, ClientShellSnapshot, ShellHitMap};

/// The fewest lines a dragged section keeps: its rule and one line.
const MIN_DRAGGED_LINES: u16 = 2;

/// The lines left above a dragged section: three each for the spaces and the agents.
const LINES_ABOVE: u16 = 6;

fn clamped_lines(height: u16, lines: u16) -> u16 {
    let most = height.saturating_sub(LINES_ABOVE).max(MIN_DRAGGED_LINES);
    lines.clamp(MIN_DRAGGED_LINES, most).min(height)
}

fn dragged_lines(height: u16, share: f32) -> u16 {
    clamped_lines(height, (f32::from(height) * share).round() as u16)
}

/// The share of `sidebar` the section takes with its rule dragged to `row`.
pub(super) fn share_at_row(sidebar: Rect, row: u16) -> Option<f32> {
    (sidebar.height > 0).then(|| {
        let lines = clamped_lines(sidebar.height, sidebar.bottom().saturating_sub(row));
        f32::from(lines) / f32::from(sidebar.height)
    })
}

/// Draws the pinned section flush with the bottom of `area` and returns the
/// lines it takes: none when it has nothing to show. It is as high as its content
/// within the lower half, or a dragged `share` of `area`; pins past its lines are counted.
/// A pin being dragged (`drag`) is shown at the place it would take.
pub(super) fn render_pinned_section(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    share: Option<f32>,
    drag: Option<(&str, usize)>,
    hits: &mut ShellHitMap,
) -> u16 {
    let dragged = share.map(|share| dragged_lines(area.height, share));
    let lines = dragged.unwrap_or(area.height / 2);
    let section = PinnedSection::fit(snapshot, config, area.width, lines, drag);
    let height = match dragged {
        Some(lines) if section.height() > 0 => lines,
        _ => section.height(),
    };
    let mut y = area.bottom() - height;
    hits.sidebar_pinned = area;
    hits.pinned_section = Rect::new(area.x, y, area.width, height);
    if height > 0 {
        hits.sidebar_pinned_divider = Rect::new(area.x, y, area.width, 1);
    }
    let rule = |buffer: &mut Buffer, y: &mut u16| {
        super::render::render_sidebar_rule(buffer, area.x, *y, area.width, &config.palette);
        *y += 1;
    };
    let dragged_pin = drag.map(|(pane_id, _)| pane_id);
    let mut agent_line = |buffer: &mut Buffer, y: &mut u16, row: &AgentRow, pin: bool| {
        let rect = Rect::new(area.x, *y, area.width, 1);
        let dragged = pin && dragged_pin == Some(row.pane_id.as_str());
        super::agent_sidebar::render_agent_row_at(buffer, rect, row, 0, dragged, config);
        hits.agents.push((rect, row.pane_id.clone()));
        if pin {
            hits.pins.push((rect, row.pane_id.clone()));
        }
        *y += 1;
    };

    if section.logins > 0 {
        rule(buffer, &mut y);
        section.table.render(
            buffer,
            Rect::new(area.x, y, area.width, section.logins),
            config,
        );
        y += section.logins;
    }
    if let Some(row) = &section.head {
        rule(buffer, &mut y);
        agent_line(buffer, &mut y, row, false);
    }
    if let Some(shown) = section.shown_pins {
        let rule_y = y;
        rule(buffer, &mut y);
        for row in &section.pinned[..shown] {
            agent_line(buffer, &mut y, row, true);
        }
        if shown < section.pinned.len() {
            let more = format!(" +{} pinned", section.pinned.len() - shown);
            put_text(
                buffer,
                area.x,
                y,
                display_width(&more).min(area.width),
                &more,
                Style::default().fg(config.palette.overlay0),
            );
        }
        if section.pinned.len() > 1 {
            render_sort_toggle(
                buffer,
                Rect::new(area.x, rule_y, area.width, 1),
                config,
                hits,
            );
        }
    }
    height
}

/// The pins' order at the right end of their rule, as the agents header names its view.
fn render_sort_toggle(
    buffer: &mut Buffer,
    rule: Rect,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let label = config.pinned_sort.label();
    let width = display_width(label);
    if width + 2 > rule.width {
        return;
    }
    let label_rect = Rect::new(rule.right() - width, rule.y, width, 1);
    put_text(buffer, label_rect.x - 1, rule.y, 1, " ", Style::default());
    put_text(
        buffer,
        label_rect.x,
        rule.y,
        width,
        label,
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    if config.mouse_capture {
        hits.pinned_sort_toggle = label_rect;
    }
}

/// The parts of the section that fit its lines, each under a rule of its own.
struct PinnedSection {
    table: LoginTable,
    logins: u16,
    head: Option<AgentRow>,
    pinned: Vec<AgentRow>,
    /// The pinned agents shown in full; None leaves their part out.
    shown_pins: Option<usize>,
}

impl PinnedSection {
    fn fit(
        snapshot: &ClientShellSnapshot,
        config: &ClientShellConfig,
        width: u16,
        lines: u16,
        drag: Option<(&str, usize)>,
    ) -> Self {
        let table = LoginTable::of(snapshot, width);
        let logins = table.height(lines.saturating_sub(1));
        let mut used = if logins > 0 { logins + 1 } else { 0 };

        let head = super::agent_pins::head_agent(snapshot)
            .and_then(|agent| {
                super::agent_directions::labelled_agent_row(snapshot, &agent.pane_id, config, true)
            })
            .filter(|_| used + 2 <= lines)
            .map(|row| AgentRow { head: true, ..row });
        if head.is_some() {
            used += 2;
        }

        let shown = super::agent_pins::shown_pins(snapshot, config.pinned_sort);
        let pinned = drag
            .and_then(|(pane_id, index)| super::pin_sort::dropped(&shown, pane_id, index))
            .unwrap_or(shown)
            .into_iter()
            .filter_map(|pane_id| {
                super::agent_directions::labelled_agent_row(snapshot, &pane_id, config, true)
            })
            .collect::<Vec<_>>();
        let room = usize::from(lines.saturating_sub(used + 1));
        let shown_pins = (!pinned.is_empty() && room > 0).then(|| {
            if pinned.len() > room {
                room - 1
            } else {
                pinned.len()
            }
        });
        Self {
            table,
            logins,
            head,
            pinned,
            shown_pins,
        }
    }

    fn height(&self) -> u16 {
        let logins = if self.logins > 0 { self.logins + 1 } else { 0 };
        let head = if self.head.is_some() { 2 } else { 0 };
        let pins = self.shown_pins.map_or(0, |shown| {
            let more = u16::from(shown < self.pinned.len());
            1 + shown as u16 + more
        });
        logins + head + pins
    }
}
