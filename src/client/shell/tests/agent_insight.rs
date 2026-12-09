use super::*;
use crate::agent_insight as insight;
use crate::api::schema::{Method, PaneAgentAction};

const LOGINS: &str = r#"[{"login":"claude","agents":1,"five_hour_percent":91},{"login":"claude-cc","agents":0,"five_hour_percent":12}]"#;

fn token(key: &str, value: &str) -> (String, String) {
    (key.to_owned(), value.to_owned())
}

/// A Claude agent the server reads: in `pane_<n>`, with `tokens` on top of
/// the logins every such agent carries.
fn claude(n: usize, status: AgentStatus, tokens: &[(&str, &str)]) -> ClientShellAgent {
    let mut all = vec![token(insight::LOGINS_TOKEN, LOGINS)];
    all.extend(tokens.iter().map(|(key, value)| token(key, value)));
    ClientShellAgent {
        pane_id: format!("pane_{n}"),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some("claude".into()),
        display_agent: None,
        agent: Some("claude".into()),
        title: Some(format!("agent {n}")),
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: status,
        state_change_seq: n as u64,
        state_labels: Vec::new(),
        tokens: all,
        focused: false,
    }
}

fn state_with(agents: Vec<ClientShellAgent>) -> ClientShellState {
    let mut projected = snapshot();
    projected.agents = agents;
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.set_endpoint_methods(Some(vec![
        "pane.focus".to_owned(),
        "pane.agent.act".to_owned(),
        "agent.sweep".to_owned(),
        "agent.reopen".to_owned(),
    ]));
    state
}

fn screen(state: &mut ClientShellState) -> String {
    let frame = state.compose(106, 60).expect("sidebar frame");
    frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn mouse(
    state: &mut ClientShellState,
    kind: MouseEventKind,
    (column, row): (u16, u16),
) -> ClientShellInput {
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })])
}

fn agent_at(state: &ClientShellState, pane_id: &str) -> (u16, u16) {
    let (rect, _) = state
        .hits
        .agents
        .iter()
        .find(|(_, candidate)| candidate == pane_id)
        .unwrap_or_else(|| panic!("agent {pane_id}"));
    (rect.x + 4, rect.y)
}

fn shown_agents(state: &ClientShellState) -> Vec<String> {
    state
        .hits
        .agents
        .iter()
        .map(|(_, pane_id)| pane_id.clone())
        .collect()
}

fn menu_actions(state: &ClientShellState) -> Vec<ClientContextMenuAction> {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => {
            menu.items().iter().map(|item| item.action).collect()
        }
        _ => Vec::new(),
    }
}

fn menu_labels(state: &ClientShellState) -> Vec<String> {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => menu
            .items()
            .iter()
            .map(|item| item.label.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

fn choose(state: &mut ClientShellState, action: ClientContextMenuAction) -> ClientShellInput {
    let index = menu_actions(state)
        .iter()
        .position(|candidate| *candidate == action)
        .unwrap_or_else(|| panic!("menu item {action:?} in {:?}", menu_actions(state)));
    screen(state);
    let row = state.hits.context_menu_rows[index].0;
    mouse(
        state,
        MouseEventKind::Down(MouseButton::Left),
        (row.x + 1, row.y),
    )
}

fn requests(outcome: &ClientShellInput) -> Vec<(String, Method)> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => {
                Some((request.id.clone(), request.method.clone()))
            }
            _ => None,
        })
        .collect()
}

fn agent_act(outcome: &ClientShellInput) -> (String, crate::api::schema::PaneAgentActParams) {
    match &requests(outcome)[..] {
        [(id, Method::PaneAgentAct(params))] => (id.clone(), params.clone()),
        other => panic!("expected one pane.agent.act, got {other:?}"),
    }
}

fn in_an_hour() -> String {
    (crate::pane_todo::unix_now() + 3600).to_string()
}

