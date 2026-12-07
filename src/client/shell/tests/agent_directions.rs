use super::*;
use crate::config::AgentPanelSortConfig;

const SIZE: (u16, u16) = (110, 40);

fn labelled(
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
fn state_with(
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
fn sidebar_lines(state: &mut ClientShellState) -> Vec<String> {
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

fn line_of(lines: &[String], text: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(text))
        .unwrap_or_else(|| panic!("{text:?} in\n{}", lines.join("\n")))
}

fn shown_agents(state: &ClientShellState) -> Vec<String> {
    state
        .hits
        .agents
        .iter()
        .map(|(_, pane_id)| pane_id.clone())
        .collect()
}

fn click(state: &mut ClientShellState, rect: Rect) {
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
fn directions_view_pins_the_head_and_groups_agents_above_the_spaces() {
    let mut state = directions_state();
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");

    assert!(lines[0].starts_with(" agents"), "{text}");
    assert!(lines[0].ends_with("directions"), "{text}");
    assert!(lines[0].contains("1 wait"), "{text}");
    // The line under the title is the logins' limits, empty without insight;
    // the pinned head follows it.
    assert!(
        lines[2].contains("Head") && lines[2].contains("head"),
        "{text}"
    );

    let ops = line_of(&lines, "▾ ops");
    let daily = line_of(&lines, "▾ daily");
    let thex = line_of(&lines, "▾ thex");
    let unlabeled = line_of(&lines, "▾ unlabeled");
    let spaces = line_of(&lines, "▾ spaces");
    assert!(
        2 < ops && ops < daily && daily < thex && thex < unlabeled && unlabeled < spaces,
        "{text}"
    );
    assert!(lines[spaces - 1].starts_with('─'), "{text}");
    assert_eq!(state.hits.sidebar_section_divider.y as usize, spaces - 1);
    assert!(
        lines[line_of(&lines, "thex-head")].contains("· lead"),
        "{text}"
    );
    assert!(
        lines[line_of(&lines, "thex-head") + 1].contains("tab-w2"),
        "{text}"
    );

    // Pinned first; in thex the working agent comes before the idle lead.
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

    assert!(lines[0].contains("spaces"), "{text}");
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
    // The view by labels itself is unchanged: the pinned head, then groups.
    assert!(lines[agents + 2].contains("Head"), "{text}");
    assert!(agents + 2 < line_of(&lines, "▾ ops"), "{text}");
}

#[test]
fn the_header_gives_each_login_with_a_live_agent_a_line() {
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
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let mut state = state_with(agents, config);
    let lines = sidebar_lines(&mut state);
    let frame = state.compose(SIZE.0, SIZE.1).expect("sidebar frame");
    let text = lines.join("\n");

    let logins = lines[1..4]
        .iter()
        .map(|line| line.split_whitespace().next().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(logins, ["claude", "cc", "cc-2"], "{text}");
    assert!(
        lines[1].contains("5h 35%") && lines[1].contains("нед 12%"),
        "{text}"
    );
    assert!(lines[2].contains("5h – · нед –"), "{text}");
    assert!(!text.contains("per "), "{text}");
    assert!(lines[4].contains("Head"), "{text}");

    let palette = &state.config.palette;
    let color_of = |row: usize, needle: &str| {
        let column = lines[row]
            .find(needle)
            .map(|byte| lines[row][..byte].chars().count())
            .unwrap_or_else(|| panic!("{needle:?} in {:?}", lines[row]));
        frame.cells[row * frame.width as usize + column].fg
    };
    let packed = crate::protocol::color_to_u32;
    assert_eq!(color_of(1, "35%"), packed(palette.text));
    assert_eq!(color_of(3, "96%"), packed(palette.red));
    assert_eq!(color_of(3, "81%"), packed(palette.peach));
}

#[test]
fn a_right_aligned_count_keeps_a_space_before_it_at_width_36() {
    let insight = |agent: &mut crate::protocol::ClientShellAgent, login: &str| {
        agent.tokens.extend([
            (
                crate::agent_insight::LOGIN_TOKEN.to_owned(),
                login.to_owned(),
            ),
            (
                crate::agent_insight::CONTEXT_TOKEN.to_owned(),
                "346000".to_owned(),
            ),
        ]);
    };
    let mut head = labelled(
        "w1",
        AgentStatus::Working,
        &[
            ("group", "ops"),
            ("name", "Голова"),
            ("role", "head"),
            ("pin", "1"),
        ],
    );
    insight(&mut head, "claude-cc-2");
    let mut coder = labelled(
        "w2",
        AgentStatus::Working,
        &[("group", "thex"), ("name", "coder")],
    );
    insight(&mut coder, "claude-sigis-arthur-s11");
    let mut config = directions_config();
    config.agents_above_spaces = true;
    let mut state = state_with(vec![head, coder], config);
    state.sidebar_width = 36;
    let lines = sidebar_lines(&mut state);
    let text = lines.join("\n");

    let counted = lines
        .iter()
        .filter(|line| line.ends_with("346k"))
        .collect::<Vec<_>>();
    assert_eq!(counted.len(), 2, "{text}");
    assert!(
        counted[0].ends_with("Голова · head · claude-cc… 346k"),
        "{text}"
    );
    for line in counted {
        let left = line
            .strip_suffix(" 346k")
            .unwrap_or_else(|| panic!("{line:?}"));
        assert!(!left.ends_with(' ') && left.contains('…'), "{line:?}");
    }
}
