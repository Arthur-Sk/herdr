//! The top of the sidebar, above the spaces and the agents list in every view:
//! the logins' limits, the head, then the pinned agents, each part under a rule
//! and one line per agent. It never scrolls, and the agents in it leave the
//! list below (see `agent_pins`).

use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::render::{display_width, put_text};
use super::{ClientShellConfig, ClientShellSnapshot, ShellHitMap};

/// Draws the top of the sidebar from the top of `area`, closed by a rule, and
/// returns the lines it takes: none when it has nothing to show. It keeps to
/// the upper half of `area`; pinned agents past that are counted on a line.
pub(super) fn render_sidebar_top(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> u16 {
    let bottom = area.y + area.height / 2;
    let rule = |buffer: &mut Buffer, y: u16| {
        put_text(
            buffer,
            area.x,
            y,
            area.width,
            &"─".repeat(area.width as usize),
            Style::default().fg(config.palette.surface_dim),
        );
    };
    let mut y = area.y;
    let mut parts = 0u16;

    // Each part keeps a line for the closing rule below it.
    y += super::login_limits::render_login_limits(
        buffer,
        Rect::new(area.x, y, area.width, bottom.saturating_sub(y + 1)),
        snapshot,
        config,
    );
    parts += u16::from(y > area.y);

    let head = super::agent_pins::head_agent(snapshot).and_then(|agent| {
        super::agent_directions::labelled_agent_row(snapshot, &agent.pane_id, config, true)
    });
    if let Some(mut row) = head.filter(|_| y + u16::from(parts > 0) + 2 <= bottom) {
        if parts > 0 {
            rule(buffer, y);
            y += 1;
        }
        row.head = true;
        let rect = Rect::new(area.x, y, area.width, 1);
        super::agent_sidebar::render_agent_row(buffer, rect, &row, config);
        hits.agents.push((rect, row.pane_id));
        y += 1;
        parts += 1;
    }

    let pinned = super::agent_pins::pinned_agents(snapshot)
        .into_iter()
        .filter_map(|pane_id| {
            super::agent_directions::labelled_agent_row(snapshot, &pane_id, config, true)
        })
        .collect::<Vec<_>>();
    let room = usize::from(bottom.saturating_sub(y + u16::from(parts > 0) + 1));
    if !pinned.is_empty() && room > 0 {
        if parts > 0 {
            rule(buffer, y);
            y += 1;
        }
        let shown = if pinned.len() > room {
            room - 1
        } else {
            pinned.len()
        };
        for row in pinned.iter().take(shown) {
            let rect = Rect::new(area.x, y, area.width, 1);
            super::agent_sidebar::render_agent_row(buffer, rect, row, config);
            hits.agents.push((rect, row.pane_id.clone()));
            y += 1;
        }
        if shown < pinned.len() {
            let more = format!(" +{} pinned", pinned.len() - shown);
            put_text(
                buffer,
                area.x,
                y,
                display_width(&more).min(area.width),
                &more,
                Style::default().fg(config.palette.overlay0),
            );
            y += 1;
        }
        parts += 1;
    }

    if parts == 0 {
        return 0;
    }
    rule(buffer, y);
    y + 1 - area.y
}
