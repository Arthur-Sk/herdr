//! Pins: a person fixes an agent at the bottom of the sidebar to reach it fast.
//! A pin is a mark on the pane's terminal, as the TODO mark is (see
//! `crate::pane_todo`), and independent of it: it is saved in session.json,
//! survives restarts and live handoffs, and reaches the TUI as a reserved agent
//! token, so the frozen client-shell codec is unchanged. Pinned agents stand
//! in the order they were pinned until a pin is moved.

/// Agent token set while the pane is pinned; the value is the pin's order.
pub(crate) const PIN_TOKEN: &str = "herdr.pin";

/// `pinned` in its new order once the item at `index` moves `by` places,
/// negative toward the top, stopping at either end.
pub(crate) fn moved<T>(mut pinned: Vec<T>, index: usize, by: i32) -> Vec<T> {
    if index >= pinned.len() {
        return pinned;
    }
    let target = (index as i64 + i64::from(by)).clamp(0, pinned.len() as i64 - 1) as usize;
    let item = pinned.remove(index);
    pinned.insert(target, item);
    pinned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_moves_and_stops_at_the_ends() {
        assert_eq!(moved(vec!['a', 'b', 'c'], 2, -1), ['a', 'c', 'b']);
        assert_eq!(moved(vec!['a', 'b', 'c'], 0, 1), ['b', 'a', 'c']);
        assert_eq!(moved(vec!['a', 'b', 'c'], 1, -5), ['b', 'a', 'c']);
        assert_eq!(moved(vec!['a', 'b', 'c'], 1, 9), ['a', 'c', 'b']);
        assert_eq!(moved(vec!['a', 'b', 'c'], 3, -1), ['a', 'b', 'c']);
    }
}
