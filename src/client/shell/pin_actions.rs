//! What a person does to the pins' order from the sidebar: drags a pin's row
//! to another place, or picks "Move pin up/down" in its menu (see `pin_sort`).

use super::pin_sort::PinnedSort;
use super::*;

impl ClientShellState {
    /// The place among the pins shown that a point stands for: the row under
    /// it, the first above the rows, the last below them; None outside the
    /// pinned section.
    pub(super) fn pin_index_at(&self, point: (u16, u16)) -> Option<usize> {
        if !super::contains(self.hits.pinned_section, point) {
            return None;
        }
        let (first, _) = self.hits.pins.first()?;
        let offset = usize::from(point.1.saturating_sub(first.y));
        Some(offset.min(self.hits.pins.len() - 1))
    }

    /// Puts the pin `pane_id` at `index` among the pins shown. In an order
    /// other than the pins' own, the order shown, with the move, becomes
    /// their own.
    pub(super) fn place_pin(
        &mut self,
        pane_id: &str,
        index: usize,
        outcome: &mut ClientShellInput,
    ) {
        if !self.endpoint_offers("agent.pin.set") {
            return;
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let shown = super::agent_pins::shown_pins(snapshot, self.config.pinned_sort);
        let Some(placed) = super::pin_sort::dropped(&shown, pane_id, index) else {
            return;
        };
        let all = super::agent_pins::pinned_by_person(snapshot);
        let placed = super::pin_sort::with_shown(&all, &placed);
        let moves = super::pin_sort::moves(&all, &placed, pane_id);
        for (pane_id, by) in moves {
            self.push_endpoint_method(super::context_menu::pin_method(pane_id, true, by), outcome);
        }
        if self.config.pinned_sort != PinnedSort::Custom {
            self.config.pinned_sort = PinnedSort::Custom;
            self.persist_chrome_preferences(outcome);
        }
        outcome.repaint = true;
    }

    /// Moves the pin `pane_id` `by` places among the pins shown.
    pub(super) fn step_pin(&mut self, pane_id: &str, by: isize, outcome: &mut ClientShellInput) {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let shown = super::agent_pins::shown_pins(snapshot, self.config.pinned_sort);
        let Some(index) = shown
            .iter()
            .position(|shown| shown == pane_id)
            .and_then(|place| place.checked_add_signed(by))
        else {
            return;
        };
        self.place_pin(pane_id, index, outcome);
    }
}