#[test]
fn asking_and_limited_agents_get_groups_of_their_own_with_or_without_a_todo_mark() {
    let limit = in_an_hour();
    let mut state = state_with(vec![
        claude(1, AgentStatus::Idle, &[(insight::QUESTION_TOKEN, "1")]),
        claude(2, AgentStatus::Done, &[(insight::LIMIT_TOKEN, &limit)]),
        // A working agent's last message no longer stands.
        claude(3, AgentStatus::Working, &[(insight::QUESTION_TOKEN, "1")]),
        claude(4, AgentStatus::Blocked, &[]),
        claude(
            5,
            AgentStatus::Idle,
            &[
                (crate::pane_todo::TODO_TOKEN, "1"),
                (insight::QUESTION_TOKEN, "1"),
            ],
        ),
        claude(6, AgentStatus::Idle, &[]),
    ]);
    state.config.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    let text = screen(&mut state);
    let line_of = |needle: &str| {
        text.lines()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} in\n{text}"))
    };
    let heads = ["question 3", "limit 1", "working 1", "idle 1"].map(line_of);
    assert!(heads.is_sorted(), "{heads:?}\n{text}");
    assert!(!text.contains("todo"), "{text}");
    // Blocked before a seen question, the TODO mark only colouring its row;
    // the limit's reset time on its row.
    assert_eq!(
        shown_agents(&state),
        ["pane_4", "pane_5", "pane_1", "pane_2", "pane_3", "pane_6"]
    );
    let row_text = |pane_id: &str| {
        let (rect, _) = state
            .hits
            .agents
            .iter()
            .find(|(_, candidate)| candidate == pane_id)
            .expect("agent row");
        text.lines()
            .skip(usize::from(rect.y))
            .take(usize::from(rect.height))
            .map(|line| {
                line.chars()
                    .take(usize::from(rect.right()))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let limited = row_text("pane_2");
    assert!(limited.contains("⏸ "), "{limited}");
    let asking = row_text("pane_1");
    assert!(asking.contains('?'), "{asking}");
}

/// A limit stops the agent whatever its last message asked: the row files
/// under the limit and shows its reset time, not the question mark.
#[test]
fn a_held_limit_outranks_the_question_on_the_row() {
    let limit = in_an_hour();
    let mut state = state_with(vec![
        claude(
            1,
            AgentStatus::Idle,
            &[
                (insight::QUESTION_TOKEN, "1"),
                (insight::LIMIT_TOKEN, &limit),
            ],
        ),
        claude(2, AgentStatus::Idle, &[]),
    ]);
    state.config.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    let text = screen(&mut state);
    assert!(text.contains("limit 1"), "{text}");
    assert!(!text.contains("question"), "{text}");
    let (rect, _) = state
        .hits
        .agents
        .iter()
        .find(|(_, candidate)| candidate == "pane_1")
        .expect("agent row");
    let row = text
        .lines()
        .skip(usize::from(rect.y))
        .take(usize::from(rect.height))
        .map(|line| {
            line.chars()
                .skip(usize::from(rect.x))
                .take(usize::from(rect.width))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(row.contains("⏸ "), "{row}");
    assert!(!row.contains('?'), "{row}");
}

#[test]
fn agent_menu_dismisses_a_question_and_relaunches_under_a_free_login() {
    let argv = r#"["claude","--resume","5b1c"]"#;
    let mut state = state_with(vec![claude(
        1,
        AgentStatus::Idle,
        &[
            (insight::QUESTION_TOKEN, "1"),
            (insight::CONTEXT_TOKEN, "312000"),
            (insight::LOGIN_TOKEN, "claude"),
            (insight::RESUME_TOKEN, argv),
        ],
    )]);
    screen(&mut state);
    let at = agent_at(&state, "pane_1");
    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), at);
    assert_eq!(
        menu_actions(&state),
        [
            ClientContextMenuAction::DismissQuestion,
            ClientContextMenuAction::RelaunchAs,
            ClientContextMenuAction::Compact,
            ClientContextMenuAction::FinishAgent,
            ClientContextMenuAction::MoveToFolder,
        ]
    );
    let (_, params) = agent_act(&choose(
        &mut state,
        ClientContextMenuAction::DismissQuestion,
    ));
    assert_eq!(params.pane_id, "pane_1");
    assert_eq!(params.action, PaneAgentAction::DismissQuestion);

    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), at);
    let open = choose(&mut state, ClientContextMenuAction::RelaunchAs);
    assert!(requests(&open).is_empty());
    // Its own login is not offered; the others say how used they are.
    let labels = menu_labels(&state);
    assert_eq!(labels.len(), 1, "{labels:?}");
    assert!(
        labels[0].starts_with("cc") && labels[0].contains("5h 12%"),
        "{labels:?}"
    );
    let (_, params) = agent_act(&choose(&mut state, ClientContextMenuAction::PickLogin(0)));
    assert_eq!(params.action, PaneAgentAction::Relaunch);
    assert_eq!(params.login.as_deref(), Some("claude-cc"));

    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), at);
    let (_, params) = agent_act(&choose(&mut state, ClientContextMenuAction::Compact));
    assert_eq!(params.action, PaneAgentAction::Send);
    assert_eq!(params.text.as_deref(), Some("/compact"));
}

