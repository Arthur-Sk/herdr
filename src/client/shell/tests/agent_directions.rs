use super::*;
use crate::config::AgentPanelSortConfig;

pub(super) const SIZE: (u16, u16) = (110, 40);

pub(super) fn labelled(
    workspace_id: &str,
    status: AgentStatus,
    labels: &[(&str, &str)],
) -> crate::protocol::ClientShellAgent {
    crate::protocol::ClientShellAgent {
        pane_id: format!("{workspace_id}:p1"),
        workspace_id: workspace_id.into(),
        tab_id: format!("{workspace_id}:t1"),
        name: Some("claude".into()),
        display_agent: None,
        agent: Some("claude".into()),
        title: Some(format!("work in {workspace_id}")),
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: status,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: labels
            .iter()
            .map(|(key, value)| (format!("herdr.label.{key}"), (*value).to_owned()))
            .collect(),
        focused: false,
    }
}

/// One space with one tab and pane per agent.
pub(super) fn state_with(
    agents: Vec<crate::protocol::ClientShellAgent>,
    config: ClientShellConfig,
) -> ClientShellState {
    let mut projected = snapshot();
    let ids = agents
        .iter()
        .map(|agent| agent.workspace_id.clone())
        .collect::<Vec<_>>();
    projected.focused_workspace_id = ids.first().cloned();
    projected.focused_tab_id = ids.first().map(|id| format!("{id}:t1"));
    projected.focused_pane_id = ids.first().map(|id| format!("{id}:p1"));
    projected.workspaces = ids
        .iter()
        .enumerate()
        .map(|(index, id)| ClientShellWorkspace {
            workspace_id: id.clone(),
            active_tab_id: format!("{id}:t1"),
            new_workspace_cwd: "/repo".into(),
            number: index + 1,
            label: format!("space-{id}"),
            custom_label: true,
            branch: None,
            git_ahead_behind: None,
            tokens: Vec::new(),
            worktree: None,
            focused: index == 0,
            agent_status: AgentStatus::Idle,
        })
        .collect();
    projected.tabs = ids
        .iter()
        .enumerate()
        .map(|(index, id)| ClientShellTab {
            tab_id: format!("{id}:t1"),
            workspace_id: id.clone(),
            number: 1,
            label: format!("tab-{id}"),
            custom_label: true,
            zoomed: false,
            focused: index == 0,
            agent_status: AgentStatus::Idle,
        })
        .collect();
    projected.panes = ids
        .iter()
        .enumerate()
        .map(|(index, id)| ClientShellPane {
            pane_id: format!("{id}:p1"),
            workspace_id: id.clone(),
            tab_id: format!("{id}:t1"),
            label: None,
            cwd: Some("/repo".into()),
            foreground_cwd: Some("/repo".into()),
            focused: index == 0,
            right_click_passthrough: false,
        })
        .collect();
    projected.agents = agents;
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(projected));
    let mut pane_surface = surface();
    pane_surface.panes[0].pane_id = format!("{}:p1", ids[0]);
    state.set_pane_surface(pane_surface);
    state.set_endpoint_methods(Some(vec!["pane.focus".to_owned()]));
    state
}

fn directions_config() -> ClientShellConfig {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.agent_panel_sort = AgentPanelSortConfig::Directions;
    config
}

/// The directions view with the agents panel above the spaces.
fn directions_state() -> ClientShellState {
    let mut config = directions_config();
    config.agents_above_spaces = true;
    state_with(direction_agents(), config)
}

fn direction_agents() -> Vec<crate::protocol::ClientShellAgent> {
    vec![
        labelled(
            "w1",
            AgentStatus::Working,
            &[("group", "thex"), ("name", "coder")],
        ),
        labelled(
            "w2",
            AgentStatus::Idle,
            &[
                ("group", "thex"),
                ("name", "thex-head"),
                ("role", "lead"),
                ("lead", "1"),
            ],
        ),
        labelled(
            "w3",
            AgentStatus::Blocked,
            &[("group", "ops/daily"), ("name", "daily")],
        ),
        labelled(
            "w4",
            AgentStatus::Idle,
            &[
                ("group", "ops"),
                ("name", "Head"),
                ("role", "head"),
                ("pin", "1"),
            ],
        ),
        labelled("w5", AgentStatus::Idle, &[]),
    ]
}

/// The sidebar's lines, right ends trimmed.
pub(super) fn sidebar_lines(state: &mut ClientShellState) -> Vec<String> {
    let frame = state.compose(SIZE.0, SIZE.1).expect("sidebar frame");
    let width = state.sidebar_width as usize;
    frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .take(width.saturating_sub(1))
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

pub(super) fn line_of(lines: &[String], text: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(text))
        .unwrap_or_else(|| panic!("{text:?} in\n{}", lines.join("\n")))
}

pub(super) fn shown_agents(state: &ClientShellState) -> Vec<String> {
    state
        .hits
        .agents
        .iter()
        .map(|(_, pane_id)| pane_id.clone())
        .collect()
}

pub(super) fn click(state: &mut ClientShellState, rect: Rect) {
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind,
            column: rect.x + 1,
            row: rect.y,
            modifiers: KeyModifiers::empty(),
        })]);
    }
}

