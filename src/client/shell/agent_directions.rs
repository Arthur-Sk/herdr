//! The views of the agents list that group agents by the labels their session
//! carries (see `crate::agent_labels`): by `group` as a tree ("directions") or
//! by `layer` ("layers"). The agents in the pinned section stay out of the
//! groups (see `agent_pins`). Inside a group the agents that need the
//! person come first, then the working ones, then the idle ones; a lead comes
//! first among agents in the same state. Agents without the label go last.

use crate::agent_labels::{self, AgentLabels};
use crate::api::schema::AgentStatus;
use crate::config::AgentPanelSortConfig;
use crate::protocol::ClientShellAgent;

use super::agent_insight_view::Attention;
use super::folders::{attention_rank, AgentGroup, AgentListRow, SidebarFilter, SidebarFolders};
use super::ClientShellSnapshot;

/// What the group of agents without the label is called.
pub(super) const UNLABELED: &str = "unlabeled";

/// Whether a view groups agents by their labels.
pub(super) fn groups_by_labels(view: AgentPanelSortConfig) -> bool {
    matches!(
        view,
        AgentPanelSortConfig::Directions | AgentPanelSortConfig::Layers
    )
}

/// The head of a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DirectionRow {
    /// What it folds under in `collapsed_groups`.
    pub(super) key: String,
    pub(super) label: String,
    pub(super) depth: u16,
    pub(super) collapsed: bool,
    /// Agents anywhere inside that need the person: asking or done.
    pub(super) needs_you: usize,
    /// Agents anywhere inside held by a usage limit or an expired login.
    pub(super) limited: usize,
    pub(super) working: usize,
    pub(super) idle: usize,
    /// The most urgent state among those that need the person.
    pub(super) needs_status: AgentStatus,
    /// An agent inside is marked TODO.
    pub(super) todo: bool,
}

/// Where an agent stands for the person, in the order a group lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Standing {
    NeedsYou,
    Working,
    Idle,
    Other,
}

impl Standing {
    pub(super) fn of(agent: &ClientShellAgent) -> Self {
        match AgentGroup::of_agent(agent) {
            AgentGroup::Question | AgentGroup::Limit | AgentGroup::Done => Self::NeedsYou,
            AgentGroup::Working => Self::Working,
            AgentGroup::Idle => Self::Idle,
            _ => Self::Other,
        }
    }
}

pub(super) fn labels_of(agent: &ClientShellAgent) -> AgentLabels {
    agent_labels::from_tokens(&agent.tokens)
}

/// The group path an agent files under in a view; empty without the label.
fn path_of(labels: &AgentLabels, view: AgentPanelSortConfig) -> Vec<String> {
    match view {
        AgentPanelSortConfig::Layers => labels.layer.iter().cloned().collect(),
        _ => labels
            .group
            .as_deref()
            .map(agent_labels::group_parts)
            .unwrap_or_default()
            .into_iter()
            .map(str::to_owned)
            .collect(),
    }
}

fn key_prefix(view: AgentPanelSortConfig) -> &'static str {
    match view {
        AgentPanelSortConfig::Layers => "layer:",
        _ => "group:",
    }
}

/// Whether some agent carries the label a view groups by.
pub(super) fn any_labelled(snapshot: &ClientShellSnapshot, view: AgentPanelSortConfig) -> bool {
    snapshot
        .agents
        .iter()
        .any(|agent| !path_of(&labels_of(agent), view).is_empty())
}

/// The order a group lists its agents in.
fn agent_rank(agent: &ClientShellAgent) -> (Standing, AgentGroup, u8, bool, String) {
    let labels = labels_of(agent);
    (
        Standing::of(agent),
        AgentGroup::of_agent(agent),
        attention_rank(agent.agent_status),
        !labels.lead,
        labels.name.unwrap_or_default().to_lowercase(),
    )
}

struct Node<'a> {
    label: String,
    key: String,
    agents: Vec<&'a ClientShellAgent>,
    children: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    fn new(label: String, key: String) -> Self {
        Self {
            label,
            key,
            agents: Vec::new(),
            children: Vec::new(),
        }
    }

    fn insert(&mut self, path: &[String], agent: &'a ClientShellAgent) {
        let Some((first, rest)) = path.split_first() else {
            self.agents.push(agent);
            return;
        };
        let index = match self.children.iter().position(|child| &child.label == first) {
            Some(index) => index,
            None => {
                // The root's key is the view's prefix: "group:".
                let separator = if self.key.ends_with(':') { "" } else { "/" };
                let key = format!("{}{separator}{first}", self.key);
                self.children.push(Node::new(first.clone(), key));
                self.children.len() - 1
            }
        };
        self.children[index].insert(rest, agent);
    }

    fn sort(&mut self) {
        self.agents.sort_by_cached_key(|agent| agent_rank(agent));
        self.children.sort_by(|left, right| {
            left.label
                .to_lowercase()
                .cmp(&right.label.to_lowercase())
                .then_with(|| left.label.cmp(&right.label))
        });
        for child in &mut self.children {
            child.sort();
        }
    }

    fn all_agents(&self) -> Vec<&'a ClientShellAgent> {
        let mut agents = self.agents.clone();
        for child in &self.children {
            agents.extend(child.all_agents());
        }
        agents
    }
}