#[test]
fn the_limit_group_continues_all_its_agents_after_reset() {
    let limit = in_an_hour();
    let mut state = state_with(vec![
        claude(1, AgentStatus::Idle, &[(insight::LIMIT_TOKEN, &limit)]),
        claude(2, AgentStatus::Idle, &[(insight::LIMIT_TOKEN, "login")]),
        claude(3, AgentStatus::Idle, &[]),
    ]);
    state.config.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    screen(&mut state);
    let (head, group) = state.hits.agent_groups[0];
    assert_eq!(group.label(), "limit");
    mouse(
        &mut state,
        MouseEventKind::Down(MouseButton::Right),
        (head.x + 4, head.y),
    );
    let outcome = choose(&mut state, ClientContextMenuAction::ContinueAfterReset);
    let mut continued = requests(&outcome)
        .into_iter()
        .map(|(_, method)| match method {
            Method::PaneAgentAct(params) => {
                assert_eq!(params.action, PaneAgentAction::ContinueAfterReset);
                assert_eq!(params.on, Some(true));
                params.pane_id
            }
            other => panic!("{other:?}"),
        })
        .collect::<Vec<_>>();
    continued.sort();
    assert_eq!(continued, ["pane_1", "pane_2"]);
}

#[test]
fn a_finished_agent_waits_in_the_closed_group_and_a_click_reopens_it() {
    let mut state = state_with(vec![claude(1, AgentStatus::Idle, &[])]);
    screen(&mut state);
    let at = agent_at(&state, "pane_1");
    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), at);
    let (request_id, params) = agent_act(&choose(&mut state, ClientContextMenuAction::FinishAgent));
    assert_eq!(params.action, PaneAgentAction::Finish);
    let closed = crate::api::schema::ClosedAgentInfo {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        title: "Fix the parser".into(),
        cwd: "/repo".into(),
        argv: vec!["claude".into(), "--resume".into(), "5b1c".into()],
        closed_at: crate::pane_todo::unix_now() - 7200,
    };
    state.handle_endpoint_result(
        "boot-1",
        &request_id,
        Ok(crate::api::schema::ResponseResult::ClosedAgents {
            agents: vec![closed],
        }),
    );
    assert!(state.folders.closed.contains_key("5b1c"));

    // Folded at first; a click on its head opens it.
    let text = screen(&mut state);
    assert!(text.contains("▸ × closed 1"), "{text}");
    assert!(state.hits.closed_agents.is_empty());
    let (head, _) = *state
        .hits
        .agent_groups
        .iter()
        .find(|(_, head)| head.label() == "closed")
        .expect("closed head");
    mouse(
        &mut state,
        MouseEventKind::Down(MouseButton::Left),
        (head.x + 3, head.y),
    );
    mouse(
        &mut state,
        MouseEventKind::Up(MouseButton::Left),
        (head.x + 3, head.y),
    );
    let text = screen(&mut state);
    assert!(
        text.contains("Fix the parser") && text.contains("2h"),
        "{text}"
    );

    let (row, _) = state.hits.closed_agents[0];
    let outcome = mouse(
        &mut state,
        MouseEventKind::Down(MouseButton::Left),
        (row.x + 3, row.y),
    );
    let [(request_id, Method::AgentReopen(params))] = &requests(&outcome)[..] else {
        panic!("expected agent.reopen, got {:?}", outcome.actions);
    };
    assert_eq!(params.workspace_id.as_deref(), Some("ws_1"));
    assert_eq!(params.argv, ["claude", "--resume", "5b1c"]);
    assert_eq!(params.label.as_deref(), Some("Fix the parser"));
    state.handle_endpoint_result(
        "boot-1",
        request_id,
        Ok(crate::api::schema::ResponseResult::Ok {}),
    );
    assert!(state.folders.closed.is_empty());
}