#[test]
fn the_head_stands_at_the_bottom_of_the_sidebar_below_the_agents_and_spaces() {
    let mut state = directions_state();
    let lines = sidebar_lines(&mut state);
    let frame = state.compose(SIZE.0, SIZE.1).expect("sidebar frame");
    let text = lines.join("\n");
    let last = lines.len() - 1;

    // The head on the sidebar's last line, its name bold in the accent colour
    // and no role, a rule above it.
    assert!(
        lines[last].contains("Head") && !lines[last].contains("head"),
        "{text}"
    );
    let name = &frame.cells[last * frame.width as usize + column_of(&lines[last], "Head")];
    assert_eq!(
        name.fg,
        crate::protocol::color_to_u32(state.config.palette.accent)
    );
    assert_ne!(name.modifier & ratatui::style::Modifier::BOLD.bits(), 0);
    assert!(is_rule(&lines[last - 1]), "{text}");

    assert!(lines[0].starts_with(" agents"), "{text}");
    assert!(lines[0].ends_with("directions"), "{text}");
    assert!(lines[0].contains("1 wait"), "{text}");

    let ops = line_of(&lines, "▾ ops");
    let daily = line_of(&lines, "▾ daily");
    let thex = line_of(&lines, "▾ thex");
    let unlabeled = line_of(&lines, "▾ unlabeled");
    let spaces = line_of(&lines, "▾ spaces");
    assert!(
        0 < ops && ops < daily && daily < thex && thex < unlabeled && unlabeled < spaces,
        "{text}"
    );
    assert!(lines[spaces - 1].starts_with('─'), "{text}");
    // The spaces' footer stands right above the section's rule.
    assert!(lines[last - 2].starts_with(" new"), "{text}");
    assert_eq!(state.hits.sidebar_sections.bottom() as usize, last - 1);
    assert_eq!(state.hits.sidebar_section_divider.y as usize, spaces - 1);
    assert!(
        lines[line_of(&lines, "thex-head")].contains("· lead"),
        "{text}"
    );
    assert!(
        lines[line_of(&lines, "thex-head") + 1].contains("tab-w2"),
        "{text}"
    );

    // The head leaves its group; in thex the working agent comes before the
    // idle lead.
    assert_eq!(
        lines.iter().filter(|line| line.contains("Head")).count(),
        1,
        "{text}"
    );
    assert_eq!(
        shown_agents(&state),
        ["w4:p1", "w3:p1", "w1:p1", "w2:p1", "w5:p1"]
    );
    let snapshot = state.snapshot.clone().unwrap();
    assert_eq!(
        state.sidebar_agent_order(&snapshot),
        ["w4:p1", "w3:p1", "w1:p1", "w2:p1", "w5:p1"]
    );
}
#[test]
fn a_click_on_a_group_head_folds_it() {
    let mut state = directions_state();
    sidebar_lines(&mut state);
    let (rect, _) = state
        .hits
        .direction_groups
        .iter()
        .find(|(_, key)| key == "group:thex")
        .cloned()
        .expect("thex head");
    click(&mut state, rect);
    assert!(state.folders.collapsed_groups.contains("group:thex"));
    let lines = sidebar_lines(&mut state);
    assert!(
        lines[line_of(&lines, "▸ thex")].contains('●'),
        "{}",
        lines.join("\n")
    );
    assert_eq!(shown_agents(&state), ["w4:p1", "w3:p1", "w5:p1"]);
}

#[test]
fn the_view_toggle_reaches_the_label_views_once_agents_carry_labels() {
    let config = || ClientShellConfig::from_config(&Config::default());
    let mut state = state_with(
        vec![
            labelled("w1", AgentStatus::Idle, &[]),
            labelled("w2", AgentStatus::Idle, &[]),
        ],
        config(),
    );
    let mut views = Vec::new();
    for _ in 0..2 {
        sidebar_lines(&mut state);
        let target = state.hits.agent_sort_toggle;
        click(&mut state, target);
        views.push(state.config.agent_panel_sort);
    }
    assert_eq!(
        views,
        [AgentPanelSortConfig::Priority, AgentPanelSortConfig::Spaces]
    );

    let mut state = state_with(
        vec![
            labelled("w1", AgentStatus::Idle, &[("group", "thex")]),
            labelled("w2", AgentStatus::Idle, &[("layer", "back")]),
        ],
        config(),
    );
    let mut views = Vec::new();
    for _ in 0..4 {
        sidebar_lines(&mut state);
        let target = state.hits.agent_sort_toggle;
        click(&mut state, target);
        views.push(state.config.agent_panel_sort);
    }
    assert_eq!(
        views,
        [
            AgentPanelSortConfig::Priority,
            AgentPanelSortConfig::Directions,
            AgentPanelSortConfig::Layers,
            AgentPanelSortConfig::Spaces,
        ]
    );
}

#[test]
fn label_views_and_folded_spaces_survive_a_restart_and_an_older_build() {
    let path = std::env::temp_dir().join(format!(
        "herdr-agent-directions-layout-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let config = || {
        let mut config =
            ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
        config.agents_above_spaces = true;
        config
    };
    let mut state = state_with(
        vec![
            labelled("w1", AgentStatus::Idle, &[("group", "thex")]),
            labelled("w2", AgentStatus::Idle, &[]),
        ],
        config(),
    );
    for _ in 0..2 {
        sidebar_lines(&mut state);
        let target = state.hits.agent_sort_toggle;
        click(&mut state, target);
    }
    assert_eq!(
        state.config.agent_panel_sort,
        AgentPanelSortConfig::Directions
    );
    sidebar_lines(&mut state);
    let target = state.hits.spaces_fold_toggle;
    click(&mut state, target);
    assert!(state.spaces_collapsed);
    let lines = sidebar_lines(&mut state);
    assert!(state.hits.workspaces.is_empty(), "{}", lines.join("\n"));
    assert!(lines[line_of(&lines, "▸ spaces") + 1].contains("new"));

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["agent_panel_sort"], "priority");
    assert_eq!(raw["agent_panel_view"], "directions");
    assert_eq!(raw["spaces_collapsed"], true);

    let reloaded = ClientShellState::new(config());
    assert_eq!(
        reloaded.config.agent_panel_sort,
        AgentPanelSortConfig::Directions
    );
    assert!(reloaded.spaces_collapsed);

    // An older build that switched the view rewrote only the sort it knows.
    let mut raw = raw;
    raw["agent_panel_sort"] = "spaces".into();
    raw.as_object_mut().unwrap().remove("layout_format");
    std::fs::write(&path, raw.to_string()).unwrap();
    let reloaded = ClientShellState::new(config());
    assert_eq!(
        reloaded.config.agent_panel_sort,
        AgentPanelSortConfig::Spaces
    );
    crate::client::shell::preferences::remove_layout_files(&path);
}

