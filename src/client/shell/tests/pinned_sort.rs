use super::agent_directions::{
    choose, click, focused_by, is_rule, labelled, menu_actions, pin, pin_set, press, requested,
    shown_agents, sidebar_lines, state_with, SIZE,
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
fn the_pins_menu_moves_a_pin_in_the_order_shown() {
    use ClientContextMenuAction as Action;

    let mut state = pin_state();
    let menu_of = |state: &mut ClientShellState, pane_id: &str| {
        state.overlay = None;
        sidebar_lines(state);
        let rect = super::agent_directions::agent_rect(state, pane_id);
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: rect.x + 2,
            row: rect.y,
            modifiers: KeyModifiers::empty(),
        })]);
        menu_actions(state)
    };
    let first = menu_of(&mut state, "w3:p1");
    assert!(
        first.contains(&Action::MovePinDown) && !first.contains(&Action::MovePinUp),
        "{first:?}"
    );
    assert_eq!(
        pin_set(&choose(&mut state, Action::MovePinDown)),
        ("w3:p1".to_owned(), true, 1)
    );

    // By name w1 (agent-10) stands second; down puts it under zeta, and the
    // order shown, with the move, becomes the pins' own.
    state.config.pinned_sort = PinnedSort::Name;
    let sorted = menu_of(&mut state, "w1:p1");
    assert!(
        sorted.contains(&Action::MovePinUp) && sorted.contains(&Action::MovePinDown),
        "{sorted:?}"
    );
    assert_eq!(
        pin_set(&choose(&mut state, Action::MovePinDown)),
        ("w2:p1".to_owned(), true, -2)
    );
    assert_eq!(state.config.pinned_sort, PinnedSort::Custom);
}

/// The pinned state on an endpoint that takes pin changes.
fn pin_state() -> ClientShellState {
    let mut state = pinned_state(config());
    state.set_endpoint_methods(Some(vec![
        "pane.focus".to_owned(),
        "pane.todo.set".to_owned(),
        "agent.pin.set".to_owned(),
    ]));
    state
}

/// The pins' own order, as the server keeps it in the fixture.
const PINS: [&str; 4] = ["w3:p1", "w1:p1", "w2:p1", "w4:p1"];

/// The rows of the pins, top down.
fn pin_rows(state: &mut ClientShellState) -> Vec<Rect> {
    sidebar_lines(state);
    state.hits.pins.iter().map(|(rect, _)| *rect).collect()
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> RawInputEvent {
    RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })
}

/// Presses the left button on `from`, drags to `to` and lets go there,
/// drawing a frame after each step as the terminal would.
fn drag(state: &mut ClientShellState, from: (u16, u16), to: (u16, u16)) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    for (kind, (column, row)) in [
        (MouseEventKind::Down(MouseButton::Left), from),
        (MouseEventKind::Drag(MouseButton::Left), to),
        (MouseEventKind::Up(MouseButton::Left), to),
    ] {
        let step = state.handle_raw_events(vec![mouse(kind, column, row)]);
        outcome.actions.extend(step.actions);
        sidebar_lines(state);
    }
    outcome
}

/// The pin moves requested, applied in turn to the pins' own order.
fn pins_after(outcome: &ClientShellInput) -> Vec<String> {
    requested(outcome)
        .into_iter()
        .filter_map(|method| match method {
            crate::api::schema::Method::AgentPinSet(params) => {
                assert!(params.pinned, "{params:?}");
                Some((params.target, params.move_by))
            }
            _ => None,
        })
        .fold(
            PINS.iter().map(|pin| (*pin).to_owned()).collect(),
            |pins: Vec<String>, (target, by)| {
                let place = pins.iter().position(|pin| *pin == target).unwrap();
                crate::agent_pin::moved(pins, place, by)
            },
        )
}

fn pin_moves(outcome: &ClientShellInput) -> usize {
    requested(outcome)
        .iter()
        .filter(|method| matches!(method, crate::api::schema::Method::AgentPinSet(_)))
        .count()
}

#[test]
fn a_pin_dragged_onto_another_row_takes_its_place() {
    let mut state = pin_state();
    let rows = pin_rows(&mut state);
    assert_eq!(rows.len(), 4);
    let outcome = drag(&mut state, (2, rows[0].y), (4, rows[2].y));
    assert_eq!(focused_by(&outcome), ["w3:p1"]);
    assert_eq!(pin_moves(&outcome), 1);
    assert_eq!(pins_after(&outcome), ["w1:p1", "w2:p1", "w3:p1", "w4:p1"]);
    assert_eq!(state.config.pinned_sort, PinnedSort::Custom);

    let mut state = pin_state();
    let rows = pin_rows(&mut state);
    let outcome = drag(&mut state, (2, rows[3].y), (2, rows[1].y));
    assert_eq!(pins_after(&outcome), ["w3:p1", "w4:p1", "w1:p1", "w2:p1"]);
}

