//! The orders the pinned section shows its agents in (see `agent_pins`): the
//! person's own, by name, or those that need the person first. The person's
//! order is the pins' own on the server and stays as it is while another one
//! is shown.

use serde::{Deserialize, Deserializer, Serialize};

use super::folders::AgentGroup;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PinnedSort {
    /// The pins' own order.
    #[default]
    Custom,
    /// By the name the row shows.
    Name,
    /// Those that need the person first, then the working, then the idle;
    /// the person's order among agents in the same state.
    Attention,
}

impl PinnedSort {
    const CYCLE: [Self; 3] = [Self::Custom, Self::Name, Self::Attention];

    /// The order a click on the label switches to.
    pub(super) fn next(self) -> Self {
        let current = Self::CYCLE
            .iter()
            .position(|sort| *sort == self)
            .unwrap_or(0);
        Self::CYCLE[(current + 1) % Self::CYCLE.len()]
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::Name => "a→z",
            Self::Attention => "attention",
        }
    }
}

/// Reads an order this build does not know as none, so the rest of the
/// layout still loads.
pub(super) fn lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PinnedSort>, D::Error> {
    Ok(Option::<serde_json::Value>::deserialize(deserializer)?
        .and_then(|value| PinnedSort::deserialize(value).ok()))
}

/// A pinned agent as the orders see it.
pub(super) struct PinnedAgent {
    pub(super) pane_id: String,
    pub(super) name: String,
    pub(super) group: AgentGroup,
}

/// The pane ids of `pins`, given in the person's order, in `sort`. Agents
/// the order ranks alike keep the person's order.
pub(super) fn sorted(mut pins: Vec<PinnedAgent>, sort: PinnedSort) -> Vec<String> {
    match sort {
        PinnedSort::Custom => {}
        PinnedSort::Name => pins.sort_by_cached_key(|pin| SortKey::of(&pin.name)),
        PinnedSort::Attention => pins.sort_by_key(|pin| pin.group),
    }
    pins.into_iter().map(|pin| pin.pane_id).collect()
}

/// A run of a name: numbers come before words.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// A number's digits without leading zeros, so a longer one is larger.
    Number {
        digits: usize,
        value: String,
    },
    Text(Vec<char>),
}

/// A name as a person reads it in a list: case aside, numbers by their value
/// ("agent-2" before "agent-10"), "ё" with "е".
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct SortKey {
    parts: Vec<Part>,
    /// What tells letters apart that compare alike, "ё" from "е".
    marks: Vec<bool>,
}

impl SortKey {
    fn of(name: &str) -> Self {
        let mut parts = Vec::new();
        let mut marks = Vec::new();
        let mut chars = name.chars().flat_map(char::to_lowercase).peekable();
        while let Some(&first) = chars.peek() {
            if first.is_ascii_digit() {
                let mut value = String::new();
                while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                    if !(value.is_empty() && digit == '0') {
                        value.push(digit);
                    }
                }
                parts.push(Part::Number {
                    digits: value.len(),
                    value,
                });
            } else {
                let mut text = Vec::new();
                while let Some(letter) = chars.next_if(|letter| !letter.is_ascii_digit()) {
                    marks.push(letter == 'ё');
                    text.push(if letter == 'ё' { 'е' } else { letter });
                }
                parts.push(Part::Text(text));
            }
        }
        Self { parts, marks }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(pane_id: &str, name: &str, group: AgentGroup) -> PinnedAgent {
        PinnedAgent {
            pane_id: pane_id.into(),
            name: name.into(),
            group,
        }
    }

    fn by_name(names: &[&str]) -> Vec<String> {
        let pins = names
            .iter()
            .map(|name| pin(name, name, AgentGroup::Idle))
            .collect();
        sorted(pins, PinnedSort::Name)
    }

    #[test]
    fn the_label_cycles_through_every_order() {
        let mut sort = PinnedSort::default();
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(sort.label());
            sort = sort.next();
        }
        assert_eq!(seen, ["custom", "a→z", "attention"]);
        assert_eq!(sort, PinnedSort::Custom);
    }

    #[test]
    fn custom_keeps_the_persons_order() {
        let pins = vec![
            pin("p3", "zeta", AgentGroup::Idle),
            pin("p1", "alpha", AgentGroup::Question),
        ];
        assert_eq!(sorted(pins, PinnedSort::Custom), ["p3", "p1"]);
    }

    #[test]
    fn names_sort_case_aside_and_numbers_by_value() {
        assert_eq!(
            by_name(&["agent-10", "Agent-9", "agent-2", "Beta", "alpha", "agent"]),
            ["agent", "agent-2", "Agent-9", "agent-10", "alpha", "Beta"]
        );
        assert_eq!(
            by_name(&["v1.10", "v1.9", "v1.09b", "v01.9a"]),
            ["v1.9", "v01.9a", "v1.09b", "v1.10"]
        );
    }

    #[test]
    fn cyrillic_names_sort_in_the_alphabet_after_latin_ones() {
        assert_eq!(
            by_name(&["Юля", "ёж", "Жора", "еда", "station", "Анна", "Ёлка", "ель"]),
            ["station", "Анна", "еда", "ёж", "Ёлка", "ель", "Жора", "Юля"]
        );
        assert_eq!(by_name(&["ёж", "еж"]), ["еж", "ёж"]);
        assert_eq!(by_name(&["агент 10", "агент 2"]), ["агент 2", "агент 10"]);
    }

    #[test]
    fn names_alike_keep_the_persons_order() {
        let pins = vec![
            pin("p1", "Coder", AgentGroup::Idle),
            pin("p2", "alpha", AgentGroup::Idle),
            pin("p3", "coder", AgentGroup::Idle),
            pin("p4", "agent-07", AgentGroup::Idle),
            pin("p5", "agent-7", AgentGroup::Idle),
        ];
        assert_eq!(
            sorted(pins, PinnedSort::Name),
            ["p4", "p5", "p2", "p1", "p3"]
        );
        assert!(SortKey::of("Coder") == SortKey::of("coder"));
    }

    #[test]
    fn attention_puts_who_needs_the_person_first_and_keeps_the_persons_order_within() {
        let pins = vec![
            pin("idle-1", "a", AgentGroup::Idle),
            pin("working", "b", AgentGroup::Working),
            pin("done", "c", AgentGroup::Done),
            pin("idle-2", "d", AgentGroup::Idle),
            pin("question", "e", AgentGroup::Question),
            pin("shell", "f", AgentGroup::Other),
            pin("limit", "g", AgentGroup::Limit),
            pin("done-2", "h", AgentGroup::Done),
        ];
        assert_eq!(
            sorted(pins, PinnedSort::Attention),
            ["question", "limit", "done", "done-2", "working", "idle-1", "idle-2", "shell"]
        );
    }

    #[test]
    fn an_order_saved_by_a_newer_build_reads_as_none() {
        #[derive(Deserialize)]
        struct Saved {
            #[serde(default, deserialize_with = "lenient")]
            sort: Option<PinnedSort>,
        }
        let read = |json: &str| serde_json::from_str::<Saved>(json).unwrap().sort;
        assert_eq!(read(r#"{"sort":"name"}"#), Some(PinnedSort::Name));
        assert_eq!(read(r#"{"sort":"attention"}"#), Some(PinnedSort::Attention));
        assert_eq!(read(r#"{"sort":"by-moon-phase"}"#), None);
        assert_eq!(read(r#"{"sort":null}"#), None);
        assert_eq!(read("{}"), None);
        assert_eq!(
            serde_json::to_value(PinnedSort::Name).unwrap(),
            serde_json::json!("name")
        );
    }
}