/// The groups of a view, sorted, with the agents that match the filter and do
/// not stand in the pinned section; the group of agents without the label
/// last.
fn groups<'a>(
    snapshot: &'a ClientShellSnapshot,
    view: AgentPanelSortConfig,
    filter: &SidebarFilter,
) -> Vec<Node<'a>> {
    let prefix = key_prefix(view);
    let mut root = Node::new(String::new(), prefix.to_owned());
    let mut unlabeled = Node::new(UNLABELED.to_owned(), format!("{prefix}~"));
    let pinned = super::agent_pins::section_agents(snapshot);
    for agent in &snapshot.agents {
        if pinned.contains(&agent.pane_id) {
            continue;
        }
        let labels = labels_of(agent);
        if filter.is_active() && !filter.matches(&agent_text(snapshot, agent, &labels)) {
            continue;
        }
        let path = path_of(&labels, view);
        if path.is_empty() {
            unlabeled.agents.push(agent);
        } else {
            root.insert(&path, agent);
        }
    }
    root.sort();
    unlabeled.sort();
    let mut groups = root.children;
    if !unlabeled.agents.is_empty() {
        groups.push(unlabeled);
    }
    groups
}

/// What the filter matches an agent against: its labels and what the other
/// views match.
fn agent_text(
    snapshot: &ClientShellSnapshot,
    agent: &ClientShellAgent,
    labels: &AgentLabels,
) -> String {
    let mut text = super::folders::agent_text(snapshot, agent, None);
    for label in [&labels.name, &labels.group, &labels.layer, &labels.role]
        .into_iter()
        .flatten()
    {
        text.push(' ');
        text.push_str(label);
    }
    text
}

/// The agents list of a view that groups by labels: each group's head, its
/// own agents, then its subgroups.
pub(super) fn label_group_rows(
    snapshot: &ClientShellSnapshot,
    folders: &SidebarFolders,
    view: AgentPanelSortConfig,
    filter: &SidebarFilter,
) -> Vec<AgentListRow> {
    let mut rows = Vec::new();
    for group in groups(snapshot, view, filter) {
        push_group_rows(&group, 0, folders, filter, &mut rows);
    }
    rows
}

fn push_group_rows(
    node: &Node<'_>,
    depth: u16,
    folders: &SidebarFolders,
    filter: &SidebarFilter,
    rows: &mut Vec<AgentListRow>,
) {
    let collapsed = !filter.is_active() && folders.collapsed_groups.contains(&node.key);
    rows.push(AgentListRow::Direction(head_row(node, depth, collapsed)));
    if collapsed {
        return;
    }
    for agent in &node.agents {
        rows.push(AgentListRow::Agent {
            pane_id: agent.pane_id.clone(),
            depth: depth.saturating_add(1),
        });
    }
    for child in &node.children {
        push_group_rows(child, depth.saturating_add(1), folders, filter, rows);
    }
}

fn head_row(node: &Node<'_>, depth: u16, collapsed: bool) -> DirectionRow {
    let agents = node.all_agents();
    let mut row = DirectionRow {
        key: node.key.clone(),
        label: node.label.clone(),
        depth,
        collapsed,
        needs_you: 0,
        limited: 0,
        working: 0,
        idle: 0,
        needs_status: AgentStatus::Done,
        todo: agents
            .iter()
            .any(|agent| super::folders::agent_is_todo(agent)),
    };
    let mut most_urgent: Option<AgentStatus> = None;
    for agent in agents {
        if AgentGroup::of_agent(agent) == AgentGroup::Limit {
            row.limited += 1;
            continue;
        }
        match Standing::of(agent) {
            Standing::NeedsYou => {
                row.needs_you += 1;
                // A question colours the count as a blocked agent does.
                let status = if Attention::of(agent) == Attention::Question {
                    AgentStatus::Blocked
                } else {
                    agent.agent_status
                };
                if most_urgent.is_none_or(|known| attention_rank(status) < attention_rank(known)) {
                    most_urgent = Some(status);
                }
            }
            Standing::Working => row.working += 1,
            Standing::Idle | Standing::Other => row.idle += 1,
        }
    }
    if let Some(status) = most_urgent {
        row.needs_status = status;
    }
    row
}