#[test]
fn undo_steps_back_layout_changes_one_at_a_time() {
    let mut state = state_with(vec![claude(1, AgentStatus::Idle, &[])]);
    let mut outcome = ClientShellInput::default();
    state.folders.file_space("ws_1", Some("A"));
    state.persist_chrome_preferences(&mut outcome);
    state.folders.file_space("ws_1", Some("B"));
    state.persist_chrome_preferences(&mut outcome);
    // Folding is not a layout change.
    state
        .folders
        .toggle_collapsed(super::folders::FolderSection::Spaces, "B");
    state.persist_chrome_preferences(&mut outcome);

    state.undo_layout(&mut outcome);
    assert_eq!(state.folders.space_folder("ws_1"), Some("A"));
    assert!(state
        .folders
        .collapsed(super::folders::FolderSection::Spaces)
        .contains("B"));
    state.undo_layout(&mut outcome);
    assert_eq!(state.folders.space_folder("ws_1"), None);
    assert!(state.layout_undo.is_empty());
}

#[test]
fn resting_on_an_agent_row_shows_its_card() {
    let excerpt = "Два варианта.\n\nРекомендация: A. Что выбираешь?";
    let limit = in_an_hour();
    let mut state = state_with(vec![claude(
        1,
        AgentStatus::Idle,
        &[
            (insight::QUESTION_TOKEN, "1"),
            (insight::EXCERPT_TOKEN, excerpt),
            (insight::CONTEXT_TOKEN, "212000"),
            (insight::MODEL_TOKEN, "claude-opus-5-5"),
            (insight::LOGIN_TOKEN, "claude"),
            (insight::LIMIT_TOKEN, &limit),
        ],
    )]);
    screen(&mut state);
    let at = agent_at(&state, "pane_1");
    mouse(&mut state, MouseEventKind::Moved, at);
    assert!(!screen(&mut state).contains("asks you"));
    assert!(state.tick_agent_hover(std::time::Instant::now() + std::time::Duration::from_secs(1)));
    let text = screen(&mut state);
    for expected in [
        "claude · opus 5.5 · ctx 212k · 5h 91%",
        "⏸ limit until",
        "? asks you",
        "Рекомендация: A. Что выбираешь?",
    ] {
        assert!(text.contains(expected), "{expected} in\n{text}");
    }
    // A key or moving off the row hides it.
    mouse(&mut state, MouseEventKind::Moved, (at.0, at.1 + 10));
    assert!(!screen(&mut state).contains("asks you"));
}

