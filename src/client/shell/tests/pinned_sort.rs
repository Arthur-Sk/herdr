use super::agent_directions::{
    click, focused_by, is_rule, labelled, menu_actions, pin, press, shown_agents, sidebar_lines,
    state_with,
};
use super::*;
use crate::client::shell::pin_sort::PinnedSort;

/// Four pinned agents, pinned in this order: zeta (idle), agent-10
/// (working), agent-9 (asking) and Юля (working, then done and not seen),
/// and one agent in the list.
fn pinned_state(config: ClientShellConfig) -> ClientShellState {
    let mut agents = vec![
        labelled("w1", AgentStatus::Working, &[("name", "agent-10")]),
        labelled("w2", AgentStatus::Blocked, &[("name", "agent-9")]),
        labelled("w3", AgentStatus::Idle, &[("name", "zeta")]),
        labelled("w4", AgentStatus::Working, &[("name", "Юля")]),
        labelled("w5", AgentStatus::Idle, &[("name", "listed")]),
    ];
    for (agent, order) in agents.iter_mut().zip([2, 3, 1, 4]) {
        pin(agent, order);
    }
    let mut state = state_with(agents, config);
    let mut snapshot = state.snapshot.clone().expect("snapshot");
    snapshot.agents[3].agent_status = AgentStatus::Done;
    snapshot.agents[3].state_change_seq += 1;
    state.set_snapshot(snapshot);
    state
}

fn config() -> ClientShellConfig {
    ClientShellConfig::from_config(&Config::default())
}

/// The rule above the pins and the pins, as the sidebar shows them.
fn pinned_lines(state: &mut ClientShellState) -> (String, Vec<String>) {
    let lines = sidebar_lines(state);
    let rule = lines.len() - 5;
    (lines[rule].clone(), lines[rule + 1..].to_vec())
}

fn names(pins: &[String]) -> Vec<&str> {
    pins.iter()
        .map(|line| {
            ["agent-10", "agent-9", "zeta", "Юля"]
                .into_iter()
                .find(|name| line.contains(name))
                .unwrap_or_else(|| panic!("a pinned name in {line:?}"))
        })
        .collect()
}

fn switch_order(state: &mut ClientShellState) {
    sidebar_lines(state);
    let toggle = state.hits.pinned_sort_toggle;
    assert!(!toggle.is_empty(), "the order is named on the rule");
    click(state, toggle);
}

#[test]
fn the_rule_above_the_pins_names_their_order_and_a_click_switches_it() {
    let mut state = pinned_state(config());

    let (rule, pins) = pinned_lines(&mut state);
    assert!(
        rule.starts_with('─') && rule.ends_with("─ custom"),
        "{rule:?}"
    );
    assert_eq!(names(&pins), ["zeta", "agent-10", "agent-9", "Юля"]);

    switch_order(&mut state);
    assert_eq!(state.config.pinned_sort, PinnedSort::Name);
    let (rule, pins) = pinned_lines(&mut state);
    assert!(rule.ends_with("─ a→z"), "{rule:?}");
    assert_eq!(names(&pins), ["agent-9", "agent-10", "zeta", "Юля"]);
    assert_eq!(
        shown_agents(&state)[..4],
        ["w2:p1", "w1:p1", "w3:p1", "w4:p1"]
    );

    switch_order(&mut state);
    assert_eq!(state.config.pinned_sort, PinnedSort::Attention);
    let (rule, pins) = pinned_lines(&mut state);
    assert!(rule.ends_with("─ attention"), "{rule:?}");
    assert_eq!(names(&pins), ["agent-9", "Юля", "agent-10", "zeta"]);

    switch_order(&mut state);
    assert_eq!(state.config.pinned_sort, PinnedSort::Custom);
    let (_, pins) = pinned_lines(&mut state);
    assert_eq!(names(&pins), ["zeta", "agent-10", "agent-9", "Юля"]);
}

#[test]
fn agent_numbers_follow_the_order_the_pins_show() {
    let mut state = pinned_state(config());
    state.config.pinned_sort = PinnedSort::Attention;
    sidebar_lines(&mut state);
    for (index, pane_id) in ["w2:p1", "w4:p1", "w1:p1", "w3:p1", "w5:p1"]
        .into_iter()
        .enumerate()
    {
        let outcome = press(&mut state, crate::input::KeybindAction::FocusAgent(index));
        assert_eq!(focused_by(&outcome), [pane_id], "agent {}", index + 1);
    }
}

#[test]
fn a_single_pin_has_a_plain_rule() {
    let mut agents = vec![
        labelled("w1", AgentStatus::Idle, &[("name", "alone")]),
        labelled("w2", AgentStatus::Idle, &[("name", "listed")]),
    ];
    pin(&mut agents[0], 1);
    let mut state = state_with(agents, config());
    let lines = sidebar_lines(&mut state);
    let last = lines.len() - 1;
    assert!(lines[last].contains("alone"), "{}", lines.join("\n"));
    assert!(is_rule(&lines[last - 1]), "{:?}", lines[last - 1]);
    assert!(state.hits.pinned_sort_toggle.is_empty());
}

#[test]
fn the_order_survives_a_restart_and_custom_leaves_no_trace() {
    let path = std::env::temp_dir().join(format!(
        "herdr-pinned-sort-layout-{}.json",
        std::process::id()
    ));
    crate::client::shell::preferences::remove_layout_files(&path);
    let config = || config().with_preferences_path(path.clone());
    let mut state = pinned_state(config());
    switch_order(&mut state);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["pinned_sort"], "name");
    assert_eq!(
        ClientShellState::new(config()).config.pinned_sort,
        PinnedSort::Name
    );

    switch_order(&mut state);
    switch_order(&mut state);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(raw.get("pinned_sort").is_none(), "{raw}");
    assert_eq!(
        ClientShellState::new(config()).config.pinned_sort,
        PinnedSort::Custom
    );

    // An order a newer build saved loads as custom with the rest of the layout.
    let mut raw = raw;
    raw["pinned_sort"] = "by-moon-phase".into();
    raw["sidebar_width"] = 31.into();
    std::fs::write(&path, raw.to_string()).unwrap();
    let reloaded = ClientShellState::new(config());
    assert_eq!(reloaded.config.pinned_sort, PinnedSort::Custom);
    assert_eq!(reloaded.sidebar_width, 31);
    crate::client::shell::preferences::remove_layout_files(&path);
}

#[test]
fn the_pins_menu_moves_pins_only_in_their_own_order() {
    use ClientContextMenuAction as Action;

    let mut state = pinned_state(config());
    state.set_endpoint_methods(Some(vec![
        "pane.focus".to_owned(),
        "pane.todo.set".to_owned(),
        "agent.pin.set".to_owned(),
    ]));
    let menu_of = |state: &mut ClientShellState| {
        state.overlay = None;
        sidebar_lines(state);
        let rect = super::agent_directions::agent_rect(state, "w1:p1");
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: rect.x + 2,
            row: rect.y,
            modifiers: KeyModifiers::empty(),
        })]);
        menu_actions(state)
    };
    let custom = menu_of(&mut state);
    assert!(
        custom.contains(&Action::MovePinUp) && custom.contains(&Action::MovePinDown),
        "{custom:?}"
    );
    state.config.pinned_sort = PinnedSort::Name;
    let sorted = menu_of(&mut state);
    assert!(sorted.contains(&Action::Unpin), "{sorted:?}");
    assert!(
        !sorted.contains(&Action::MovePinUp) && !sorted.contains(&Action::MovePinDown),
        "{sorted:?}"
    );
}