#[test]
fn dragging_the_divider_below_the_agents_sizes_and_opens_the_spaces() {
    let mut state = directions_state();
    state.spaces_collapsed = true;
    sidebar_lines(&mut state);
    let divider = state.hits.sidebar_section_divider;
    let height = state.hits.sidebar_divider.height;
    let target = state.hits.sidebar_divider.y + height / 2;
    state.handle_raw_events(
        [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ]
        .into_iter()
        .zip([divider.y, target, target])
        .map(|(kind, row)| {
            RawInputEvent::Mouse(crossterm::event::MouseEvent {
                kind,
                column: divider.x + 2,
                row,
                modifiers: KeyModifiers::empty(),
            })
        })
        .collect(),
    );
    assert!(!state.spaces_collapsed);
    assert!(
        (state.sidebar_section_split - 0.5).abs() < 0.05,
        "{}",
        state.sidebar_section_split
    );
    sidebar_lines(&mut state);
    assert_eq!(state.hits.sidebar_section_divider.y, target);
}

#[test]
fn by_default_the_directions_view_keeps_the_spaces_on_top() {
    let mut state = state_with(direction_agents(), directions_config());
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");

    // The spaces first, the head below the agents at the bottom.
    assert!(lines[0].contains("spaces"), "{text}");
    assert!(lines[lines.len() - 1].contains("Head"), "{text}");
    assert!(is_rule(&lines[lines.len() - 2]), "{text}");
    assert!(!text.contains("▾ spaces"), "{text}");
    assert_eq!(state.hits.spaces_fold_toggle, Rect::default());
    let agents = lines
        .iter()
        .position(|line| line.starts_with(" agents") && line.ends_with("directions"))
        .unwrap_or_else(|| panic!("agents title in\n{text}"));
    assert!(line_of(&lines, "space-w1") < agents, "{text}");
    assert!(
        (state.hits.sidebar_section_divider.y as usize) < agents,
        "{text}"
    );
    // The view by labels itself is unchanged: the groups under the title.
    assert!(lines[agents + 2].contains("▾ ops"), "{text}");
}
#[test]
fn the_pinned_section_gives_each_login_with_a_live_agent_a_line_above_the_head() {
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let mut state = state_with(agents_with_logins(), config);
    let lines = sidebar_lines(&mut state);
    let frame = state.compose(SIZE.0, SIZE.1).expect("sidebar frame");
    let text = lines.join("\n");
    // The section's seven lines close the sidebar: a rule, the header, three
    // logins, a rule and the head.
    let top = lines.len() - 7;
    let header = top + 1;

    assert!(is_rule(&lines[top]), "{text}");
    assert!(lines[top - 1].starts_with(" new"), "{text}");
    assert_eq!(
        lines[header].split_whitespace().collect::<Vec<_>>(),
        ["5ч", "сброс", "нед"]
    );
    let logins = lines[header + 1..header + 4]
        .iter()
        .map(|line| line.split_whitespace().next().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(logins, ["claude", "cc", "cc-2"], "{text}");
    assert_eq!(
        column_of(&lines[header + 1], "35%") + 3,
        column_of(&lines[header], "5ч") + 2
    );
    assert_eq!(
        column_of(&lines[header + 1], "12%"),
        column_of(&lines[header], "нед")
    );
    assert_eq!(
        lines[header + 2].split_whitespace().collect::<Vec<_>>(),
        ["cc", "–", "–"]
    );
    assert!(!text.contains("per "), "{text}");
    assert!(is_rule(&lines[header + 4]), "{text}");
    assert!(lines[header + 5].contains("Head"), "{text}");
    assert_eq!(header + 5, lines.len() - 1);
    assert!(lines[0].starts_with(" agents"), "{text}");

    let palette = &state.config.palette;
    let color_of = |row: usize, needle: &str| {
        frame.cells[row * frame.width as usize + column_of(&lines[row], needle)].fg
    };
    let packed = crate::protocol::color_to_u32;
    assert_eq!(color_of(header, "5ч"), packed(palette.overlay0));
    assert_eq!(color_of(header + 1, "35%"), packed(palette.text));
    assert_eq!(color_of(header + 3, "96%"), packed(palette.red));
    assert_eq!(color_of(header + 3, "81%"), packed(palette.peach));

    // Short of lines, the header goes before any login: in a sidebar 8 lines
    // high the section keeps the lower four, its rule and three logins.
    let frame = state.compose(SIZE.0, 8).expect("short frame");
    let line = |row: usize| {
        frame
            .cells
            .iter()
            .skip(row * frame.width as usize)
            .take(state.sidebar_width as usize - 1)
            .map(|cell| cell.symbol.as_str())
            .collect::<String>()
    };
    assert!(is_rule(&line(4)), "{:?}", line(4));
    assert!(line(5).starts_with(" claude"), "{:?}", line(5));
    assert!(line(7).trim_start().starts_with("cc-2"), "{:?}", line(7));
}

#[test]
fn the_codex_line_closes_the_logins_table() {
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let resets_at = crate::pane_todo::unix_now() + 3 * 86_400;
    let codex =
        format!(r#"{{"windows":[{{"percent":19,"minutes":10080,"resets_at":{resets_at}}}]}}"#);
    let mut agents = agents_with_logins();
    for agent in &mut agents {
        agent.tokens.push((
            crate::agent_insight::CODEX_LIMITS_TOKEN.to_owned(),
            codex.clone(),
        ));
    }
    let mut state = state_with(agents, config);
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");
    // A rule, the header, three logins, Codex, a rule and the head.
    let header = lines.len() - 7;

    assert!(is_rule(&lines[header - 1]), "{text}");
    assert_eq!(
        lines[header].split_whitespace().collect::<Vec<_>>(),
        ["5ч", "сброс", "нед"]
    );
    let codex_line = &lines[header + 4];
    assert_eq!(
        codex_line.split_whitespace().collect::<Vec<_>>(),
        ["codex", "19%"],
        "{text}"
    );
    assert_eq!(
        column_of(codex_line, "19%"),
        column_of(&lines[header + 1], "12%")
    );
    assert!(is_rule(&lines[header + 5]), "{text}");
    assert!(lines[header + 6].contains("Head"), "{text}");
}

fn agents_with_logins() -> Vec<crate::protocol::ClientShellAgent> {
    let resets_at = crate::pane_todo::unix_now() + 3_600;
    let logins = format!(
        r#"[{{"login":"claude-cc-2","agents":1,"five_hour_percent":96,"five_hour_resets_at":{resets_at},"week_percent":81}},{{"login":"claude","agents":2,"five_hour_percent":35,"five_hour_resets_at":{resets_at},"week_percent":12}},{{"login":"claude-per","agents":0,"five_hour_percent":50}},{{"login":"claude-cc","agents":1}}]"#
    );
    let mut agents = direction_agents();
    for agent in &mut agents {
        agent.tokens.push((
            crate::agent_insight::LOGINS_TOKEN.to_owned(),
            logins.clone(),
        ));
    }
    agents
}

pub(super) fn pin(agent: &mut crate::protocol::ClientShellAgent, order: u64) {
    agent
        .tokens
        .push((crate::agent_pin::PIN_TOKEN.to_owned(), order.to_string()));
}

pub(super) fn is_rule(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|c| c == '─')
}

/// The rule above two pins or more, which names their order.
pub(super) fn is_pins_rule(line: &str) -> bool {
    line.strip_suffix(" custom").is_some_and(is_rule)
}

fn column_of(line: &str, needle: &str) -> usize {
    line.find(needle)
        .map(|byte| line[..byte].chars().count())
        .unwrap_or_else(|| panic!("{needle:?} in {line:?}"))
}

pub(super) fn press(
    state: &mut ClientShellState,
    action: crate::input::KeybindAction,
) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    state.record_binding(crate::input::KeybindMatch::Action(action), &mut outcome);
    outcome
}