#[test]
fn a_claude_row_names_the_login_it_runs_under() {
    let mut renamed = claude(
        3,
        AgentStatus::Idle,
        &[(insight::LOGIN_TOKEN, "claude-per")],
    );
    renamed.display_agent = Some("reviewer".into());
    let mut state = state_with(vec![
        claude(1, AgentStatus::Idle, &[(insight::LOGIN_TOKEN, "claude-cc")]),
        claude(2, AgentStatus::Idle, &[]),
        renamed,
    ]);
    let text = screen(&mut state);
    let row_text = |pane_id: &str| {
        let (rect, _) = state
            .hits
            .agents
            .iter()
            .find(|(_, candidate)| candidate == pane_id)
            .expect("agent row");
        text.lines()
            .skip(usize::from(rect.y))
            .take(usize::from(rect.height))
            .map(|line| {
                line.chars()
                    .skip(usize::from(rect.x))
                    .take(usize::from(rect.width))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let cc = row_text("pane_1");
    assert!(cc.contains("claude-cc"), "{cc}");
    // Without a login known it stays "claude"; a name given by hand stays too.
    let plain = row_text("pane_2");
    assert!(
        plain.contains("claude") && !plain.contains("claude-"),
        "{plain}"
    );
    let named = row_text("pane_3");
    assert!(
        named.contains("reviewer") && !named.contains("claude-per"),
        "{named}"
    );
}

#[test]
fn a_second_right_click_opens_the_menu_again() {
    let mut state = state_with(vec![
        claude(1, AgentStatus::Idle, &[]),
        claude(2, AgentStatus::Idle, &[]),
    ]);
    let menu_of = |state: &ClientShellState| match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Agent { pane_id, .. },
            ..
        })) => Some(pane_id.clone()),
        _ => None,
    };
    screen(&mut state);
    let first = agent_at(&state, "pane_1");
    let second = agent_at(&state, "pane_2");
    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), first);
    assert_eq!(menu_of(&state).as_deref(), Some("pane_1"));
    // The menu opened at the pointer: the same spot again lands on it.
    screen(&mut state);
    mouse(&mut state, MouseEventKind::Up(MouseButton::Right), first);
    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), first);
    assert_eq!(menu_of(&state).as_deref(), Some("pane_1"));
    // Another row, even under the open menu, gets its own.
    screen(&mut state);
    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), second);
    assert_eq!(menu_of(&state).as_deref(), Some("pane_2"));
    // Once the menu is closed, a right click opens it as before.
    mouse(&mut state, MouseEventKind::Down(MouseButton::Left), (0, 0));
    screen(&mut state);
    assert_eq!(menu_of(&state), None);
    mouse(&mut state, MouseEventKind::Down(MouseButton::Right), first);
    assert_eq!(menu_of(&state).as_deref(), Some("pane_1"));
}

#[test]
fn the_card_title_skips_the_shell_title_once_the_tab_has_a_name() {
    let mut agent = claude(1, AgentStatus::Idle, &[]);
    agent.title = None;
    agent.terminal_title_stripped = Some("user@host: ~".into());
    let mut projected = snapshot();
    projected.agents = vec![agent];
    projected.tabs[0].label = "daily skill".into();
    projected.tabs[0].custom_label = true;
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    screen(&mut state);
    let at = agent_at(&state, "pane_1");
    mouse(&mut state, MouseEventKind::Moved, at);
    state.tick_agent_hover(std::time::Instant::now() + std::time::Duration::from_secs(1));
    let text = screen(&mut state);
    assert!(text.contains("client-shell · daily skill"), "{text}");
    assert!(!text.contains("user@host"), "{text}");
}

