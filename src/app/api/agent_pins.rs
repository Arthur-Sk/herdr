use crate::api::schema::{AgentPinSetParams, ResponseResult};
use crate::app::App;

use super::responses::{encode_error_body, encode_success};

impl App {
    pub(super) fn handle_agent_pin_set(&mut self, id: String, params: AgentPinSetParams) -> String {
        let resolved = match self.resolve_agent_target(&params.target) {
            Ok(resolved) => resolved,
            Err(err) => return encode_error_body(id, self.agent_target_error_body(err)),
        };
        let Some(target) = self
            .state
            .terminals
            .get(resolved.terminal_id.as_str())
            .map(|terminal| terminal.id.clone())
        else {
            return encode_error_body(
                id,
                self.agent_target_error_body(
                    crate::app::terminal_targets::TerminalTargetError::NotFound {
                        target: params.target,
                    },
                ),
            );
        };
        let mut pinned = self.state.pinned_terminals();
        let place = pinned.iter().position(|id| *id == target);
        let changed = if params.pinned {
            let place = place.unwrap_or_else(|| {
                pinned.push(target.clone());
                pinned.len() - 1
            });
            pinned = crate::agent_pin::moved(pinned, place, params.move_by);
            self.state.set_pins(&pinned, None)
        } else {
            pinned.retain(|id| *id != target);
            self.state.set_pins(&pinned, Some(&target))
        };
        if changed {
            self.state.mark_session_dirty();
        }
        let pinned = self.pinned_pane_ids();
        encode_success(id, ResponseResult::AgentPins { pinned })
    }

    /// The public ids of the pinned agents' panes, highest first.
    fn pinned_pane_ids(&self) -> Vec<String> {
        let mut panes = Vec::new();
        for (ws_idx, workspace) in self.state.workspaces.iter().enumerate() {
            for tab in &workspace.tabs {
                for pane_id in tab.layout.pane_ids() {
                    let pin = tab
                        .terminal_id(pane_id)
                        .and_then(|terminal_id| self.state.terminals.get(terminal_id))
                        .and_then(|terminal| terminal.pin);
                    if let (Some(pin), Some(public)) = (pin, self.public_pane_id(ws_idx, pane_id)) {
                        panes.push((pin.order, public));
                    }
                }
            }
        }
        panes.sort_by_key(|(order, _)| *order);
        panes.into_iter().map(|(_, pane)| pane).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::api::schema::{AgentPinSetParams, Method, Request};
    use crate::app::App;
    use crate::config::Config;
    use crate::workspace::Workspace;

    /// Three agent panes: w1:p1, w1:p2, w1:p3.
    fn test_app() -> App {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        let mut workspace = Workspace::test_new("herd");
        workspace.test_split(ratatui::layout::Direction::Horizontal);
        workspace.test_split(ratatui::layout::Direction::Horizontal);
        app.state.workspaces = vec![workspace];
        app.state.active = Some(0);
        app.state.ensure_test_terminals();
        for (index, terminal) in app.state.terminals.values_mut().enumerate() {
            terminal.agent_name = Some(format!("agent-{index}"));
        }
        app
    }

    fn pin(app: &mut App, target: &str, pinned: bool, move_by: i32) -> serde_json::Value {
        serde_json::from_str(
            &app.handle_api_request_after_internal_events_drained(Request {
                id: "pin".into(),
                method: Method::AgentPinSet(AgentPinSetParams {
                    target: target.into(),
                    pinned,
                    move_by,
                }),
            }),
        )
        .unwrap()
    }

    fn pinned(response: &serde_json::Value) -> Vec<String> {
        serde_json::from_value(response["result"]["pinned"].clone())
            .unwrap_or_else(|_| panic!("{response}"))
    }

    #[test]
    fn pins_keep_the_order_they_were_set_in_and_move_and_go() {
        let mut app = test_app();
        pin(&mut app, "w1:p3", true, 0);
        let response = pin(&mut app, "w1:p1", true, 0);
        assert_eq!(pinned(&response), ["w1:p3", "w1:p1"]);
        assert!(app.state.session_dirty);

        // Pinning again keeps the place; a move takes it up, stopping at the top.
        assert_eq!(pinned(&pin(&mut app, "w1:p1", true, 0)), ["w1:p3", "w1:p1"]);
        assert_eq!(
            pinned(&pin(&mut app, "w1:p1", true, -5)),
            ["w1:p1", "w1:p3"]
        );
        assert_eq!(
            pinned(&pin(&mut app, "w1:p2", true, -1)),
            ["w1:p1", "w1:p2", "w1:p3"]
        );

        assert_eq!(
            pinned(&pin(&mut app, "w1:p2", false, 0)),
            ["w1:p1", "w1:p3"]
        );
        assert_eq!(
            pinned(&pin(&mut app, "w1:p2", false, 0)),
            ["w1:p1", "w1:p3"]
        );
        let agent: serde_json::Value = serde_json::from_str(
            &app.handle_api_request_after_internal_events_drained(Request {
                id: "get".into(),
                method: Method::AgentGet(crate::api::schema::AgentTarget {
                    target: "w1:p3".into(),
                }),
            }),
        )
        .unwrap();
        assert_eq!(agent["result"]["agent"]["pinned"], true, "{agent}");
    }

    #[test]
    fn an_unknown_target_is_refused() {
        let mut app = test_app();
        let response = pin(&mut app, "nobody", true, 0);
        assert_eq!(response["error"]["code"], "agent_not_found", "{response}");
    }
}