/// Every agent of the groups in the order a view shows it, folded groups
/// included.
pub(super) fn label_group_order(
    snapshot: &ClientShellSnapshot,
    view: AgentPanelSortConfig,
) -> Vec<String> {
    let mut order = Vec::new();
    for group in groups(snapshot, view, &SidebarFilter::default()) {
        push_order(&group, &mut order);
    }
    order
}

fn push_order(node: &Node<'_>, order: &mut Vec<String>) {
    order.extend(node.agents.iter().map(|agent| agent.pane_id.clone()));
    for child in &node.children {
        push_order(child, order);
    }
}

/// An agent row of these views: "name · role" over "login · waits 2h · tab";
/// in the pinned section (`one_line`) "name · login" alone, the state left to
/// the icon.
pub(super) fn labelled_agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &super::ClientShellConfig,
    one_line: bool,
) -> Option<super::agent_sidebar::AgentRow> {
    use crate::ui::{ResolvedToken, ResolvedTokenKind};

    let mut row = super::agent_sidebar::agent_row(snapshot, pane_id, config, None)?;
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let labels = labels_of(agent);
    let name = shown_name(agent, &labels, row.insight.login.as_deref());
    let token = |kind| ResolvedToken {
        kind,
        style: Default::default(),
    };
    if one_line {
        let login = row
            .insight
            .login
            .clone()
            .filter(|login| name.as_ref() != Some(login));
        row.rows = vec![std::iter::once(token(ResolvedTokenKind::StateIcon))
            .chain(name.map(|name| token(ResolvedTokenKind::Workspace(name))))
            .chain(login.map(|login| token(ResolvedTokenKind::Custom(login))))
            .collect()];
        row.name_first = true;
        return Some(row);
    }
    let standing = Standing::of(agent);
    let wait = waited_since(agent).and_then(|since| {
        let age =
            super::agent_sidebar::age_label(crate::pane_todo::unix_now().saturating_sub(since));
        match standing {
            Standing::NeedsYou => Some(format!("waits {age}")),
            Standing::Idle => Some(format!("idle {age}")),
            Standing::Working | Standing::Other => None,
        }
    });
    let tab = snapshot
        .tabs
        .iter()
        .find(|tab| tab.tab_id == agent.tab_id)
        .map(|tab| tab.label.clone())
        .or_else(|| agent.terminal_title_stripped.clone());
    let mut first = vec![token(ResolvedTokenKind::StateIcon)];
    first.extend(name.map(|name| token(ResolvedTokenKind::Workspace(name))));
    first.extend(
        labels
            .role
            .map(|role| token(ResolvedTokenKind::Custom(role))),
    );
    let mut second = Vec::new();
    second.extend(
        row.insight
            .login
            .clone()
            .map(|login| token(ResolvedTokenKind::Custom(login))),
    );
    second.extend(wait.map(|wait| ResolvedToken {
        kind: ResolvedTokenKind::Custom(wait),
        style: crate::config::SidebarTokenStyle {
            bold: Some(standing == Standing::NeedsYou),
            ..Default::default()
        },
    }));
    second.extend(tab.map(|tab| token(ResolvedTokenKind::Tab(tab))));
    row.rows = if second.is_empty() {
        vec![first]
    } else {
        vec![first, second]
    };
    Some(row)
}

/// The name a row of these views shows: the `name` label, else the agent's
/// own, a Claude agent's login in place of plain "claude".
fn shown_name(
    agent: &ClientShellAgent,
    labels: &AgentLabels,
    login: Option<&str>,
) -> Option<String> {
    labels.name.clone().or_else(|| {
        let own = agent
            .display_agent
            .as_deref()
            .or(agent.name.as_deref())
            .or(agent.agent.as_deref())
            .or(agent.title.as_deref())?;
        Some(match (own, login) {
            ("claude", Some(login)) => login.to_owned(),
            (own, _) => own.to_owned(),
        })
    })
}

/// The name an agent's row shows in the pinned section.
pub(super) fn pinned_name(agent: &ClientShellAgent) -> String {
    let login = agent
        .tokens
        .iter()
        .find(|(key, _)| key == crate::agent_insight::LOGIN_TOKEN)
        .map(|(_, login)| login.as_str());
    shown_name(agent, &labels_of(agent), login).unwrap_or_default()
}