#[test]
fn closed_agents_merge_like_the_rest_of_the_layout() {
    use super::folders::{ClosedAgent, SidebarFolders};

    let closed = |title: &str| ClosedAgent {
        title: title.into(),
        workspace_id: "ws_1".into(),
        cwd: "/repo".into(),
        argv: vec!["claude".into()],
        closed_at: 1,
        folder: None,
    };
    let mut base = SidebarFolders::default();
    base.closed.insert("a".into(), closed("a"));
    base.closed_folders.insert("a".into(), "Ops".into());
    let mut ours = base.clone();
    ours.closed.remove("a");
    ours.closed_folders.remove("a");
    let mut theirs = base.clone();
    theirs.closed.insert("b".into(), closed("b"));
    theirs.closed_folders.insert("b".into(), "Dev".into());
    let merged = SidebarFolders::merged(&base, ours, theirs);
    assert_eq!(merged.closed.keys().collect::<Vec<_>>(), ["b"]);
    assert_eq!(merged.closed_folders.keys().collect::<Vec<_>>(), ["b"]);
}

/// A client whose server keeps the closed agents, at list revision `revision`.
fn server_keeping_closed(agents: Vec<ClientShellAgent>, revision: &str) -> ClientShellState {
    let mut state = state_with(agents);
    state.set_endpoint_methods(Some(
        [
            "pane.focus",
            "pane.agent.act",
            "agent.sweep",
            "agent.reopen",
            "agent.closed.list",
            "agent.closed.forget",
            "agent.closed.add",
        ]
        .map(str::to_owned)
        .to_vec(),
    ));
    set_closed_revision(&mut state, revision);
    state
}

fn set_closed_revision(state: &mut ClientShellState, revision: &str) {
    let mut projected = state.snapshot.as_deref().cloned().expect("snapshot");
    projected.workspaces[0].tokens = vec![token(crate::closed_agents::REVISION_TOKEN, revision)];
    state.set_snapshot(Box::new(projected));
}

fn closed_info(session: &str, title: &str, ago: u64) -> crate::api::schema::ClosedAgentInfo {
    crate::api::schema::ClosedAgentInfo {
        pane_id: "pane_9".into(),
        workspace_id: "ws_1".into(),
        title: title.into(),
        cwd: "/repo".into(),
        argv: vec!["claude-cc".into(), "--resume".into(), session.into()],
        closed_at: crate::pane_todo::unix_now() - ago,
    }
}

fn tick(state: &mut ClientShellState) -> Vec<(String, Method)> {
    let mut outcome = ClientShellInput::default();
    state.tick_closed_agents(&mut outcome);
    requests(&outcome)
}

fn answer_closed(
    state: &mut ClientShellState,
    request_id: &str,
    agents: Vec<crate::api::schema::ClosedAgentInfo>,
) {
    state.handle_endpoint_result(
        "boot-1",
        request_id,
        Ok(crate::api::schema::ResponseResult::ClosedAgents { agents }),
    );
}

fn open_closed_group(state: &mut ClientShellState) {
    screen(state);
    let (head, _) = *state
        .hits
        .agent_groups
        .iter()
        .find(|(_, head)| head.label() == "closed")
        .expect("closed head");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        mouse(state, kind, (head.x + 3, head.y));
    }
}

#[test]
fn the_closed_group_shows_the_servers_list_read_again_when_it_changes() {
    let mut state = server_keeping_closed(vec![claude(1, AgentStatus::Idle, &[])], "1");
    let [(request_id, Method::AgentClosedList(_))] = &tick(&mut state)[..] else {
        panic!("expected agent.closed.list");
    };
    answer_closed(
        &mut state,
        request_id,
        vec![
            closed_info("b", "Newer agent", 60),
            closed_info("a", "Older agent", 7200),
        ],
    );
    assert!(
        tick(&mut state).is_empty(),
        "the same revision is read once"
    );

    let text = screen(&mut state);
    assert!(text.contains("▸ × closed 2"), "{text}");
    open_closed_group(&mut state);
    let text = screen(&mut state);
    let newer = text.find("Newer agent").expect("newer row");
    let older = text.find("Older agent").expect("older row");
    assert!(newer < older, "{text}");

    set_closed_revision(&mut state, "2");
    assert!(matches!(
        &tick(&mut state)[..],
        [(_, Method::AgentClosedList(_))]
    ));
}

