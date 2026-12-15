use super::*;

pub(super) const REMIND_TITLE: &str = "remind me in: 30m, 2h, 1h30m, 1d or 18:00";
pub(super) const REMIND_RETRY_TITLE: &str = "can't read that; try 30m, 2h, 1h30m, 1d or 18:00";

impl ClientContextMenuOverlay {
    pub(super) fn items(&self) -> Vec<ClientContextMenuItem> {
        use ClientContextMenuAction as Action;

        let item = |label: &'static str, action| ClientContextMenuItem {
            label: label.into(),
            action,
        };
        let mut items = self.base_items();
        if let ClientContextMenuTarget::Workspace { folders: true, .. } = &self.target {
            items.push(item("Move to folder...", Action::MoveToFolder));
        }
        items
    }

    fn base_items(&self) -> Vec<ClientContextMenuItem> {
        use ClientContextMenuAction as Action;

        let item = |label: &'static str, action| ClientContextMenuItem {
            label: label.into(),
            action,
        };
        match &self.target {
            ClientContextMenuTarget::Workspace { is_git: false, .. } => {
                vec![item("Rename", Action::Rename), item("Close", Action::Close)]
            }
            ClientContextMenuTarget::Workspace {
                is_linked_worktree: false,
                has_worktree_children: false,
                ..
            } => vec![
                item("Rename", Action::Rename),
                item("Close", Action::Close),
                item("New worktree", Action::NewWorktree),
                item("Open worktree...", Action::OpenWorktree),
            ],
            ClientContextMenuTarget::Workspace {
                is_linked_worktree: true,
                ..
            } => vec![
                item("Rename", Action::Rename),
                item("Close", Action::Close),
                item("Delete worktree checkout...", Action::RemoveWorktree),
            ],
            ClientContextMenuTarget::Workspace {
                has_worktree_children: true,
                close_group,
                collapsed,
                ..
            } => vec![
                item("Rename", Action::Rename),
                item(
                    if *close_group { "Close group" } else { "Close" },
                    Action::Close,
                ),
                item("New worktree", Action::NewWorktree),
                item("Open worktree...", Action::OpenWorktree),
                item(
                    if *collapsed { "Expand" } else { "Collapse" },
                    Action::ToggleGroup,
                ),
            ],
            ClientContextMenuTarget::Tab { .. } => vec![
                item("New tab", Action::NewTab),
                item("Rename", Action::Rename),
                item("Close", Action::Close),
            ],
            ClientContextMenuTarget::Pane {
                source_pane_id,
                has_manual_label,
                right_click_passthrough,
                todo,
                ..
            } => {
                let mut items = vec![item("Rename pane", Action::RenamePane)];
                if *has_manual_label {
                    items.push(item("Clear pane name", Action::ClearPaneName));
                }
                if let Some(todo) = todo {
                    items.extend(todo_items(*todo));
                }
                if source_pane_id.is_some() {
                    items.push(item("Swap with focused pane", Action::SwapWithFocusedPane));
                }
                items.extend([
                    item("Split right", Action::SplitRight),
                    item("Split down", Action::SplitDown),
                    item("Zoom", Action::Zoom),
                    item(
                        if *right_click_passthrough {
                            "Use Herdr right-click menu"
                        } else {
                            "Send right-clicks to pane"
                        },
                        Action::ToggleRightClickPassthrough,
                    ),
                    item("Close pane", Action::ClosePane),
                ]);
                items
            }
            ClientContextMenuTarget::Agent {
                todo,
                filed_apart,
                insight,
                folders,
                ..
            } => {
                let mut items = todo.map(todo_items).unwrap_or_default();
                if let Some(insight) = insight {
                    items.extend(super::agent_menu::insight_items(insight));
                }
                if *folders {
                    items.push(item("Move to folder...", Action::MoveToFolder));
                    if *filed_apart {
                        items.push(item("Follow its space's folder", Action::FollowSpaceFolder));
                    }
                }
                items
            }
            ClientContextMenuTarget::AgentGroup { head, relaunch, .. } => {
                super::agent_menu::group_items(*head, *relaunch)
            }
            ClientContextMenuTarget::ClosedAgent { relaunch, .. } => {
                super::agent_menu::closed_items(*relaunch)
            }
            ClientContextMenuTarget::Logins { labels, .. } => labels
                .iter()
                .enumerate()
                .map(|(index, label)| ClientContextMenuItem {
                    label: label.clone().into(),
                    action: Action::PickLogin(index),
                })
                .collect(),
            ClientContextMenuTarget::Folder { muted, compact, .. } => {
                let mut items = vec![
                    item("New subfolder...", Action::NewFolder),
                    item("Move up", Action::MoveFolderUp),
                    item("Move down", Action::MoveFolderDown),
                    item("Move to folder...", Action::MoveToFolder),
                    item("Rename...", Action::RenameFolder),
                    item(
                        if *muted {
                            "Unmute notifications"
                        } else {
                            "Mute notifications"
                        },
                        Action::ToggleMuteFolder,
                    ),
                    item("Delete folder", Action::DeleteFolder),
                    item("Show only this folder", Action::ShowOnlyFolder),
                    item("Expand all", Action::ExpandAllFolders),
                    item("Collapse all", Action::CollapseAllFolders),
                ];
                if !compact.is_empty() {
                    items.push(ClientContextMenuItem {
                        label: format!(
                            "Compact {} agent{} over 250k",
                            compact.len(),
                            if compact.len() == 1 { "" } else { "s" }
                        )
                        .into(),
                        action: Action::Compact,
                    });
                }
                items
            }
            ClientContextMenuTarget::SidebarSection {
                section,
                filtered,
                next_agent_view,
                sweep,
                undo,
                closed,
            } => {
                let mut items = Vec::new();
                if *section == super::folders::FolderSection::Agents {
                    items.push(item(
                        match next_agent_view {
                            crate::config::AgentPanelSortConfig::Spaces => "Show folders",
                            crate::config::AgentPanelSortConfig::Priority => "Show by priority",
                            crate::config::AgentPanelSortConfig::Directions => "Show by direction",
                            crate::config::AgentPanelSortConfig::Layers => "Show by layer",
                        },
                        Action::ToggleAgentView,
                    ));
                }
                items.extend([
                    item("New folder...", Action::NewFolder),
                    item("Filter...", Action::FilterSidebar),
                ]);
                if *filtered {
                    items.push(item(
                        match section {
                            super::folders::FolderSection::Spaces => {
                                "Move shown spaces to folder..."
                            }
                            super::folders::FolderSection::Agents => {
                                "Move shown agents to folder..."
                            }
                        },
                        Action::MoveShownToFolder,
                    ));
                    items.push(item("Clear filter", Action::ClearSidebarFilter));
                }
                items.extend([
                    item("Expand all", Action::ExpandAllFolders),
                    item("Collapse all", Action::CollapseAllFolders),
                ]);
                if *section == super::folders::FolderSection::Agents {
                    if *sweep {
                        items.push(item("Close finished tabs", Action::CloseFinishedTabs));
                    }
                    if *closed {
                        items.push(item("Forget closed agents", Action::ForgetAllClosed));
                    }
                }
                if *undo {
                    items.push(item("Undo layout change", Action::UndoLayout));
                }
                items
            }
        }
    }
}