pub(super) fn requested(outcome: &ClientShellInput) -> Vec<crate::api::schema::Method> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => Some(request.method.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn focused_by(outcome: &ClientShellInput) -> Vec<String> {
    requested(outcome)
        .into_iter()
        .filter_map(|method| match method {
            crate::api::schema::Method::PaneFocus(target) => Some(target.pane_id),
            _ => None,
        })
        .collect()
}

pub(super) fn pin_set(outcome: &ClientShellInput) -> (String, bool, i32) {
    match &requested(outcome)[..] {
        [crate::api::schema::Method::AgentPinSet(params)] => {
            (params.target.clone(), params.pinned, params.move_by)
        }
        other => panic!("expected one agent.pin.set, got {other:?}"),
    }
}

pub(super) fn agent_rect(state: &ClientShellState, pane_id: &str) -> Rect {
    state
        .hits
        .agents
        .iter()
        .find(|(_, candidate)| candidate == pane_id)
        .map(|(rect, _)| *rect)
        .unwrap_or_else(|| panic!("{pane_id} row"))
}

pub(super) fn left_click(state: &mut ClientShellState, rect: Rect) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        let step =
            state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
                kind,
                column: rect.x + 2,
                row: rect.y,
                modifiers: KeyModifiers::empty(),
            })]);
        outcome.actions.extend(step.actions);
    }
    outcome
}

pub(super) fn menu_actions(state: &ClientShellState) -> Vec<ClientContextMenuAction> {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => {
            menu.items().iter().map(|item| item.action).collect()
        }
        _ => Vec::new(),
    }
}

pub(super) fn choose(
    state: &mut ClientShellState,
    action: ClientContextMenuAction,
) -> ClientShellInput {
    let index = menu_actions(state)
        .iter()
        .position(|candidate| *candidate == action)
        .unwrap_or_else(|| panic!("{action:?} in {:?}", menu_actions(state)));
    state.compose(SIZE.0, SIZE.1).expect("context menu frame");
    let row = state.hits.context_menu_rows[index].0;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row.x + 1,
        row: row.y,
        modifiers: KeyModifiers::empty(),
    })])
}

#[test]
fn pinned_agents_stand_under_the_head_in_their_order_and_leave_the_list_in_every_view() {
    for view in [
        AgentPanelSortConfig::Spaces,
        AgentPanelSortConfig::Priority,
        AgentPanelSortConfig::Directions,
        AgentPanelSortConfig::Layers,
    ] {
        let mut agents = direction_agents();
        pin(&mut agents[4], 1);
        pin(&mut agents[0], 2);
        let mut config = ClientShellConfig::from_config(&Config::default());
        config.agent_panel_sort = view;
        let mut state = state_with(agents, config);
        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");

        let top = lines.len() - 5;
        assert!(lines[0].contains("spaces"), "{view:?}\n{text}");
        assert!(is_rule(&lines[top]), "{view:?}\n{text}");
        assert!(lines[top + 1].contains("Head"), "{view:?}\n{text}");
        assert!(is_pins_rule(&lines[top + 2]), "{view:?}\n{text}");
        assert!(lines[top + 3].contains("claude"), "{view:?}\n{text}");
        assert!(lines[top + 4].contains("coder"), "{view:?}\n{text}");
        assert_eq!(
            state.hits.sidebar_sections.bottom() as usize,
            top,
            "{view:?}\n{text}"
        );

        let shown = shown_agents(&state);
        assert_eq!(shown[..3], ["w4:p1", "w5:p1", "w1:p1"], "{view:?}\n{text}");
        for pane_id in ["w4:p1", "w5:p1", "w1:p1"] {
            assert_eq!(
                shown.iter().filter(|shown| *shown == pane_id).count(),
                1,
                "{pane_id} in {view:?}\n{text}"
            );
        }
        let snapshot = state.snapshot.clone().unwrap();
        let order = state.sidebar_agent_order(&snapshot);
        assert_eq!(order[..3], ["w4:p1", "w5:p1", "w1:p1"], "{view:?}");
        let mut sorted = order.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 5, "{view:?}: {order:?}");
    }
}