#[test]
fn a_closed_agent_reopens_by_its_key_and_is_forgotten_on_the_server() {
    let mut state = server_keeping_closed(vec![claude(1, AgentStatus::Idle, &[])], "1");
    let (request_id, _) = tick(&mut state).remove(0);
    answer_closed(
        &mut state,
        &request_id,
        vec![
            closed_info("5b1c", "Fix the parser", 60),
            closed_info("77aa", "Write the docs", 120),
        ],
    );
    open_closed_group(&mut state);
    screen(&mut state);

    let (row, key) = state.hits.closed_agents[0].clone();
    assert_eq!(key, "5b1c");
    let outcome = mouse(
        &mut state,
        MouseEventKind::Down(MouseButton::Left),
        (row.x + 3, row.y),
    );
    let [(request_id, Method::AgentReopen(params))] = &requests(&outcome)[..] else {
        panic!("expected agent.reopen, got {:?}", outcome.actions);
    };
    assert_eq!(params.key.as_deref(), Some("5b1c"));
    assert_eq!(params.login, None);
    assert_eq!(params.workspace_id.as_deref(), Some("ws_1"));
    assert_eq!(params.label.as_deref(), Some("Fix the parser"));
    state.handle_endpoint_result(
        "boot-1",
        request_id,
        Ok(crate::api::schema::ResponseResult::Ok {}),
    );
    assert_eq!(state.closed_agents.agents.len(), 1);

    screen(&mut state);
    let (row, _) = state.hits.closed_agents[0];
    mouse(
        &mut state,
        MouseEventKind::Down(MouseButton::Right),
        (row.x + 3, row.y),
    );
    let outcome = choose(&mut state, ClientContextMenuAction::Forget);
    let [(_, Method::AgentClosedForget(params))] = &requests(&outcome)[..] else {
        panic!("expected agent.closed.forget, got {:?}", outcome.actions);
    };
    assert_eq!(params.key.as_deref(), Some("77aa"));
    assert!(!params.all);
    assert!(state.closed_agents.agents.is_empty());
    assert!(!screen(&mut state).contains("closed"));
}

#[test]
fn closed_agents_the_layout_file_kept_move_to_the_server_once() {
    use super::folders::ClosedAgent;

    let mut state = server_keeping_closed(Vec::new(), "1");
    state.folders.create("Ops");
    state.folders.closed.insert(
        "old".into(),
        ClosedAgent {
            title: "Kept by an older build".into(),
            workspace_id: "ws_1".into(),
            cwd: "/repo".into(),
            argv: vec!["claude".into(), "--resume".into(), "old".into()],
            closed_at: 100,
            folder: Some("Ops".into()),
        },
    );
    let sent = tick(&mut state);
    let [(list_id, Method::AgentClosedList(_)), (add_id, Method::AgentClosedAdd(params))] =
        &sent[..]
    else {
        panic!("expected a list read and an add, got {sent:?}");
    };
    assert_eq!(params.agents.len(), 1);
    assert_eq!(params.agents[0].argv, ["claude", "--resume", "old"]);
    assert_eq!(params.agents[0].closed_at, 100);
    assert!(tick(&mut state).is_empty(), "one hand-over at a time");

    let mut moved = closed_info("old", "Kept by an older build", 0);
    moved.closed_at = 100;
    answer_closed(&mut state, list_id, Vec::new());
    answer_closed(&mut state, add_id, vec![moved]);
    assert!(state.folders.closed.is_empty());
    assert_eq!(
        state.folders.closed_folders.get("old").map(String::as_str),
        Some("Ops")
    );
    assert!(tick(&mut state).is_empty());
    let text = screen(&mut state);
    assert!(text.contains("▸ × closed 1"), "{text}");
}

