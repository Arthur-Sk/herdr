//! The pinned section at the bottom of the sidebar, below the spaces and the
//! agents list in every view: the logins' limits, the head, then the pinned
//! agents, each part under a rule and one line per agent. It never scrolls,
//! and the agents in it leave the list above (see `agent_pins`).

use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::agent_sidebar::AgentRow;
use super::login_limits::LoginTable;
use super::render::{display_width, put_text};
use super::{ClientShellConfig, ClientShellSnapshot, ShellHitMap};

/// Draws the pinned section flush with the bottom of `area` and returns the
/// lines it takes: none when it has nothing to show. It keeps to the lower
/// half of `area`; pinned agents past that are counted on a line.
pub(super) fn render_pinned_section(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> u16 {
    let section = PinnedSection::fit(snapshot, config, area.width, area.height / 2);
    let height = section.height();
    let mut y = area.bottom() - height;
    let rule = |buffer: &mut Buffer, y: &mut u16| {
        super::render::render_sidebar_rule(buffer, area.x, *y, area.width, &config.palette);
        *y += 1;
    };
    let mut agent_line = |buffer: &mut Buffer, y: &mut u16, row: &AgentRow| {
        let rect = Rect::new(area.x, *y, area.width, 1);
        super::agent_sidebar::render_agent_row(buffer, rect, row, config);
        hits.agents.push((rect, row.pane_id.clone()));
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
        agent_line(buffer, &mut y, row);
    }
    if let Some(shown) = section.shown_pins {
        rule(buffer, &mut y);
        for row in &section.pinned[..shown] {
            agent_line(buffer, &mut y, row);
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
    }
    height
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

        let pinned = super::agent_pins::pinned_agents(snapshot)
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
