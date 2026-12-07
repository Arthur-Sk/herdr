use crate::agent_labels::{self, AgentLabels};
use crate::api::schema::{AgentLabelsEntry, AgentLabelsSetParams, ResponseResult};
use crate::app::App;

use super::responses::{encode_error, encode_error_body, encode_success};

impl App {
    pub(super) fn handle_agent_labels_set(
        &mut self,
        id: String,
        params: AgentLabelsSetParams,
    ) -> String {
        let session = match (params.target.as_deref(), params.session.as_deref()) {
            (Some(_), Some(_)) | (None, None) => {
                return encode_error(
                    id,
                    "invalid_agent_labels",
                    "give an agent target or a session, not both",
                );
            }
            (None, Some(session)) => match agent_labels::session_key(session) {
                Ok(session) => session,
                Err(message) => return encode_error(id, "invalid_agent_labels", message),
            },
            (Some(target), None) => {
                let resolved = match self.resolve_agent_target(target) {
                    Ok(resolved) => resolved,
                    Err(err) => return encode_error_body(id, self.agent_target_error_body(err)),
                };
                let Some(session) = self
                    .state
                    .terminals
                    .get(resolved.terminal_id.as_str())
                    .and_then(crate::terminal::TerminalState::agent_session_key)
                else {
                    return encode_error(
                        id,
                        "agent_session_unknown",
                        format!("agent {target} has not reported its session yet"),
                    );
                };
                session
            }
        };
        let labels = AgentLabels {
            name: params.name,
            group: params.group,
            layer: params.layer,
            role: params.role,
            lead: params.lead,
            pinned: params.pinned,
        };
        let labels = match agent_labels::normalized(labels) {
            Ok(labels) => labels,
            Err(message) => return encode_error(id, "invalid_agent_labels", message),
        };
        if params.clear != agent_labels::is_empty(&labels) {
            return encode_error(
                id,
                "invalid_agent_labels",
                if params.clear {
                    "--clear takes no other label"
                } else {
                    "missing label to set; pass clear to remove them"
                },
            );
        }
        if self
            .state
            .agent_labels
            .set(&session, labels, crate::pane_todo::unix_now())
        {
            self.state.mark_session_dirty();
        }
        encode_success(
            id,
            ResponseResult::AgentLabels {
                labels: self.state.agent_labels.get(&session).cloned(),
                pane_id: self.pane_of_agent_session(&session),
                session,
            },
        )
    }

    pub(super) fn handle_agent_labels_list(&mut self, id: String) -> String {
        let entries = self
            .state
            .agent_labels
            .saved()
            .iter()
            .map(|(session, stored)| AgentLabelsEntry {
                session: session.clone(),
                labels: stored.labels.clone(),
                updated_at: stored.updated_at,
                pane_id: self.pane_of_agent_session(session),
            })
            .collect();
        encode_success(id, ResponseResult::AgentLabelsList { entries })
    }

    /// The public id of the pane that runs an agent session now.
    fn pane_of_agent_session(&self, session: &str) -> Option<String> {
        for (ws_idx, workspace) in self.state.workspaces.iter().enumerate() {
            for tab in &workspace.tabs {
                for pane_id in tab.panes.keys() {
                    let runs_it = tab
                        .terminal_id(*pane_id)
                        .and_then(|terminal_id| self.state.terminals.get(terminal_id))
                        .and_then(crate::terminal::TerminalState::agent_session_key)
                        .is_some_and(|key| key == session);
                    if runs_it {
                        return self.public_pane_id(ws_idx, *pane_id);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::api::schema::{AgentLabelsSetParams, EmptyParams, Method, Request};
    use crate::app::App;
    use crate::config::Config;
    use crate::workspace::Workspace;

    fn test_app() -> App {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = vec![Workspace::test_new("herd")];
        app.state.active = Some(0);
        app.state.ensure_test_terminals();
        app
    }

    fn params(session: &str) -> AgentLabelsSetParams {
        AgentLabelsSetParams {
            target: None,
            session: Some(session.into()),
            name: None,
            group: None,
            layer: None,
            role: None,
            lead: false,
            pinned: false,
            clear: false,
        }
    }

    fn call(app: &mut App, method: Method) -> serde_json::Value {
        serde_json::from_str(
            &app.handle_api_request_after_internal_events_drained(Request {
                id: "labels".into(),
                method,
            }),
        )
        .unwrap()
    }

    #[test]
    fn sets_lists_and_clears_labels_by_session() {
        let mut app = test_app();
        let mut set = params(" s-1 ");
        set.name = Some("Head".into());
        set.group = Some("ops / daily".into());
        set.pinned = true;
        let response = call(&mut app, Method::AgentLabelsSet(set));
        assert_eq!(response["result"]["session"], "s-1", "{response}");
        assert_eq!(
            response["result"]["labels"],
            serde_json::json!({"name": "Head", "group": "ops/daily", "pinned": true})
        );
        assert!(response["result"].get("pane_id").is_none());
        assert!(app.state.session_dirty);

        let response = call(&mut app, Method::AgentLabelsList(EmptyParams::default()));
        assert_eq!(response["result"]["entries"][0]["session"], "s-1");

        let mut clear = params("s-1");
        clear.clear = true;
        let response = call(&mut app, Method::AgentLabelsSet(clear));
        assert!(response["result"].get("labels").is_none(), "{response}");
        assert!(app.state.agent_labels.get("s-1").is_none());
    }

    #[test]
    fn refuses_unclear_requests() {
        let mut app = test_app();
        let response = call(&mut app, Method::AgentLabelsSet(params("s-1")));
        assert_eq!(response["error"]["code"], "invalid_agent_labels");

        let mut both = params("s-1");
        both.target = Some("w1:p1".into());
        both.name = Some("x".into());
        let response = call(&mut app, Method::AgentLabelsSet(both));
        assert_eq!(response["error"]["code"], "invalid_agent_labels");

        let mut clear_and_set = params("s-1");
        clear_and_set.clear = true;
        clear_and_set.role = Some("x".into());
        let response = call(&mut app, Method::AgentLabelsSet(clear_and_set));
        assert_eq!(response["error"]["code"], "invalid_agent_labels");

        let mut target = params("unused");
        target.session = None;
        target.target = Some("nobody".into());
        target.name = Some("x".into());
        let response = call(&mut app, Method::AgentLabelsSet(target));
        assert_eq!(response["error"]["code"], "agent_not_found", "{response}");
    }
}