/// The actions an agent's menu runs through `pane.agent.act`.
fn is_agent_action(action: ClientContextMenuAction) -> bool {
    use ClientContextMenuAction as Action;

    matches!(
        action,
        Action::DismissQuestion
            | Action::RelaunchAs
            | Action::ContinueAfterReset
            | Action::StopContinueAfterReset
            | Action::Compact
            | Action::FinishAgent
    )
}

/// Pins the agent of `pane_id`, moved `move_by` places, or unpins it.
pub(super) fn pin_method(
    pane_id: String,
    pinned: bool,
    move_by: i32,
) -> crate::api::schema::Method {
    crate::api::schema::Method::AgentPinSet(crate::api::schema::AgentPinSetParams {
        target: pane_id,
        pinned,
        move_by,
    })
}

fn todo_items(todo: PaneTodoMenu) -> Vec<ClientContextMenuItem> {
    use ClientContextMenuAction as Action;

    let item = |label: &'static str, action| ClientContextMenuItem {
        label: label.into(),
        action,
    };
    let mut items = vec![if todo.marked {
        item("Mark as done", Action::MarkTodoDone)
    } else {
        item("Mark as TODO", Action::MarkTodo)
    }];
    if todo.reminder {
        items.push(item("Change reminder...", Action::RemindMe));
        items.push(item("Cancel reminder", Action::CancelReminder));
    } else {
        items.push(item("Remind me in...", Action::RemindMe));
    }
    match todo.pin {
        Some(PinMenu::Unpinned) => items.push(item("Pin", Action::Pin)),
        Some(PinMenu::Pinned { first, last }) => {
            items.push(item("Unpin", Action::Unpin));
            if !first {
                items.push(item("Move pin up", Action::MovePinUp));
            }
            if !last {
                items.push(item("Move pin down", Action::MovePinDown));
            }
        }
        None => {}
    }
    items
}

