//! Which terminals are pinned and in what order (see `crate::agent_pin`).

use crate::terminal::{TerminalId, TerminalPin};

use super::state::AppState;

impl AppState {
    /// Every terminal a pane shows, space by space, tab by tab, in layout order.
    fn terminals_in_layout_order(&self) -> Vec<TerminalId> {
        self.workspaces
            .iter()
            .flat_map(|workspace| &workspace.tabs)
            .flat_map(|tab| {
                tab.layout
                    .pane_ids()
                    .into_iter()
                    .filter_map(|pane_id| tab.terminal_id(pane_id).cloned())
            })
            .collect()
    }

    /// The pinned terminals, highest first.
    pub(crate) fn pinned_terminals(&self) -> Vec<TerminalId> {
        let mut pinned = self
            .terminals_in_layout_order()
            .into_iter()
            .enumerate()
            .filter_map(|(place, id)| Some((self.terminals.get(&id)?.pin?.order, place, id)))
            .collect::<Vec<_>>();
        pinned.sort_by_key(|(order, place, _)| (*order, *place));
        pinned.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Pins exactly `pinned`, in that order, and unpins `unpinned`. True when
    /// any pin changed.
    pub(crate) fn set_pins(
        &mut self,
        pinned: &[TerminalId],
        unpinned: Option<&TerminalId>,
    ) -> bool {
        let mut changed = false;
        if let Some(terminal) = unpinned.and_then(|id| self.terminals.get_mut(id)) {
            changed |= terminal.pin.take().is_some();
        }
        for (place, id) in pinned.iter().enumerate() {
            let Some(terminal) = self.terminals.get_mut(id) else {
                continue;
            };
            let pin = Some(TerminalPin {
                order: place as u64 + 1,
            });
            changed |= terminal.pin != pin;
            terminal.pin = pin;
        }
        changed
    }

    /// Pins every agent marked TODO after the pins there are, in layout order:
    /// what a session saved by a build without pins needs once, since its TODO
    /// marks then stood for both. True when anything was pinned.
    pub(crate) fn pin_todo_marks(&mut self) -> bool {
        let mut pinned = self.pinned_terminals();
        let marked = self
            .terminals_in_layout_order()
            .into_iter()
            .filter(|id| {
                !pinned.contains(id)
                    && self
                        .terminals
                        .get(id)
                        .is_some_and(|terminal| terminal.todo.is_some())
            })
            .collect::<Vec<_>>();
        if marked.is_empty() {
            return false;
        }
        pinned.extend(marked);
        self.set_pins(&pinned, None)
    }
}

#[cfg(test)]
mod tests {
    use crate::terminal::{TerminalPin, TerminalTodo};
    use crate::workspace::Workspace;

    use super::AppState;

    fn state_with_panes(count: usize) -> AppState {
        let mut state = AppState::test_new();
        let mut workspace = Workspace::test_new("herd");
        for _ in 1..count {
            workspace.test_split(ratatui::layout::Direction::Horizontal);
        }
        state.workspaces = vec![workspace];
        state.active = Some(0);
        state.ensure_test_terminals();
        state
    }

    fn terminal_ids(state: &AppState) -> Vec<crate::terminal::TerminalId> {
        let tab = &state.workspaces[0].tabs[0];
        tab.layout
            .pane_ids()
            .into_iter()
            .map(|pane_id| tab.terminal_id(pane_id).unwrap().clone())
            .collect()
    }

    #[test]
    fn todo_marks_are_pinned_once_after_the_pins_there_are() {
        let mut state = state_with_panes(3);
        let ids = terminal_ids(&state);
        for id in [&ids[0], &ids[2]] {
            state.terminals.get_mut(id).unwrap().todo = Some(TerminalTodo::default());
        }
        state.terminals.get_mut(&ids[1]).unwrap().pin = Some(TerminalPin { order: 7 });

        assert!(state.pin_todo_marks());
        assert_eq!(
            state.pinned_terminals(),
            [ids[1].clone(), ids[0].clone(), ids[2].clone()]
        );
        assert_eq!(state.terminals[&ids[2]].pin, Some(TerminalPin { order: 3 }));
        // The marks stay; a second run changes nothing.
        assert!(state.terminals[&ids[0]].todo.is_some());
        assert!(!state.pin_todo_marks());
    }
}