#[test]
fn the_pinned_section_shows_only_the_parts_it_has() {
    let config = || ClientShellConfig::from_config(&Config::default());
    let mut agents = vec![
        labelled("w1", AgentStatus::Idle, &[]),
        labelled("w2", AgentStatus::Working, &[("name", "coder")]),
    ];
    pin(&mut agents[1], 1);
    let mut state = state_with(agents, config());
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");
    let last = lines.len() - 1;
    assert!(lines[last].contains("coder"), "{text}");
    assert!(is_rule(&lines[last - 1]), "{text}");
    assert!(lines[0].contains("spaces"), "{text}");
    assert_eq!(state.hits.sidebar_sections.bottom() as usize, last - 1);

    let mut state = state_with(vec![labelled("w1", AgentStatus::Idle, &[])], config());
    let lines = sidebar_lines(&mut state);
    assert!(lines[0].contains("spaces"), "{}", lines.join("\n"));
    assert_eq!(state.hits.sidebar_sections.bottom() as usize, lines.len());
}

#[test]
fn clicks_and_agent_keys_reach_the_agents_in_the_pinned_section() {
    let mut agents = direction_agents();
    pin(&mut agents[4], 1);
    let mut state = state_with(agents, directions_config());
    sidebar_lines(&mut state);

    let pinned = agent_rect(&state, "w5:p1");
    assert_eq!(pinned.y, SIZE.1 - 1);
    let outcome = left_click(&mut state, pinned);
    assert_eq!(focused_by(&outcome), ["w5:p1"]);

    let outcome = press(&mut state, crate::input::KeybindAction::FocusAgent(0));
    assert_eq!(focused_by(&outcome), ["w4:p1"]);
    let outcome = press(&mut state, crate::input::KeybindAction::FocusAgent(1));
    assert_eq!(focused_by(&outcome), ["w5:p1"]);
    // From the focused w1, inside thex, "previous" walks up the list and
    // "next" past its end wraps round to the head.
    let outcome = press(&mut state, crate::input::KeybindAction::PreviousAgent);
    assert_eq!(focused_by(&outcome), ["w3:p1"]);
    let mut snapshot = state.snapshot.clone().unwrap();
    snapshot.focused_pane_id = Some("w2:p1".into());
    state.set_snapshot(snapshot);
    let outcome = press(&mut state, crate::input::KeybindAction::NextAgent);
    assert_eq!(focused_by(&outcome), ["w4:p1"]);
}

#[test]
fn the_pin_key_pins_the_focused_agent_and_unpins_a_pinned_one() {
    let mut state = state_with(direction_agents(), directions_config());
    state.set_endpoint_methods(Some(vec![
        "pane.focus".to_owned(),
        "agent.pin.set".to_owned(),
    ]));
    let outcome = press(&mut state, crate::input::KeybindAction::ToggleAgentPin);
    assert_eq!(pin_set(&outcome), ("w1:p1".to_owned(), true, 0));

    let mut snapshot = state.snapshot.clone().unwrap();
    pin(&mut snapshot.agents[0], 1);
    state.set_snapshot(snapshot);
    let outcome = press(&mut state, crate::input::KeybindAction::ToggleAgentPin);
    assert_eq!(pin_set(&outcome), ("w1:p1".to_owned(), false, 0));

    let keys = crate::config::Config::default().keys;
    assert_eq!(
        keys.toggle_agent_pin,
        crate::config::BindingConfig::one("prefix+shift+a")
    );
}

#[test]
fn an_agent_row_menu_pins_unpins_and_moves_pins() {
    let mut agents = direction_agents();
    pin(&mut agents[4], 1);
    pin(&mut agents[0], 2);
    pin(&mut agents[2], 3);
    let mut state = state_with(agents, directions_config());
    state.set_endpoint_methods(Some(vec![
        "pane.focus".to_owned(),
        "pane.todo.set".to_owned(),
        "agent.pin.set".to_owned(),
    ]));
    sidebar_lines(&mut state);
    let menu_of = |state: &mut ClientShellState, pane_id: &str| {
        state.overlay = None;
        sidebar_lines(state);
        let rect = agent_rect(state, pane_id);
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: rect.x + 2,
            row: rect.y,
            modifiers: KeyModifiers::empty(),
        })]);
        menu_actions(state)
    };
    use ClientContextMenuAction as Action;

    let middle = menu_of(&mut state, "w1:p1");
    assert!(
        [Action::Unpin, Action::MovePinUp, Action::MovePinDown]
            .iter()
            .all(|action| middle.contains(action)),
        "{middle:?}"
    );
    assert!(!middle.contains(&Action::Pin), "{middle:?}");
    assert_eq!(
        pin_set(&choose(&mut state, Action::MovePinUp)),
        ("w1:p1".to_owned(), true, -1)
    );

    let first = menu_of(&mut state, "w5:p1");
    assert!(
        first.contains(&Action::MovePinDown) && !first.contains(&Action::MovePinUp),
        "{first:?}"
    );
    assert_eq!(
        pin_set(&choose(&mut state, Action::Unpin)),
        ("w5:p1".to_owned(), false, 0)
    );

    let unpinned = menu_of(&mut state, "w2:p1");
    assert!(unpinned.contains(&Action::Pin), "{unpinned:?}");
    assert_eq!(
        pin_set(&choose(&mut state, Action::Pin)),
        ("w2:p1".to_owned(), true, 0)
    );
}