/// When the agent ended its last turn, in Unix seconds, as the server read it
/// from the transcript.
fn waited_since(agent: &ClientShellAgent) -> Option<u64> {
    agent
        .tokens
        .iter()
        .find(|(key, _)| key == crate::agent_insight::STOPPED_AT_TOKEN)
        .and_then(|(_, value)| value.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(pane_id: &str, status: AgentStatus, labels: &[(&str, &str)]) -> ClientShellAgent {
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
            agent_status: status,
            state_change_seq: 0,
            state_labels: Vec::new(),
            tokens: labels
                .iter()
                .map(|(key, value)| (format!("herdr.label.{key}"), (*value).to_owned()))
                .collect(),
            focused: false,
        }
    }

    fn snapshot(agents: Vec<ClientShellAgent>) -> ClientShellSnapshot {
        let mut snapshot = super::super::tests::snapshot();
        snapshot.agents = agents;
        snapshot
    }

    fn describe(rows: &[AgentListRow]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                AgentListRow::Direction(head) => format!(
                    "{}{} {}/{}/{}",
                    "  ".repeat(head.depth as usize),
                    head.label,
                    head.needs_you,
                    head.working,
                    head.idle
                ),
                AgentListRow::Agent { pane_id, depth } => {
                    format!("{}{pane_id}", "  ".repeat(*depth as usize))
                }
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn groups_by_path_with_needs_you_first_and_the_lead_first_in_a_state() {
        let snapshot = snapshot(vec![
            agent(
                "w1:p1",
                AgentStatus::Working,
                &[("group", "thex"), ("name", "b")],
            ),
            agent(
                "w1:p2",
                AgentStatus::Working,
                &[("group", "thex"), ("name", "c"), ("lead", "1")],
            ),
            agent(
                "w1:p3",
                AgentStatus::Done,
                &[("group", "thex"), ("name", "z")],
            ),
            agent("w1:p4", AgentStatus::Idle, &[("group", "ops/daily")]),
            agent("w1:p5", AgentStatus::Idle, &[("group", "ops")]),
            agent("w1:p6", AgentStatus::Blocked, &[]),
            agent(
                "w1:p7",
                AgentStatus::Idle,
                &[("group", "ops"), ("pin", "1")],
            ),
        ]);
        let rows = label_group_rows(
            &snapshot,
            &SidebarFolders::default(),
            AgentPanelSortConfig::Directions,
            &SidebarFilter::default(),
        );
        assert_eq!(
            describe(&rows),
            [
                "ops 0/0/2",
                "  w1:p5",
                "  daily 0/0/1",
                "    w1:p4",
                "thex 1/2/0",
                "  w1:p3",
                "  w1:p2",
                "  w1:p1",
                "unlabeled 1/0/0",
                "  w1:p6",
            ]
        );
        assert_eq!(
            label_group_order(&snapshot, AgentPanelSortConfig::Directions),
            ["w1:p5", "w1:p4", "w1:p3", "w1:p2", "w1:p1", "w1:p6"]
        );
    }

    #[test]
    fn a_group_counts_agents_held_by_a_limit_apart_from_those_that_need_you() {
        let limit = (crate::pane_todo::unix_now() + 3600).to_string();
        let mut limited = agent("w1:p1", AgentStatus::Done, &[("group", "thex")]);
        limited
            .tokens
            .push((crate::agent_insight::LIMIT_TOKEN.to_owned(), limit));
        let snapshot = snapshot(vec![
            limited,
            agent("w1:p2", AgentStatus::Done, &[("group", "thex")]),
            agent("w1:p3", AgentStatus::Idle, &[("group", "thex")]),
        ]);
        let rows = label_group_rows(
            &snapshot,
            &SidebarFolders::default(),
            AgentPanelSortConfig::Directions,
            &SidebarFilter::default(),
        );
        let AgentListRow::Direction(head) = &rows[0] else {
            panic!("{rows:?}");
        };
        assert_eq!(
            (head.needs_you, head.limited, head.working, head.idle),
            (1, 1, 0, 1)
        );
    }

    #[test]
    fn layers_group_by_layer_and_folded_groups_hide_their_agents() {
        let snapshot = snapshot(vec![
            agent(
                "w1:p1",
                AgentStatus::Idle,
                &[("group", "thex"), ("layer", "back")],
            ),
            agent(
                "w1:p2",
                AgentStatus::Idle,
                &[("group", "ops"), ("layer", "back")],
            ),
            agent("w1:p3", AgentStatus::Idle, &[("group", "ops")]),
        ]);
        let mut folders = SidebarFolders::default();
        folders.collapsed_groups.insert("layer:back".into());
        let rows = label_group_rows(
            &snapshot,
            &folders,
            AgentPanelSortConfig::Layers,
            &SidebarFilter::default(),
        );
        assert_eq!(
            describe(&rows),
            ["back 0/0/2", "unlabeled 0/0/1", "  w1:p3"]
        );
        assert!(matches!(&rows[0], AgentListRow::Direction(head) if head.collapsed));

        let rows = label_group_rows(
            &snapshot,
            &folders,
            AgentPanelSortConfig::Layers,
            &SidebarFilter::new("thex"),
        );
        assert_eq!(describe(&rows), ["back 0/0/1", "  w1:p1"]);
    }
}