impl ClientShellState {
    pub(super) fn open_workspace_context_menu(&mut self, workspace_id: String, x: u16, y: u16) {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let Some(workspace) = snapshot
            .workspaces
            .iter()
            .find(|workspace| workspace.workspace_id == workspace_id)
        else {
            return;
        };
        let worktree = workspace.worktree.as_ref();
        let has_worktree_children = worktree.is_some_and(|worktree| {
            !worktree.is_linked_worktree
                && snapshot.workspaces.iter().any(|candidate| {
                    candidate.worktree.as_ref().is_some_and(|candidate| {
                        candidate.key == worktree.key && candidate.is_linked_worktree
                    })
                })
        });
        let close_group = super::sidebar::workspace_close_is_group(snapshot, workspace);
        let collapsed = worktree.is_some_and(|worktree| {
            self.group_is_collapsed(&self.active_endpoint_id, &worktree.key)
        });
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Workspace {
                workspace_id,
                is_git: worktree.is_some() || workspace.branch.is_some(),
                is_linked_worktree: worktree.is_some_and(|worktree| worktree.is_linked_worktree),
                has_worktree_children,
                close_group,
                collapsed,
                folders: self.sidebar_has_folders(),
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    pub(super) fn open_tab_context_menu(&mut self, tab_id: String, x: u16, y: u16) {
        let Some(tab) = self
            .snapshot
            .as_deref()
            .and_then(|snapshot| snapshot.tabs.iter().find(|tab| tab.tab_id == tab_id))
        else {
            return;
        };
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Tab {
                tab_id,
                workspace_id: tab.workspace_id.clone(),
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    pub(super) fn open_pane_context_menu(&mut self, pane_id: String, x: u16, y: u16) {
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let Some(pane) = snapshot.panes.iter().find(|pane| pane.pane_id == pane_id) else {
            return;
        };
        let source_pane_id = snapshot
            .focused_pane_id
            .clone()
            .filter(|focused| focused != &pane_id);
        let todo = self.pane_todo_menu(&pane_id);
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Pane {
                workspace_id: pane.workspace_id.clone(),
                source_pane_id,
                has_manual_label: pane.label.is_some(),
                right_click_passthrough: pane.right_click_passthrough,
                todo,
                pane_id,
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    /// Opens the menu of an agent row: its TODO mark when the server offers
    /// one, and its folder. Returns false when there is nothing to offer, so
    /// the click falls through.
    pub(super) fn open_agent_context_menu(&mut self, pane_id: String, x: u16, y: u16) -> bool {
        let todo = self.pane_todo_menu(&pane_id);
        let workspace_id = self.snapshot.as_deref().and_then(|snapshot| {
            snapshot
                .agents
                .iter()
                .find(|agent| agent.pane_id == pane_id)
                .map(|agent| agent.workspace_id.clone())
        });
        let insight = self.agent_insight_menu(&pane_id);
        let folders = self.sidebar_has_folders();
        let (Some(workspace_id), true) =
            (workspace_id, todo.is_some() || folders || insight.is_some())
        else {
            return false;
        };
        let filed_apart = self.folders.agent_filed_apart(&pane_id);
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Agent {
                pane_id,
                workspace_id,
                todo,
                filed_apart,
                insight,
                folders,
            },
            x,
            y,
            highlighted: 0,
        }));
        true
    }

    pub(super) fn open_folder_context_menu(
        &mut self,
        section: super::folders::FolderSection,
        path: String,
        x: u16,
        y: u16,
    ) {
        let compact = match (section, self.snapshot.as_deref()) {
            (super::folders::FolderSection::Agents, Some(snapshot))
                if self.endpoint_offers("pane.agent.act") =>
            {
                super::agent_menu::compactable_in_folder(snapshot, &self.folders, &path)
            }
            _ => Vec::new(),
        };
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Folder {
                section,
                muted: self.folders.muted.contains(&path),
                compact,
                path,
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    pub(super) fn open_sidebar_section_context_menu(
        &mut self,
        section: super::folders::FolderSection,
        x: u16,
        y: u16,
    ) {
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::SidebarSection {
                section,
                filtered: !self.sidebar_filter.trim().is_empty(),
                next_agent_view: self.next_agent_view(),
                sweep: self.endpoint_offers("agent.sweep"),
                undo: !self.layout_undo.is_empty(),
                closed: self.has_closed_agents(),
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    fn pane_todo_menu(&self, pane_id: &str) -> Option<PaneTodoMenu> {
        let supported = self
            .endpoints
            .iter()
            .find(|endpoint| endpoint.endpoint_id == self.active_endpoint_id)
            .and_then(|endpoint| endpoint.methods.as_ref())
            .is_some_and(|methods| methods.iter().any(|method| method == "pane.todo.set"));
        if !supported {
            return None;
        }
        let agent = self
            .snapshot
            .as_deref()?
            .agents
            .iter()
            .find(|agent| agent.pane_id == pane_id)?;
        let has_token = |name: &str| agent.tokens.iter().any(|(key, _)| key == name);
        Some(PaneTodoMenu {
            marked: has_token(crate::pane_todo::TODO_TOKEN),
            reminder: has_token(crate::pane_todo::REMIND_AT_TOKEN),
            pin: self.pin_menu(pane_id),
        })
    }

    fn pin_menu(&self, pane_id: &str) -> Option<PinMenu> {
        if !self.endpoint_offers("agent.pin.set") {
            return None;
        }
        let pinned = super::agent_pins::pinned_by_person(self.snapshot.as_deref()?);
        // The pins' own order moves only while the section shows it.
        let custom = self.config.pinned_sort == super::pin_sort::PinnedSort::Custom;
        Some(match pinned.iter().position(|pinned| pinned == pane_id) {
            Some(place) => PinMenu::Pinned {
                first: !custom || place == 0,
                last: !custom || place + 1 == pinned.len(),
            },
            None => PinMenu::Unpinned,
        })
    }

    pub(super) fn move_context_menu_selection(&mut self, delta: isize) {
        let Some(ClientShellOverlay::ContextMenu(menu)) = self.overlay.as_mut() else {
            return;
        };
        let item_count = menu.items().len();
        if item_count == 0 {
            return;
        }
        menu.highlighted = (menu.highlighted as isize + delta)
            .clamp(0, item_count.saturating_sub(1) as isize) as usize;
    }

    pub(super) fn activate_context_menu_item(
        &mut self,
        index: usize,
        outcome: &mut ClientShellInput,
    ) {
        let Some(ClientShellOverlay::ContextMenu(menu)) = self.overlay.take() else {
            return;
        };
        let Some(action) = menu.items().get(index).map(|item| item.action) else {
            outcome.repaint = true;
            return;
        };
        let (x, y) = (menu.x, menu.y);
        match menu.target {
            ClientContextMenuTarget::Agent { pane_id, .. } if is_agent_action(action) => {
                self.activate_agent_action(vec![pane_id], action, x, y, outcome)
            }
            ClientContextMenuTarget::AgentGroup { pane_ids, .. } => {
                self.activate_agent_action(pane_ids, action, x, y, outcome)
            }
            ClientContextMenuTarget::ClosedAgent { key, .. } => {
                self.activate_closed_agent_action(key, action, x, y, outcome)
            }
            ClientContextMenuTarget::Logins {
                purpose, logins, ..
            } => {
                if let ClientContextMenuAction::PickLogin(index) = action {
                    if let Some(login) = logins.into_iter().nth(index) {
                        self.activate_login_choice(purpose, login, outcome);
                    }
                }
            }
            ClientContextMenuTarget::Folder { compact, .. }
                if action == ClientContextMenuAction::Compact =>
            {
                self.activate_agent_action(compact, action, x, y, outcome)
            }
            ClientContextMenuTarget::SidebarSection { .. }
                if self.activate_agents_section_action(action, outcome) => {}
            ClientContextMenuTarget::Workspace { workspace_id, .. }
                if action == ClientContextMenuAction::MoveToFolder =>
            {
                self.open_move_to_folder(FolderItem::Space { workspace_id })
            }
            ClientContextMenuTarget::Workspace {
                workspace_id,
                close_group,
                ..
            } => self.activate_workspace_context_action(workspace_id, close_group, action, outcome),
            ClientContextMenuTarget::Agent {
                pane_id,
                workspace_id,
                ..
            } if matches!(
                action,
                ClientContextMenuAction::MoveToFolder | ClientContextMenuAction::FollowSpaceFolder
            ) =>
            {
                if action == ClientContextMenuAction::MoveToFolder {
                    self.open_move_to_folder(FolderItem::Agent {
                        pane_id,
                        workspace_id,
                    });
                } else {
                    self.folders.follow_space(&pane_id);
                    self.persist_chrome_preferences(outcome);
                }
            }
            ClientContextMenuTarget::Folder { section, path, .. } => {
                self.activate_folder_action(section, Some(path), action, outcome)
            }
            ClientContextMenuTarget::SidebarSection { section, .. } => {
                self.activate_folder_action(section, None, action, outcome)
            }
            ClientContextMenuTarget::Tab {
                tab_id,
                workspace_id,
            } => self.activate_tab_context_action(tab_id, workspace_id, action, outcome),
            ClientContextMenuTarget::Agent { pane_id, .. } => {
                self.activate_pane_todo_action(pane_id, action, outcome)
            }
            ClientContextMenuTarget::Pane { pane_id, .. }
                if matches!(
                    action,
                    ClientContextMenuAction::MarkTodo
                        | ClientContextMenuAction::MarkTodoDone
                        | ClientContextMenuAction::RemindMe
                        | ClientContextMenuAction::CancelReminder
                        | ClientContextMenuAction::Pin
                        | ClientContextMenuAction::Unpin
                        | ClientContextMenuAction::MovePinUp
                        | ClientContextMenuAction::MovePinDown
                ) =>
            {
                self.activate_pane_todo_action(pane_id, action, outcome)
            }
            ClientContextMenuTarget::Pane {
                pane_id,
                workspace_id,
                source_pane_id,
                right_click_passthrough,
                ..
            } => self.activate_pane_context_action(
                pane_id,
                workspace_id,
                source_pane_id,
                right_click_passthrough,
                action,
                outcome,
            ),
        }
        outcome.repaint = true;
    }

    fn activate_pane_todo_action(
        &mut self,
        pane_id: String,
        action: ClientContextMenuAction,
        outcome: &mut ClientShellInput,
    ) {
        let set = |pane_id, todo, remind_at| {
            crate::api::schema::Method::PaneTodoSet(crate::api::schema::PaneTodoSetParams {
                pane_id,
                todo,
                remind_at,
            })
        };
        match action {
            ClientContextMenuAction::MarkTodo | ClientContextMenuAction::CancelReminder => {
                self.push_endpoint_method(set(pane_id, true, None), outcome)
            }
            ClientContextMenuAction::MarkTodoDone => {
                self.push_endpoint_method(set(pane_id, false, None), outcome)
            }
            ClientContextMenuAction::RemindMe => {
                self.overlay = Some(ClientShellOverlay::Rename(ClientRenameOverlay {
                    title: REMIND_TITLE,
                    input: TextEditor::new("1h", true),
                    target: ClientRenameTarget::Reminder { pane_id },
                }));
            }
            ClientContextMenuAction::Pin => {
                self.push_endpoint_method(pin_method(pane_id, true, 0), outcome)
            }
            ClientContextMenuAction::Unpin => {
                self.push_endpoint_method(pin_method(pane_id, false, 0), outcome)
            }
            ClientContextMenuAction::MovePinUp => {
                self.push_endpoint_method(pin_method(pane_id, true, -1), outcome)
            }
            ClientContextMenuAction::MovePinDown => {
                self.push_endpoint_method(pin_method(pane_id, true, 1), outcome)
            }
            _ => {}
        }
    }

    fn activate_workspace_context_action(
        &mut self,
        workspace_id: String,
        close_group: bool,
        action: ClientContextMenuAction,
        outcome: &mut ClientShellInput,
    ) {
        use crate::input::KeybindAction;

        match action {
            ClientContextMenuAction::Rename => {
                let label = self
                    .snapshot
                    .as_deref()
                    .and_then(|snapshot| {
                        snapshot
                            .workspaces
                            .iter()
                            .find(|workspace| workspace.workspace_id == workspace_id)
                    })
                    .map(|workspace| workspace.label.clone());
                if let Some(label) = label {
                    self.overlay = Some(ClientShellOverlay::Rename(ClientRenameOverlay {
                        title: "rename workspace",
                        input: TextEditor::new(&label, false),
                        target: ClientRenameTarget::Workspace { workspace_id },
                    }));
                }
            }
            ClientContextMenuAction::Close => {
                self.request_workspace_close(workspace_id, Some(close_group), outcome);
            }
            ClientContextMenuAction::NewWorktree => {
                self.begin_worktree_action_for(KeybindAction::NewWorktree, workspace_id, outcome)
            }
            ClientContextMenuAction::OpenWorktree => {
                self.begin_worktree_action_for(KeybindAction::OpenWorktree, workspace_id, outcome)
            }
            ClientContextMenuAction::RemoveWorktree => {
                self.begin_worktree_action_for(KeybindAction::RemoveWorktree, workspace_id, outcome)
            }
            ClientContextMenuAction::ToggleGroup => {
                let key = self.snapshot.as_deref().and_then(|snapshot| {
                    snapshot
                        .workspaces
                        .iter()
                        .find(|workspace| workspace.workspace_id == workspace_id)
                        .and_then(|workspace| workspace.worktree.as_ref())
                        .map(|worktree| worktree.key.clone())
                });
                if let Some(key) = key {
                    let endpoint_id = self.active_endpoint_id.clone();
                    self.toggle_collapsed_group(&endpoint_id, key);
                    self.persist_chrome_preferences(outcome);
                }
            }
            _ => {}
        }
    }

    fn activate_tab_context_action(
        &mut self,
        tab_id: String,
        workspace_id: String,
        action: ClientContextMenuAction,
        outcome: &mut ClientShellInput,
    ) {
        use crate::api::schema::{Method, TabTarget};

        self.push_endpoint_method(
            Method::TabFocus(TabTarget {
                tab_id: tab_id.clone(),
            }),
            outcome,
        );
        match action {
            ClientContextMenuAction::NewTab => {
                if self.config.prompt_new_tab_name {
                    let default_name = (self
                        .snapshot
                        .as_deref()
                        .map(|snapshot| {
                            snapshot
                                .tabs
                                .iter()
                                .filter(|tab| tab.workspace_id == workspace_id)
                                .count()
                        })
                        .unwrap_or(0)
                        + 1)
                    .to_string();
                    self.overlay = Some(ClientShellOverlay::Rename(ClientRenameOverlay {
                        title: "new tab",
                        input: TextEditor::new(&default_name, true),
                        target: ClientRenameTarget::NewTab {
                            workspace_id,
                            default_name,
                        },
                    }));
                } else {
                    self.push_endpoint_method(
                        Method::TabCreate(crate::api::schema::TabCreateParams {
                            workspace_id: Some(workspace_id),
                            cwd: None,
                            focus: true,
                            label: None,
                            env: Default::default(),
                        }),
                        outcome,
                    );
                }
            }
            ClientContextMenuAction::Rename => {
                let tab = self
                    .snapshot
                    .as_deref()
                    .and_then(|snapshot| snapshot.tabs.iter().find(|tab| tab.tab_id == tab_id));
                if let Some(tab) = tab {
                    self.overlay = Some(ClientShellOverlay::Rename(ClientRenameOverlay {
                        title: "rename tab",
                        input: TextEditor::new(&tab.label, false),
                        target: ClientRenameTarget::Tab {
                            tab_id,
                            auto_name: !tab.custom_label,
                            original_name: tab.label.clone(),
                        },
                    }));
                }
            }
            ClientContextMenuAction::Close => {
                self.request_tab_close(tab_id, outcome);
            }
            _ => {}
        }
    }

    fn activate_pane_context_action(
        &mut self,
        pane_id: String,
        workspace_id: String,
        source_pane_id: Option<String>,
        right_click_passthrough: bool,
        action: ClientContextMenuAction,
        outcome: &mut ClientShellInput,
    ) {
        use crate::api::schema::{
            Method, PaneInputSetParams, PaneRenameParams, PaneRightClickTarget, PaneSplitParams,
            PaneSwapParams, PaneTarget, PaneZoomMode, PaneZoomParams, SplitDirection,
        };

        match action {
            ClientContextMenuAction::RenamePane => {
                let label = self.snapshot.as_deref().and_then(|snapshot| {
                    snapshot
                        .panes
                        .iter()
                        .find(|pane| pane.pane_id == pane_id)
                        .and_then(|pane| pane.label.clone())
                });
                self.overlay = Some(ClientShellOverlay::Rename(ClientRenameOverlay {
                    title: "rename pane",
                    input: TextEditor::new(label.as_deref().unwrap_or_default(), label.is_none()),
                    target: ClientRenameTarget::Pane { pane_id },
                }));
            }
            ClientContextMenuAction::ClearPaneName => self.push_endpoint_method(
                Method::PaneRename(PaneRenameParams {
                    pane_id,
                    label: None,
                }),
                outcome,
            ),
            ClientContextMenuAction::SwapWithFocusedPane => {
                if let Some(source_pane_id) = source_pane_id {
                    self.push_endpoint_method(
                        Method::PaneSwap(PaneSwapParams {
                            pane_id: None,
                            direction: None,
                            source_pane_id: Some(source_pane_id.clone()),
                            target_pane_id: Some(pane_id),
                        }),
                        outcome,
                    );
                    self.push_endpoint_method(
                        Method::PaneFocus(PaneTarget {
                            pane_id: source_pane_id,
                        }),
                        outcome,
                    );
                }
            }
            ClientContextMenuAction::SplitRight | ClientContextMenuAction::SplitDown => {
                self.push_endpoint_method(
                    Method::PaneSplit(PaneSplitParams {
                        workspace_id: Some(workspace_id),
                        target_pane_id: Some(pane_id),
                        direction: if action == ClientContextMenuAction::SplitRight {
                            SplitDirection::Right
                        } else {
                            SplitDirection::Down
                        },
                        ratio: None,
                        cwd: None,
                        focus: true,
                        right_click: Default::default(),
                        env: Default::default(),
                    }),
                    outcome,
                );
            }
            ClientContextMenuAction::Zoom => self.push_endpoint_method(
                Method::PaneZoom(PaneZoomParams {
                    pane_id: Some(pane_id),
                    mode: PaneZoomMode::Toggle,
                }),
                outcome,
            ),
            ClientContextMenuAction::ToggleRightClickPassthrough => self.push_endpoint_method(
                Method::PaneInputSet(PaneInputSetParams {
                    pane_id,
                    right_click: if right_click_passthrough {
                        PaneRightClickTarget::Herdr
                    } else {
                        PaneRightClickTarget::Pane
                    },
                }),
                outcome,
            ),
            ClientContextMenuAction::ClosePane => self.request_pane_close(pane_id, outcome),
            _ => {}
        }
    }
}
