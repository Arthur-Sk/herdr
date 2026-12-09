//! What the sidebar's menus do with Claude agents (see `crate::agent_insight`
//! on the server): dismiss a question, relaunch under another login, continue
//! after a limit resets, compact, finish an agent, read the server's closed
//! agents and open one again, and step back a layout change.

use super::agent_insight_view::{self as view, AgentInsightView};
use super::folders::{AgentGroup, ClosedAgentEntry, GroupHead};
use super::*;
use crate::api::schema::{
    AgentClosedAddParams, AgentClosedForgetParams, AgentReopenParams, AgentSweepParams,
    ClosedAgentInfo, EmptyParams, Method, PaneAgentActParams, PaneAgentAction,
};
use crate::closed_agents::session_of_argv;

/// How many folders of departed agents are remembered until a read of the
/// closed list picks them up.
const DEPARTED_FOLDERS_KEPT: usize = 256;

/// How many layouts undo keeps.
const LAYOUT_UNDO_KEPT: usize = 30;

impl ClientShellState {
    pub(super) fn endpoint_offers(&self, method: &str) -> bool {
        self.endpoints
            .iter()
            .find(|endpoint| endpoint.endpoint_id == self.active_endpoint_id)
            .and_then(|endpoint| endpoint.methods.as_ref())
            .is_some_and(|methods| methods.iter().any(|offered| offered == method))
    }

    /// What an agent's menu offers for it: none unless it is a Claude agent
    /// the server reads and acts on.
    pub(super) fn agent_insight_menu(&self, pane_id: &str) -> Option<AgentInsightMenu> {
        if !self.endpoint_offers("pane.agent.act") {
            return None;
        }
        let snapshot = self.snapshot.as_deref()?;
        let agent = snapshot
            .agents
            .iter()
            .find(|agent| agent.pane_id == pane_id)?;
        let insight = AgentInsightView::of(agent);
        if !insight.known {
            return None;
        }
        let logins = view::login_statuses(&snapshot.agents);
        Some(AgentInsightMenu {
            asks: insight.asks,
            limited: insight.limit.is_some(),
            continue_after_reset: insight.continue_after_reset,
            compact: insight.context.is_some()
                && agent.agent_status != crate::api::schema::AgentStatus::Working,
            relaunch: insight.resume_argv.is_some()
                && logins
                    .iter()
                    .any(|status| Some(status.login.as_str()) != insight.login.as_deref()),
        })
    }