#[test]
fn a_pin_dragged_past_the_rows_goes_to_the_end_it_passed() {
    let mut state = pin_state();
    let rows = pin_rows(&mut state);
    let rule = state.hits.pinned_section.y;
    let outcome = drag(&mut state, (2, rows[2].y), (2, rule));
    assert_eq!(pins_after(&outcome), ["w2:p1", "w3:p1", "w1:p1", "w4:p1"]);

    // The section's last line is the last pin; a drop on the very edge
    // of the sidebar's width still counts.
    let mut state = pin_state();
    let rows = pin_rows(&mut state);
    let edge = rows[3].right() - 1;
    let outcome = drag(&mut state, (2, rows[0].y), (edge, rows[3].y));
    assert_eq!(pins_after(&outcome), ["w1:p1", "w2:p1", "w4:p1", "w3:p1"]);
}

#[test]
fn a_pin_dropped_outside_the_section_or_on_its_own_row_stays() {
    let mut state = pin_state();
    let rows = pin_rows(&mut state);
    let above = state.hits.pinned_section.y - 2;
    let outcome = drag(&mut state, (2, rows[1].y), (2, above));
    assert_eq!(pin_moves(&outcome), 0);
    let outcome = drag(&mut state, (2, rows[1].y), (60, rows[3].y));
    assert_eq!(pin_moves(&outcome), 0);
    let outcome = drag(&mut state, (2, rows[1].y), (6, rows[1].y));
    assert_eq!(pin_moves(&outcome), 0);
    assert!(state.chrome_drag.is_none());

    // A click focuses the agent and leaves the pins as they are.
    let outcome = super::agent_directions::left_click(&mut state, rows[2]);
    assert_eq!(focused_by(&outcome), ["w2:p1"]);
    assert_eq!(pin_moves(&outcome), 0);
}

#[test]
fn a_dragged_pin_shows_at_the_place_it_would_take() {
    let mut state = pin_state();
    let rows = pin_rows(&mut state);
    for (kind, row) in [
        (MouseEventKind::Down(MouseButton::Left), rows[0].y),
        (MouseEventKind::Drag(MouseButton::Left), rows[2].y),
    ] {
        state.handle_raw_events(vec![mouse(kind, 2, row)]);
    }
    let (_, pins) = pinned_lines(&mut state);
    assert_eq!(names(&pins), ["agent-10", "agent-9", "zeta", "Юля"]);
    let frame = state.compose(SIZE.0, SIZE.1).expect("frame");
    let bg = |row: u16| frame.cells[usize::from(row) * frame.width as usize + 2].bg;
    let surface = crate::protocol::color_to_u32(state.config.palette.surface1);
    assert_eq!(bg(rows[2].y), surface);
    assert_ne!(bg(rows[0].y), surface);

    // Back on its own row before letting go, nothing moves.
    state.handle_raw_events(vec![mouse(
        MouseEventKind::Drag(MouseButton::Left),
        2,
        rows[0].y,
    )]);
    let (_, pins) = pinned_lines(&mut state);
    assert_eq!(names(&pins), ["zeta", "agent-10", "agent-9", "Юля"]);
    let step = state.handle_raw_events(vec![mouse(
        MouseEventKind::Up(MouseButton::Left),
        2,
        rows[0].y,
    )]);
    let mut outcome = ClientShellInput::default();
    outcome.actions.extend(step.actions);
    assert_eq!(pin_moves(&outcome), 0);
}

#[test]
fn a_drag_in_a_sorted_order_makes_the_order_shown_the_pins_own() {
    let path = std::env::temp_dir().join(format!(
        "herdr-pinned-drag-layout-{}.json",
        std::process::id()
    ));
    crate::client::shell::preferences::remove_layout_files(&path);
    let mut state = pinned_state(config().with_preferences_path(path.clone()));
    state.set_endpoint_methods(Some(vec![
        "pane.focus".to_owned(),
        "agent.pin.set".to_owned(),
    ]));
    switch_order(&mut state);
    assert_eq!(state.config.pinned_sort, PinnedSort::Name);
    // By name: agent-9, agent-10, zeta, Юля. Юля goes to the top.
    let rows = pin_rows(&mut state);
    let outcome = drag(&mut state, (2, rows[3].y), (2, rows[0].y));
    assert_eq!(pins_after(&outcome), ["w4:p1", "w2:p1", "w1:p1", "w3:p1"]);
    assert_eq!(state.config.pinned_sort, PinnedSort::Custom);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(raw.get("pinned_sort").is_none(), "{raw}");

    // A drop on its own place leaves the order sorted.
    switch_order(&mut state);
    assert_eq!(state.config.pinned_sort, PinnedSort::Name);
    let rows = pin_rows(&mut state);
    let outcome = drag(&mut state, (2, rows[1].y), (3, rows[1].y));
    assert_eq!(pin_moves(&outcome), 0);
    assert_eq!(state.config.pinned_sort, PinnedSort::Name);
    crate::client::shell::preferences::remove_layout_files(&path);
}

#[test]
fn without_pin_changes_on_the_endpoint_a_drag_moves_nothing() {
    let mut state = pinned_state(config());
    state.config.pinned_sort = PinnedSort::Name;
    let rows = pin_rows(&mut state);
    let outcome = drag(&mut state, (2, rows[0].y), (2, rows[3].y));
    assert_eq!(pin_moves(&outcome), 0);
    assert_eq!(state.config.pinned_sort, PinnedSort::Name);
}