#[test]
fn agents_held_by_a_limit_count_apart_on_group_heads_and_the_title() {
    let mut agents = direction_agents();
    agents[0].agent_status = AgentStatus::Done;
    agents[0].tokens.push((
        crate::agent_insight::LIMIT_TOKEN.to_owned(),
        (crate::pane_todo::unix_now() + 3_600).to_string(),
    ));
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let mut state = state_with(agents, config);
    state.sidebar_width = 36;
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");

    let title = &lines[line_of(&lines, " agents")];
    assert!(title.contains("1 wait") && title.contains("1⏸"), "{text}");
    let thex = &lines[line_of(&lines, "▾ thex")];
    assert!(thex.contains("1⏸") && thex.contains("1○"), "{thex:?}");
    assert!(!thex.contains('●'), "{thex:?}");
}

#[test]
fn the_pinned_section_fits_sidebars_36_and_42_wide() {
    for width in [36u16, 42] {
        let mut agents = agents_with_logins();
        for (agent, login) in agents.iter_mut().zip([
            "claude",
            "claude-cc",
            "claude-cc-2",
            "claude-cc-2",
            "claude",
        ]) {
            agent.tokens.extend([
                (
                    crate::agent_insight::LOGIN_TOKEN.to_owned(),
                    login.to_owned(),
                ),
                (
                    crate::agent_insight::CONTEXT_TOKEN.to_owned(),
                    "308000".to_owned(),
                ),
            ]);
        }
        pin(&mut agents[1], 1);
        pin(&mut agents[0], 2);
        let mut config = directions_config();
        config.sidebar_max_width = width;
        let mut state = state_with(agents, config);
        state.sidebar_width = width;
        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");

        // Ten lines close the sidebar: a rule, the logins' table, a rule, the
        // head, a rule and the two pinned agents.
        let top = lines.len() - 10;
        assert!(lines[0].contains("spaces"), "{width}\n{text}");
        assert!(
            lines[top + 1].contains("5ч  сброс   нед"),
            "{width}\n{text}"
        );
        for (row, login) in [(2, "claude "), (3, "claude-cc "), (4, "claude-cc-2 ")] {
            assert!(
                lines[top + row].trim_start().starts_with(login),
                "{width}\n{text}"
            );
        }
        let rule = "─".repeat(usize::from(width) - 1);
        for row in [top, top + 5] {
            assert_eq!(lines[row], rule, "{width}\n{text}");
        }
        assert_eq!(
            lines[top + 7],
            format!("{} custom", &rule[.."─".len() * (usize::from(width) - 8)]),
            "{width}\n{text}"
        );
        assert!(lines[top + 6].contains("Head · claude"), "{width}\n{text}");
        assert!(
            lines[top + 8].contains("thex-head · claude-cc"),
            "{width}\n{text}"
        );
        assert!(lines[top + 9].contains("coder · claude"), "{width}\n{text}");
        for row in [top + 6, top + 8, top + 9] {
            assert!(lines[row].ends_with(" 308k"), "{width}\n{text}");
        }

        // The rules read as lines, in the colour of the rule above the agents.
        let frame = state.compose(SIZE.0, SIZE.1).expect("sidebar frame");
        let fg = |row: usize| frame.cells[row * frame.width as usize].fg;
        let divider = lines[..top]
            .iter()
            .position(|line| is_rule(line))
            .unwrap_or_else(|| panic!("a rule above the agents\n{text}"));
        assert!(lines[divider + 1].starts_with(" agents"), "{width}\n{text}");
        let line_color = crate::protocol::color_to_u32(state.config.palette.surface1);
        for row in [top, top + 5, top + 7, divider] {
            assert_eq!(fg(row), line_color, "{width}: row {row}\n{text}");
        }
    }
}
#[test]
fn a_pinned_section_row_shows_its_name_and_login_and_shortens_the_login_first() {
    let now = crate::pane_todo::unix_now();
    let agent = |id: &str, labels: &[(&str, &str)], login: &str, extra: &[(&str, String)]| {
        let mut agent = labelled(id, AgentStatus::Idle, labels);
        agent.tokens.extend(
            [
                (crate::agent_insight::LOGIN_TOKEN, login.to_owned()),
                (
                    crate::agent_insight::STOPPED_AT_TOKEN,
                    (now - 7200).to_string(),
                ),
            ]
            .into_iter()
            .chain(extra.iter().map(|(key, value)| (*key, value.clone())))
            .map(|(key, value)| (key.to_owned(), value)),
        );
        agent
    };
    let head = agent(
        "w1",
        &[
            ("group", "ops"),
            ("name", "Голова"),
            ("role", "head"),
            ("pin", "1"),
        ],
        "claude",
        &[(crate::agent_insight::CONTEXT_TOKEN, "324000".to_owned())],
    );
    let lifts = now + 60;
    let mut station = agent(
        "w2",
        &[
            ("group", "station"),
            ("name", "STATION·голова"),
            ("role", "direction-head"),
        ],
        "claude-cc-2",
        &[(crate::agent_insight::LIMIT_TOKEN, lifts.to_string())],
    );
    pin(&mut station, 1);
    let mut untimed = agent(
        "w3",
        &[
            ("group", "thex"),
            ("name", "THEX·голова"),
            ("role", "direction-head"),
        ],
        "claude-cc",
        &[(crate::agent_insight::LIMIT_TOKEN, "0".to_owned())],
    );
    pin(&mut untimed, 2);
    let mut long = agent(
        "w4",
        &[
            ("name", "Инфраструктура·ASOUP·исполнитель·2"),
            ("role", "executor"),
        ],
        "claude-cc",
        &[],
    );
    pin(&mut long, 3);
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let mut state = state_with(vec![head, station, untimed, long], config);
    state.sidebar_width = 36;
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");

    let lifts_at = crate::pane_todo::format_remind_at(
        lifts,
        now,
        crate::pane_todo::cached_local_utc_offset_secs(),
    );
    let row = |name: &str| lines[line_of(&lines, name)].clone();
    let head = row("Голова");
    assert!(head.starts_with(" ○ Голова · claude "), "{text}");
    assert!(head.ends_with(" 324k"), "{text}");
    let station = row("STATION");
    assert!(station.ends_with(&format!(" ⏸ {lifts_at}")), "{text}");
    if lifts_at.len() == "19:30".len() {
        assert_eq!(station, format!(" ○ STATION·голова · claud… ⏸ {lifts_at}"));
    }
    let untimed = row("THEX");
    assert!(untimed.starts_with(" ○ THEX·голова · claude-cc "), "{text}");
    assert!(untimed.ends_with(" ⏸") && !untimed.contains('?'), "{text}");
    assert_eq!(
        row("Инфра"),
        " ○ Инфраструктура·ASOUP·исполнител…",
        "{text}"
    );
    for line in &lines[lines.len() - 6..] {
        for noise in ["head", "executor", "idle", "waits"] {
            assert!(!line.contains(noise), "{noise} in {line:?}\n{text}");
        }
    }

    let frame = state.compose(SIZE.0, SIZE.1).expect("sidebar frame");
    let head = line_of(&lines, "Голова");
    let name = &frame.cells[head * frame.width as usize + column_of(&lines[head], "Голова")];
    assert_eq!(
        name.fg,
        crate::protocol::color_to_u32(state.config.palette.accent)
    );
    assert_ne!(name.modifier & ratatui::style::Modifier::BOLD.bits(), 0);
}