#[test]
fn a_server_refusing_the_layout_files_closed_agents_leaves_them_shown() {
    use super::folders::ClosedAgent;

    let mut state = server_keeping_closed(Vec::new(), "1");
    state.folders.closed.insert(
        "old".into(),
        ClosedAgent {
            title: "Kept by an older build".into(),
            workspace_id: "ws_1".into(),
            cwd: "/repo".into(),
            argv: vec!["claude".into(), "--resume".into(), "old".into()],
            closed_at: 100,
            folder: None,
        },
    );
    let sent = tick(&mut state);
    let (add_id, _) = sent
        .iter()
        .find(|(_, method)| matches!(method, Method::AgentClosedAdd(_)))
        .expect("an add");
    state.handle_endpoint_result(
        "boot-1",
        add_id,
        Err(ClientShellEndpointError {
            code: Some("internal".into()),
            message: "refused".into(),
        }),
    );
    assert!(tick(&mut state).is_empty(), "not asked again");
    assert!(state.folders.closed.contains_key("old"));
    let text = screen(&mut state);
    assert!(text.contains("▸ × closed 1"), "{text}");
}

#[test]
fn an_agent_closed_with_its_space_stays_in_the_folder_it_sat_in() {
    let resume = r#"["claude-cc","--resume","5b1c"]"#;
    let mut agent = claude(
        1,
        AgentStatus::Idle,
        &[(crate::agent_insight::RESUME_TOKEN, resume)],
    );
    agent.pane_id = "ws_2:p1".into();
    agent.workspace_id = "ws_2".into();
    let mut state = server_keeping_closed(vec![agent], "1");
    let mut projected = state.snapshot.as_deref().cloned().expect("snapshot");
    let mut second = projected.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    projected.workspaces.push(second);
    state.set_snapshot(Box::new(projected));
    let (request_id, _) = tick(&mut state).remove(0);
    answer_closed(&mut state, &request_id, Vec::new());
    state.folders.create("Ops");
    state.folders.file_agent("ws_2:p1", "ws_2", Some("Ops"));

    let mut projected = state.snapshot.as_deref().cloned().expect("snapshot");
    projected.agents.clear();
    projected.workspaces.truncate(1);
    projected.workspaces[0].tokens = vec![token(crate::closed_agents::REVISION_TOKEN, "2")];
    state.set_snapshot(Box::new(projected));
    assert_eq!(state.folders.agent_folder("ws_2:p1", "ws_2"), None);

    let (request_id, _) = tick(&mut state).remove(0);
    let mut gone = closed_info("5b1c", "Fix the parser", 5);
    gone.pane_id = "ws_2:p1".into();
    gone.workspace_id = "ws_2".into();
    answer_closed(&mut state, &request_id, vec![gone]);
    assert_eq!(
        state.folders.closed_folders.get("5b1c").map(String::as_str),
        Some("Ops")
    );
}

#[test]
fn undo_leaves_the_closed_agents_alone() {
    use super::folders::ClosedAgent;

    let mut state = state_with(vec![claude(1, AgentStatus::Idle, &[])]);
    let mut outcome = ClientShellInput::default();
    state.folders.file_space("ws_1", Some("A"));
    state.persist_chrome_preferences(&mut outcome);
    state.folders.closed.insert(
        "a".into(),
        ClosedAgent {
            title: "a".into(),
            workspace_id: "ws_1".into(),
            cwd: "/repo".into(),
            argv: vec!["claude".into(), "--resume".into(), "a".into()],
            closed_at: 1,
            folder: None,
        },
    );
    state.persist_chrome_preferences(&mut outcome);

    state.undo_layout(&mut outcome);
    assert_eq!(state.folders.space_folder("ws_1"), None);
    assert!(state.folders.closed.contains_key("a"));
}
