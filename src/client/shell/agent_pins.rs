//! Agents pinned by the labels of their session (see `crate::agent_labels`)
//! stand above the agents list in the views that group by labels: one line
//! each, never scrolled away. Kept apart from the list so pinned agents can
//! move to another place in the sidebar without touching it.

use ratatui::{buffer::Buffer, layout::Rect};

use crate::agent_labels::AgentLabels;

use super::{ClientShellConfig, ClientShellSnapshot, ShellHitMap};

/// At most this many pinned agents show; the rest stay in their groups.
pub(super) const MAX_ROWS: usize = 3;

pub(super) fn is_pinned(labels: &AgentLabels) -> bool {
    labels.pinned
}

/// The pinned agents that show, in the server's agent order.
pub(super) fn pinned_agents(snapshot: &ClientShellSnapshot) -> Vec<String> {
    snapshot
        .agents
        .iter()
        .filter(|agent| is_pinned(&super::agent_directions::labels_of(agent)))
        .take(MAX_ROWS)
        .map(|agent| agent.pane_id.clone())
        .collect()
}

/// Draws the pinned agents from the top of `area`, one line each, and
/// returns how many lines they take.
pub(super) fn render_pinned(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> u16 {
    let mut lines = 0;
    for pane_id in pinned_agents(snapshot) {
        if lines >= area.height {
            break;
        }
        let Some(row) =
            super::agent_directions::labelled_agent_row(snapshot, &pane_id, config, true)
        else {
            continue;
        };
        let rect = Rect::new(area.x, area.y + lines, area.width, 1);
        super::agent_sidebar::render_agent_row(buffer, rect, &row, config);
        hits.agents.push((rect, pane_id));
        lines += 1;
    }
    lines
}