/// The head and the agents at `pins`, pinned in that order, in the directions
/// view with the spaces or the agents panel on top.
fn pinned_state(agents_above: bool, pins: &[usize]) -> ClientShellState {
    let mut agents = direction_agents();
    for (order, index) in pins.iter().enumerate() {
        pin(&mut agents[*index], order as u64 + 1);
    }
    let mut config = directions_config();
    config.agents_above_spaces = agents_above;
    state_with(agents, config)
}

/// Presses the left button on `from`, drags to `to` when it differs and lets go.
fn drag_row(state: &mut ClientShellState, from: usize, to: usize) {
    let mut events = vec![(MouseEventKind::Down(MouseButton::Left), from)];
    if from != to {
        events.push((MouseEventKind::Drag(MouseButton::Left), to));
    }
    events.push((MouseEventKind::Up(MouseButton::Left), to));
    state.handle_raw_events(
        events
            .into_iter()
            .map(|(kind, row)| {
                RawInputEvent::Mouse(crossterm::event::MouseEvent {
                    kind,
                    column: 2,
                    row: row as u16,
                    modifiers: KeyModifiers::empty(),
                })
            })
            .collect(),
    );
}

fn assert_share(state: &ClientShellState, lines: usize) {
    let height = f32::from(state.hits.sidebar_divider.height);
    let share = state.sidebar_pinned_share.expect("a dragged share");
    assert!(
        (share - lines as f32 / height).abs() < 1e-6,
        "{share} for {lines} of {height} lines"
    );
}

fn agents_title(lines: &[String]) -> usize {
    lines
        .iter()
        .position(|line| line.starts_with(" agents") && line.ends_with("directions"))
        .unwrap_or_else(|| panic!("agents title in\n{}", lines.join("\n")))
}

fn spaces_title(lines: &[String], agents_above: bool) -> usize {
    let title = if agents_above {
        "▾ spaces"
    } else {
        " spaces"
    };
    line_of(lines, title)
}

#[test]
fn the_pinned_section_keeps_its_content_height_until_its_rule_is_dragged() {
    for agents_above in [false, true] {
        let mut state = pinned_state(agents_above, &[4, 0]);
        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");
        let top = lines.len() - 5;

        assert!(is_rule(&lines[top]), "{text}");
        let handle = state.hits.sidebar_pinned_divider;
        assert_eq!(handle.y as usize, top, "{text}");
        assert_eq!(handle.height, 1);
        assert_eq!(handle.width, state.sidebar_width - 1);
        assert_eq!(state.sidebar_pinned_share, None);

        // A click on the rule moves nothing.
        drag_row(&mut state, top, top);
        assert_eq!(state.sidebar_pinned_share, None);
        assert_eq!(sidebar_lines(&mut state), lines, "{agents_above}");
    }
}

#[test]
fn dragging_the_pinned_rule_up_makes_the_section_taller_in_both_orders() {
    for agents_above in [false, true] {
        let mut state = pinned_state(agents_above, &[4, 0]);
        let lines = sidebar_lines(&mut state);
        let height = lines.len();
        let raised = height - 5 - 8;
        drag_row(&mut state, height - 5, raised);
        assert_share(&state, height - raised);

        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");
        // The parts stand right under the rule, the lines below them empty.
        assert!(is_rule(&lines[raised]), "{text}");
        assert!(lines[raised + 1].contains("Head"), "{text}");
        assert!(is_pins_rule(&lines[raised + 2]), "{text}");
        assert!(lines[raised + 3].contains("claude"), "{text}");
        assert!(lines[raised + 4].contains("coder"), "{text}");
        assert!(lines[raised + 5..].iter().all(String::is_empty), "{text}");
        assert_eq!(state.hits.sidebar_pinned_divider.y as usize, raised);
        assert_eq!(agent_rect(&state, "w5:p1").y as usize, raised + 3);

        // The spaces and the agents share the lines above, split as before.
        assert_eq!(state.hits.sidebar_sections.bottom() as usize, raised);
        assert!(!state.sidebar_section_split_manual);
        assert!(agents_title(&lines) < raised, "{text}");
        assert!(spaces_title(&lines, agents_above) < raised, "{text}");
        if agents_above {
            assert!(lines[raised - 1].starts_with(" new"), "{text}");
        }
    }
}