    /// The agents under a priority group's head, in any order.
    fn agents_under(&self, head: GroupHead) -> Vec<String> {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return Vec::new();
        };
        snapshot
            .agents
            .iter()
            .filter(|agent| AgentGroup::of_agent(agent) == head.group)
            .map(|agent| agent.pane_id.clone())
            .collect()
    }

    /// The menu of a priority group's head: what can be done to all its
    /// agents at once. False when there is nothing, so the click falls through.
    pub(super) fn open_agent_group_context_menu(
        &mut self,
        head: GroupHead,
        x: u16,
        y: u16,
    ) -> bool {
        if !matches!(head.group, AgentGroup::Question | AgentGroup::Limit)
            || !self.endpoint_offers("pane.agent.act")
        {
            return false;
        }
        let pane_ids = self.agents_under(head);
        if pane_ids.is_empty() {
            return false;
        }
        let relaunch = pane_ids.iter().any(|pane_id| {
            self.agent_insight_menu(pane_id)
                .is_some_and(|menu| menu.relaunch)
        });
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::AgentGroup {
                head,
                pane_ids,
                relaunch,
            },
            x,
            y,
            highlighted: 0,
        }));
        true
    }

    pub(super) fn open_closed_agent_context_menu(&mut self, key: String, x: u16, y: u16) {
        let relaunch = self.endpoint_offers("agent.reopen")
            && self
                .snapshot
                .as_deref()
                .is_some_and(|snapshot| view::login_statuses(&snapshot.agents).len() > 1);
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::ClosedAgent { key, relaunch },
            x,
            y,
            highlighted: 0,
        }));
    }

    /// The logins to pick from, free ones first, each with its limits.
    fn open_login_menu(&mut self, purpose: LoginPurpose, x: u16, y: u16) {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let statuses = view::login_statuses(&snapshot.agents);
        // A single agent is not offered the login it already runs under.
        let current = match &purpose {
            LoginPurpose::Relaunch { pane_ids } if pane_ids.len() == 1 => snapshot
                .agents
                .iter()
                .find(|agent| agent.pane_id == pane_ids[0])
                .and_then(|agent| AgentInsightView::of(agent).login),
            _ => None,
        };
        let choices = view::relaunch_choices(&statuses, current.as_deref());
        if choices.is_empty() {
            self.set_endpoint_error("no other Claude login found");
            return;
        }
        let labels = choices
            .iter()
            .map(|status| view::login_menu_label(status, None))
            .collect();
        let logins = choices.into_iter().map(|status| status.login).collect();
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Logins {
                purpose,
                logins,
                labels,
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    fn act_on_agent(
        &mut self,
        pane_id: String,
        action: PaneAgentAction,
        login: Option<String>,
        text: Option<String>,
        on: Option<bool>,
        outcome: &mut ClientShellInput,
    ) {
        let kind = if action == PaneAgentAction::Finish {
            let folder = self.agent_folder_of(&pane_id);
            PendingEndpointKind::CloseAgents {
                folders: vec![(pane_id.clone(), folder)],
            }
        } else {
            PendingEndpointKind::Generic
        };
        self.push_endpoint_method_with_kind(
            Method::PaneAgentAct(PaneAgentActParams {
                pane_id,
                action,
                login,
                text,
                on,
            }),
            kind,
            outcome,
        );
    }

    fn agent_folder_of(&self, pane_id: &str) -> Option<String> {
        let snapshot = self.snapshot.as_deref()?;
        let agent = snapshot
            .agents
            .iter()
            .find(|agent| agent.pane_id == pane_id)?;
        self.folders
            .agent_folder(&agent.pane_id, &agent.workspace_id)
            .map(str::to_owned)
    }

    /// Runs an agent-menu action on the agents it names. `x`/`y` place a menu
    /// it opens next.
    pub(super) fn activate_agent_action(
        &mut self,
        pane_ids: Vec<String>,
        action: ClientContextMenuAction,
        x: u16,
        y: u16,
        outcome: &mut ClientShellInput,
    ) {
        match action {
            ClientContextMenuAction::DismissQuestion => {
                for pane_id in pane_ids {
                    self.act_on_agent(
                        pane_id,
                        PaneAgentAction::DismissQuestion,
                        None,
                        None,
                        None,
                        outcome,
                    );
                }
            }
            ClientContextMenuAction::ContinueAfterReset
            | ClientContextMenuAction::StopContinueAfterReset => {
                let on = action == ClientContextMenuAction::ContinueAfterReset;
                for pane_id in pane_ids {
                    self.act_on_agent(
                        pane_id,
                        PaneAgentAction::ContinueAfterReset,
                        None,
                        None,
                        Some(on),
                        outcome,
                    );
                }
            }
            ClientContextMenuAction::Compact => {
                for pane_id in pane_ids {
                    self.act_on_agent(
                        pane_id,
                        PaneAgentAction::Send,
                        None,
                        Some("/compact".to_owned()),
                        None,
                        outcome,
                    );
                }
            }
            ClientContextMenuAction::FinishAgent => {
                for pane_id in pane_ids {
                    self.act_on_agent(pane_id, PaneAgentAction::Finish, None, None, None, outcome);
                }
            }
            ClientContextMenuAction::RelaunchAs => {
                self.open_login_menu(LoginPurpose::Relaunch { pane_ids }, x, y);
            }
            _ => {}
        }
    }

    pub(super) fn activate_login_choice(
        &mut self,
        purpose: LoginPurpose,
        login: String,
        outcome: &mut ClientShellInput,
    ) {
        match purpose {
            LoginPurpose::Relaunch { pane_ids } => {
                for pane_id in pane_ids {
                    self.act_on_agent(
                        pane_id,
                        PaneAgentAction::Relaunch,
                        Some(login.clone()),
                        None,
                        None,
                        outcome,
                    );
                }
            }
            LoginPurpose::Reopen { key } => self.reopen_closed_agent(&key, Some(&login), outcome),
        }
    }

    /// Opens a closed agent again in a new tab, under `login` when given.
    pub(super) fn reopen_closed_agent(
        &mut self,
        key: &str,
        login: Option<&str>,
        outcome: &mut ClientShellInput,
    ) {
        let params = if let Some(agent) = self.server_closed_agent(key).cloned() {
            AgentReopenParams {
                key: Some(key.to_owned()),
                login: login.map(str::to_owned),
                workspace_id: self.live_workspace(&agent.workspace_id),
                cwd: agent.cwd,
                argv: agent.argv,
                label: Some(agent.title).filter(|title| !title.trim().is_empty()),
            }
        } else if let Some(closed) = self.folders.closed.get(key).cloned() {
            let mut argv = closed.argv;
            if let (Some(login), Some(program)) = (login, argv.first_mut()) {
                *program = login.to_owned();
            }
            AgentReopenParams {
                workspace_id: self.live_workspace(&closed.workspace_id),
                cwd: closed.cwd,
                argv,
                label: Some(closed.title).filter(|title| !title.trim().is_empty()),
                ..AgentReopenParams::default()
            }
        } else {
            return;
        };
        self.push_endpoint_method_with_kind(
            Method::AgentReopen(params),
            PendingEndpointKind::ReopenAgent {
                key: key.to_owned(),
            },
            outcome,
        );
    }

    fn live_workspace(&self, workspace_id: &str) -> Option<String> {
        self.snapshot.as_deref().and_then(|snapshot| {
            snapshot
                .workspaces
                .iter()
                .any(|workspace| workspace.workspace_id == workspace_id)
                .then(|| workspace_id.to_owned())
        })
    }

    /// The server keeps the closed agents; else only this client's layout
    /// file does.
    pub(super) fn server_keeps_closed_agents(&self) -> bool {
        self.endpoint_offers("agent.closed.list")
    }

    fn server_closed_agent(&self, key: &str) -> Option<&ClosedAgentInfo> {
        self.closed_agents
            .agents
            .iter()
            .find(|agent| session_of_argv(&agent.argv) == Some(key))
    }

    /// The closed group's rows: the server's list and what the layout file
    /// still keeps apart from it.
    pub(super) fn closed_agent_entries(&self) -> Vec<ClosedAgentEntry> {
        if !self.sidebar_has_folders() {
            return Vec::new();
        }
        let mut entries = Vec::new();
        if self.server_keeps_closed_agents() {
            entries.extend(self.closed_agents.agents.iter().filter_map(|agent| {
                let key = session_of_argv(&agent.argv)?;
                Some(ClosedAgentEntry {
                    key: key.to_owned(),
                    title: agent.title.clone(),
                    folder: self.folders.closed_folders.get(key).cloned(),
                    closed_at: agent.closed_at,
                })
            }));
        }
        for (key, closed) in &self.folders.closed {
            if entries.iter().any(|entry| entry.key == *key) {
                continue;
            }
            entries.push(ClosedAgentEntry {
                key: key.clone(),
                title: closed.title.clone(),
                folder: closed.folder.clone(),
                closed_at: closed.closed_at,
            });
        }
        entries
    }

    pub(super) fn has_closed_agents(&self) -> bool {
        !self.folders.closed.is_empty()
            || (self.server_keeps_closed_agents() && !self.closed_agents.agents.is_empty())
    }

    /// Reads the server's closed agents when they changed, and hands it the
    /// ones the layout file kept, once.
    pub(crate) fn tick_closed_agents(&mut self, outcome: &mut ClientShellInput) {
        if !self.server_keeps_closed_agents() || !self.endpoint_is_online(&self.active_endpoint_id)
        {
            return;
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let revision = snapshot
            .workspaces
            .iter()
            .flat_map(|workspace| &workspace.tokens)
            .find(|(key, _)| key == crate::closed_agents::REVISION_TOKEN)
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let stamp = (
            self.active_endpoint_id.storage_key(),
            snapshot.boot_id.clone(),
            revision,
        );
        if self.closed_agents.requested.as_ref() != Some(&stamp) {
            self.closed_agents.requested = Some(stamp);
            self.push_endpoint_method_with_kind(
                Method::AgentClosedList(EmptyParams::default()),
                PendingEndpointKind::ClosedAgents,
                outcome,
            );
        }
        if self.folders.closed.is_empty()
            || self.closed_agents.migrating
            || self.closed_agents.migration_refused
            || !self.endpoint_offers("agent.closed.add")
        {
            return;
        }
        let mut keys = Vec::new();
        let mut agents = Vec::new();
        for (key, closed) in &self.folders.closed {
            if let Some(folder) = &closed.folder {
                self.folders
                    .closed_folders
                    .entry(key.clone())
                    .or_insert_with(|| folder.clone());
            }
            keys.push(key.clone());
            agents.push(ClosedAgentInfo {
                pane_id: String::new(),
                workspace_id: closed.workspace_id.clone(),
                title: closed.title.clone(),
                cwd: closed.cwd.clone(),
                argv: closed.argv.clone(),
                closed_at: closed.closed_at,
            });
        }
        self.closed_agents.migrating = self.push_endpoint_method_with_kind(
            Method::AgentClosedAdd(AgentClosedAddParams { agents }),
            PendingEndpointKind::MigrateClosedAgents { keys },
            outcome,
        );
    }

    /// Takes the server's list and notes the folder of each agent new in it.
    pub(super) fn receive_closed_agents(
        &mut self,
        agents: Vec<ClosedAgentInfo>,
        outcome: &mut ClientShellInput,
    ) {
        let mut changed = false;
        for agent in &agents {
            let Some(key) = session_of_argv(&agent.argv) else {
                continue;
            };
            if self.folders.closed_folders.contains_key(key) {
                continue;
            }
            let folder = self.closed_agents.departed_folders.remove(key).or_else(|| {
                self.live_workspace(&agent.workspace_id)?;
                self.folders
                    .agent_folder(&agent.pane_id, &agent.workspace_id)
                    .map(str::to_owned)
            });
            if let Some(folder) = folder {
                self.folders.closed_folders.insert(key.to_owned(), folder);
                changed = true;
            }
        }
        let listed = agents
            .iter()
            .filter_map(|agent| session_of_argv(&agent.argv))
            .collect::<HashSet<_>>();
        let legacy = &self.folders.closed;
        let before = self.folders.closed_folders.len();
        self.folders
            .closed_folders
            .retain(|key, _| listed.contains(key.as_str()) || legacy.contains_key(key));
        changed |= self.folders.closed_folders.len() != before;
        self.closed_agents.agents = agents;
        if changed {
            self.persist_chrome_preferences(outcome);
        }
        outcome.repaint = true;
    }

    /// Remembers the folders of Claude agents that leave with this snapshot,
    /// for the closed list to file them where they sat.
    pub(super) fn note_departed_agent_folders(&mut self, next: &ClientShellSnapshot) {
        let Some(previous) = self.snapshot.as_deref() else {
            return;
        };
        let staying = next
            .agents
            .iter()
            .filter_map(|agent| Some((agent.pane_id.as_str(), resume_token(agent)?)))
            .collect::<HashSet<_>>();
        for agent in &previous.agents {
            let Some(resume) = resume_token(agent) else {
                continue;
            };
            if staying.contains(&(agent.pane_id.as_str(), resume)) {
                continue;
            }
            let Ok(argv) = serde_json::from_str::<Vec<String>>(resume) else {
                continue;
            };
            let Some(key) = session_of_argv(&argv) else {
                continue;
            };
            let Some(folder) = self
                .folders
                .agent_folder(&agent.pane_id, &agent.workspace_id)
            else {
                continue;
            };
            if self.closed_agents.departed_folders.len() >= DEPARTED_FOLDERS_KEPT {
                self.closed_agents.departed_folders.clear();
            }
            self.closed_agents
                .departed_folders
                .insert(key.to_owned(), folder.to_owned());
        }
    }

    pub(super) fn activate_closed_agent_action(
        &mut self,
        key: String,
        action: ClientContextMenuAction,
        x: u16,
        y: u16,
        outcome: &mut ClientShellInput,
    ) {
        match action {
            ClientContextMenuAction::Reopen => self.reopen_closed_agent(&key, None, outcome),
            ClientContextMenuAction::ReopenAs => {
                self.open_login_menu(LoginPurpose::Reopen { key }, x, y)
            }
            ClientContextMenuAction::Forget => self.forget_closed_agent(&key, outcome),
            _ => {}
        }
    }

    /// The agents-section actions that are not about folders. True when
    /// `action` was one of them.
    pub(super) fn activate_agents_section_action(
        &mut self,
        action: ClientContextMenuAction,
        outcome: &mut ClientShellInput,
    ) -> bool {
        match action {
            ClientContextMenuAction::CloseFinishedTabs => {
                self.push_endpoint_method_with_kind(
                    Method::AgentSweep(AgentSweepParams { dry_run: false }),
                    PendingEndpointKind::CloseAgents {
                        folders: Vec::new(),
                    },
                    outcome,
                );
            }
            ClientContextMenuAction::ForgetAllClosed => self.forget_all_closed_agents(outcome),
            ClientContextMenuAction::UndoLayout => self.undo_layout(outcome),
            _ => return false,
        }
        true
    }

    /// Files the agents the server closed where they sat; a server that keeps
    /// no list leaves them to the layout file.
    pub(super) fn remember_closed_agents(
        &mut self,
        agents: Vec<ClosedAgentInfo>,
        folders: &[(String, Option<String>)],
        outcome: &mut ClientShellInput,
    ) {
        if agents.is_empty() {
            self.set_endpoint_error("no finished Claude tabs to close");
            outcome.repaint = true;
            return;
        }
        let server_keeps = self.server_keeps_closed_agents();
        for agent in agents {
            let folder = folders
                .iter()
                .find(|(pane_id, _)| *pane_id == agent.pane_id)
                .and_then(|(_, folder)| folder.clone())
                .or_else(|| {
                    self.folders
                        .space_folder(&agent.workspace_id)
                        .map(str::to_owned)
                });
            if !server_keeps {
                self.folders.remember_closed(agent, folder);
            } else if let (Some(key), Some(folder)) = (session_of_argv(&agent.argv), folder) {
                self.folders.closed_folders.insert(key.to_owned(), folder);
            }
        }
        self.persist_chrome_preferences(outcome);
    }

    pub(super) fn forget_closed_agent(&mut self, key: &str, outcome: &mut ClientShellInput) {
        if self.server_closed_agent(key).is_some() {
            self.closed_agents
                .agents
                .retain(|agent| session_of_argv(&agent.argv) != Some(key));
            self.push_endpoint_method_with_kind(
                Method::AgentClosedForget(AgentClosedForgetParams {
                    key: Some(key.to_owned()),
                    all: false,
                }),
                PendingEndpointKind::ClosedAgents,
                outcome,
            );
        }
        let removed = self.folders.closed.remove(key).is_some();
        if self.folders.closed_folders.remove(key).is_some() || removed {
            self.persist_chrome_preferences(outcome);
        }
        outcome.repaint = true;
    }

    fn forget_all_closed_agents(&mut self, outcome: &mut ClientShellInput) {
        if self.server_keeps_closed_agents() {
            self.closed_agents.agents.clear();
            self.push_endpoint_method_with_kind(
                Method::AgentClosedForget(AgentClosedForgetParams {
                    key: None,
                    all: true,
                }),
                PendingEndpointKind::ClosedAgents,
                outcome,
            );
        }
        self.folders.closed.clear();
        self.folders.closed_folders.clear();
        self.persist_chrome_preferences(outcome);
    }

    /// Before a save: the layout as it was, when its structure changed since
    /// the last save, goes on the undo stack.
    pub(super) fn note_layout_undo(&mut self) {
        let current = self.folders.clone();
        let Some(mark) = self.layout_undo_mark.replace(current) else {
            return;
        };
        if self
            .layout_undo_mark
            .as_ref()
            .is_some_and(|current| !current.same_structure(&mark))
        {
            self.layout_undo.push(mark);
            if self.layout_undo.len() > LAYOUT_UNDO_KEPT {
                self.layout_undo.remove(0);
            }
        }
    }

    pub(super) fn undo_layout(&mut self, outcome: &mut ClientShellInput) {
        let Some(previous) = self.layout_undo.pop() else {
            self.set_endpoint_error("nothing to undo");
            outcome.repaint = true;
            return;
        };
        self.folders.restore_structure(previous);
        self.layout_undo_mark = Some(self.folders.clone());
        self.store_chrome_preferences(outcome);
        outcome.repaint = true;
    }
}

/// What a Claude agent's menu adds.
pub(super) fn insight_items(menu: &AgentInsightMenu) -> Vec<ClientContextMenuItem> {
    use ClientContextMenuAction as Action;

    let item = |label: &'static str, action| ClientContextMenuItem {
        label: label.into(),
        action,
    };
    let mut items = Vec::new();
    if menu.asks {
        items.push(item("Dismiss question", Action::DismissQuestion));
    }
    if menu.limited {
        items.push(if menu.continue_after_reset {
            item("Don't continue after reset", Action::StopContinueAfterReset)
        } else {
            item("Continue after reset", Action::ContinueAfterReset)
        });
    }
    if menu.relaunch {
        items.push(item("Relaunch as...", Action::RelaunchAs));
    }
    if menu.compact {
        items.push(item("Compact context", Action::Compact));
    }
    items.push(item("Finish agent", Action::FinishAgent));
    items
}

/// What a priority group's head offers for all its agents.
pub(super) fn group_items(head: GroupHead, relaunch: bool) -> Vec<ClientContextMenuItem> {
    use ClientContextMenuAction as Action;

    let item = |label: &'static str, action| ClientContextMenuItem {
        label: label.into(),
        action,
    };
    match head.group {
        AgentGroup::Limit => {
            let mut items = vec![item("Continue all after reset", Action::ContinueAfterReset)];
            if relaunch {
                items.push(item("Relaunch all as...", Action::RelaunchAs));
            }
            items
        }
        AgentGroup::Question => vec![item("Dismiss all questions", Action::DismissQuestion)],
        _ => Vec::new(),
    }
}

