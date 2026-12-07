//! The agents in the pinned section at the bottom of the sidebar: the head,
//! which the labels of its session pin (see `crate::agent_labels`), then the
//! agents a person pinned (see `crate::agent_pin`) in the order they were
//! pinned. Every view of the agents list leaves them out, so none shows twice.

use crate::protocol::ClientShellAgent;

use super::ClientShellSnapshot;

/// The head: the first agent, in the server's order, whose labels pin it.
pub(super) fn head_agent(snapshot: &ClientShellSnapshot) -> Option<&ClientShellAgent> {
    snapshot
        .agents
        .iter()
        .find(|agent| super::agent_directions::labels_of(agent).pinned)
}

/// The place of a person's pin on the agent, lowest first.
pub(super) fn pin_order(agent: &ClientShellAgent) -> Option<u64> {
    agent
        .tokens
        .iter()
        .find(|(key, _)| key == crate::agent_pin::PIN_TOKEN)
        .map(|(_, value)| value.parse().unwrap_or(u64::MAX))
}

/// The agents a person pinned, in their pins' order, the head too when pinned.
pub(super) fn pinned_by_person(snapshot: &ClientShellSnapshot) -> Vec<String> {
    let mut pinned = snapshot
        .agents
        .iter()
        .enumerate()
        .filter_map(|(place, agent)| Some((pin_order(agent)?, place, agent.pane_id.clone())))
        .collect::<Vec<_>>();
    pinned.sort_by_key(|(order, place, _)| (*order, *place));
    pinned.into_iter().map(|(_, _, pane_id)| pane_id).collect()
}

/// The pinned agents under the head, in their pins' order.
pub(super) fn pinned_agents(snapshot: &ClientShellSnapshot) -> Vec<String> {
    let head = head_agent(snapshot).map(|agent| agent.pane_id.as_str());
    pinned_by_person(snapshot)
        .into_iter()
        .filter(|pane_id| Some(pane_id.as_str()) != head)
        .collect()
}

/// Every agent in the pinned section, head first.
pub(super) fn section_agents(snapshot: &ClientShellSnapshot) -> Vec<String> {
    head_agent(snapshot)
        .map(|agent| agent.pane_id.clone())
        .into_iter()
        .chain(pinned_agents(snapshot))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(pane_id: &str, tokens: &[(&str, &str)]) -> ClientShellAgent {
        ClientShellAgent {
            pane_id: pane_id.into(),
            workspace_id: "w1".into(),
            tab_id: "w1:t1".into(),
            name: None,
            display_agent: None,
            agent: Some("claude".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: crate::api::schema::AgentStatus::Idle,
            state_change_seq: 0,
            state_labels: Vec::new(),
            tokens: tokens
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            focused: false,
        }
    }

    #[test]
    fn the_head_comes_first_then_the_pins_in_their_order_each_once() {
        let mut snapshot = super::super::tests::snapshot();
        snapshot.agents = vec![
            agent("w1:p1", &[(crate::agent_pin::PIN_TOKEN, "2")]),
            agent("w1:p2", &[]),
            agent(
                "w1:p3",
                &[("herdr.label.pin", "1"), (crate::agent_pin::PIN_TOKEN, "3")],
            ),
            agent("w1:p4", &[(crate::agent_pin::PIN_TOKEN, "1")]),
            agent("w1:p5", &[("herdr.label.pin", "1")]),
        ];
        assert_eq!(section_agents(&snapshot), ["w1:p3", "w1:p4", "w1:p1"]);
        assert_eq!(pinned_by_person(&snapshot), ["w1:p4", "w1:p1", "w1:p3"]);
    }
}