#[test]
fn a_pinned_section_dragged_below_its_content_counts_the_pins_that_do_not_fit() {
    for agents_above in [false, true] {
        let mut state = pinned_state(agents_above, &[4, 0, 1, 2]);
        let lines = sidebar_lines(&mut state);
        let last = lines.len() - 1;
        // A rule, the head, a rule and four pinned agents.
        let top = lines.len() - 7;
        assert!(is_rule(&lines[top]), "{}", lines.join("\n"));
        drag_row(&mut state, top, top + 2);
        assert_share(&state, 5);

        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");
        assert!(is_rule(&lines[last - 4]), "{text}");
        assert!(lines[last - 3].contains("Head"), "{text}");
        assert!(is_pins_rule(&lines[last - 2]), "{text}");
        assert!(lines[last - 1].contains("claude"), "{text}");
        assert_eq!(lines[last], " +3 pinned", "{text}");
        assert_eq!(state.hits.sidebar_sections.bottom() as usize, last - 4);
        // Pins past the line still leave the list above.
        let shown = shown_agents(&state);
        for pane_id in ["w1:p1", "w2:p1", "w3:p1"] {
            assert!(!shown.iter().any(|id| id == pane_id), "{pane_id}\n{text}");
        }
    }
}

#[test]
fn the_pinned_rule_drags_no_higher_than_the_headers_above_and_no_lower_than_one_line() {
    for agents_above in [false, true] {
        let mut state = pinned_state(agents_above, &[4, 0]);
        let lines = sidebar_lines(&mut state);
        let height = lines.len();
        drag_row(&mut state, height - 5, 0);
        // The spaces and the agents keep three lines each, as their split does.
        assert_share(&state, height - 6);

        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");
        assert!(is_rule(&lines[6]), "{text}");
        assert!(lines[7].contains("Head"), "{text}");
        assert_eq!(state.hits.sidebar_sections.height, 6);
        assert!(agents_title(&lines) < 6, "{text}");
        assert!(spaces_title(&lines, agents_above) < 6, "{text}");

        drag_row(&mut state, 6, height - 1);
        assert_share(&state, 2);
        let lines = sidebar_lines(&mut state);
        let text = lines.join("\n");
        assert!(is_rule(&lines[height - 2]), "{text}");
        assert!(lines[height - 1].contains("Head"), "{text}");
        assert_eq!(state.hits.sidebar_sections.bottom() as usize, height - 2);
    }
}

#[test]
fn a_short_pinned_section_keeps_the_logins_before_the_head_and_the_pins() {
    let mut agents = agents_with_logins();
    pin(&mut agents[4], 1);
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let mut state = state_with(agents, config);
    let lines = sidebar_lines(&mut state);
    // A rule, the header, three logins, a rule, the head, a rule and a pin.
    let top = lines.len() - 9;
    assert!(is_rule(&lines[top]), "{}", lines.join("\n"));
    drag_row(&mut state, top, lines.len() - 3);

    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");
    let last = lines.len() - 1;
    assert!(is_rule(&lines[last - 2]), "{text}");
    assert!(lines[last - 1].starts_with(" claude"), "{text}");
    assert!(lines[last].trim_start().starts_with("cc"), "{text}");
    assert!(!text.contains("Head"), "{text}");
}

#[test]
fn a_dragged_pinned_section_keeps_its_share_through_a_restart_and_a_taller_window() {
    let path = std::env::temp_dir().join(format!(
        "herdr-pinned-share-layout-{}.json",
        std::process::id()
    ));
    crate::client::shell::preferences::remove_layout_files(&path);
    let config = || directions_config().with_preferences_path(path.clone());
    let agents = || {
        let mut agents = direction_agents();
        pin(&mut agents[4], 1);
        pin(&mut agents[0], 2);
        agents
    };
    let mut state = state_with(agents(), config());
    let lines = sidebar_lines(&mut state);
    let top = lines.len() - 5;
    drag_row(&mut state, top, top - 8);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let saved = raw["sidebar_pinned_share"].as_f64().expect("a saved share");
    assert!((saved - 13.0 / 40.0).abs() < 1e-6, "{raw}");

    let mut reloaded = state_with(agents(), config());
    assert_eq!(reloaded.sidebar_pinned_share, state.sidebar_pinned_share);
    let lines = sidebar_lines(&mut reloaded);
    assert!(is_rule(&lines[top - 8]), "{}", lines.join("\n"));
    assert!(lines[top - 7].contains("Head"), "{}", lines.join("\n"));

    // A window twice as tall gives the section twice the lines.
    reloaded.compose(SIZE.0, 80).expect("taller frame");
    let sidebar = reloaded.hits.sidebar_divider;
    assert_eq!(sidebar.height, 80);
    assert_eq!(
        reloaded.hits.sidebar_pinned_divider.y,
        sidebar.bottom() - 26
    );

    // A double click on the rule gives it its content's height back.
    sidebar_lines(&mut reloaded);
    let rule = reloaded.hits.sidebar_pinned_divider;
    click(&mut reloaded, rule);
    assert!(reloaded.sidebar_pinned_share.is_some());
    click(&mut reloaded, rule);
    assert_eq!(reloaded.sidebar_pinned_share, None);
    let lines = sidebar_lines(&mut reloaded);
    assert!(is_rule(&lines[top]), "{}", lines.join("\n"));
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(raw.get("sidebar_pinned_share").is_none(), "{raw}");
    assert_eq!(ClientShellState::new(config()).sidebar_pinned_share, None);
    crate::client::shell::preferences::remove_layout_files(&path);
}