pub(super) fn closed_items(relaunch: bool) -> Vec<ClientContextMenuItem> {
    use ClientContextMenuAction as Action;

    let item = |label: &'static str, action| ClientContextMenuItem {
        label: label.into(),
        action,
    };
    let mut items = vec![item("Reopen", Action::Reopen)];
    if relaunch {
        items.push(item("Reopen as...", Action::ReopenAs));
    }
    items.push(item("Forget", Action::Forget));
    items
}

/// Waiting Claude agents in `folder` whose context is over 250k: what
/// "Compact agents over 250k" sends /compact to.
pub(super) fn compactable_in_folder(
    snapshot: &ClientShellSnapshot,
    folders: &super::folders::SidebarFolders,
    folder: &str,
) -> Vec<String> {
    snapshot
        .agents
        .iter()
        .filter(|agent| {
            agent.agent_status != crate::api::schema::AgentStatus::Working
                && folders
                    .agent_folder(&agent.pane_id, &agent.workspace_id)
                    .is_some_and(|inside| super::folders::folder_contains(folder, inside))
                && AgentInsightView::of(agent).compactable()
        })
        .map(|agent| agent.pane_id.clone())
        .collect()
}

fn resume_token(agent: &crate::protocol::ClientShellAgent) -> Option<&str> {
    agent
        .tokens
        .iter()
        .find(|(key, _)| key == crate::agent_insight::RESUME_TOKEN)
        .map(|(_, value)| value.as_str())
}
