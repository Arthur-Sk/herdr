//! Display labels another program sets on an agent: the name to show, the
//! group it files under ("stream/substream"), a layer, a role, whether it leads
//! its group and whether it is the head. Herdr only shows them.
//!
//! Labels belong to the agent's session, not to its pane: they follow the
//! session across a server restart and do not stick to a pane another session
//! reuses. The server keeps them in session.json and hands them to the TUI as
//! reserved agent tokens, so the frozen client-shell codec is unchanged, and to
//! API clients as `AgentInfo.labels`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub(crate) use crate::api::schema::AgentLabels;

pub(crate) const NAME_TOKEN: &str = "herdr.label.name";
pub(crate) const GROUP_TOKEN: &str = "herdr.label.group";
pub(crate) const LAYER_TOKEN: &str = "herdr.label.layer";
pub(crate) const ROLE_TOKEN: &str = "herdr.label.role";
/// "1" when the agent leads its group.
pub(crate) const LEAD_TOKEN: &str = "herdr.label.lead";
/// "1" when the agent is the head, shown at the bottom of the sidebar.
pub(crate) const PIN_TOKEN: &str = "herdr.label.pin";

/// Every token above, which only the server may set.
pub(crate) const ALL_TOKENS: [&str; 6] = [
    NAME_TOKEN,
    GROUP_TOKEN,
    LAYER_TOKEN,
    ROLE_TOKEN,
    LEAD_TOKEN,
    PIN_TOKEN,
];

/// Sessions whose labels are kept; past it the least recently set go.
pub(crate) const MAX_SESSIONS: usize = 512;
const MAX_TEXT_CHARS: usize = 80;
const MAX_SESSION_CHARS: usize = 256;
const MAX_GROUP_PARTS: usize = 4;

/// Trims every text, drops empty ones and spells the group as its non-empty
/// parts joined by "/". The error names the field at fault.
pub(crate) fn normalized(labels: AgentLabels) -> Result<AgentLabels, String> {
    let text = |field: &str, value: Option<String>| -> Result<Option<String>, String> {
        let Some(value) = value else {
            return Ok(None);
        };
        let value = value.trim();
        if value.chars().any(char::is_control) {
            return Err(format!("{field} must not contain control characters"));
        }
        if value.chars().count() > MAX_TEXT_CHARS {
            return Err(format!(
                "{field} is longer than {MAX_TEXT_CHARS} characters"
            ));
        }
        Ok((!value.is_empty()).then(|| value.to_owned()))
    };
    let group = text("group", labels.group)?.and_then(|group| {
        let parts = group_parts(&group);
        (!parts.is_empty()).then(|| parts.join("/"))
    });
    if group
        .as_deref()
        .is_some_and(|group| group_parts(group).len() > MAX_GROUP_PARTS)
    {
        return Err(format!("group has more than {MAX_GROUP_PARTS} parts"));
    }
    Ok(AgentLabels {
        name: text("name", labels.name)?,
        group,
        layer: text("layer", labels.layer)?,
        role: text("role", labels.role)?,
        lead: labels.lead,
        pinned: labels.pinned,
    })
}

/// The parts of a group path, trimmed, without empty ones.
pub(crate) fn group_parts(group: &str) -> Vec<&str> {
    group
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

pub(crate) fn is_empty(labels: &AgentLabels) -> bool {
    *labels == AgentLabels::default()
}

pub(crate) fn tokens(labels: &AgentLabels) -> Vec<(String, String)> {
    let mut tokens = Vec::new();
    for (key, value) in [
        (NAME_TOKEN, &labels.name),
        (GROUP_TOKEN, &labels.group),
        (LAYER_TOKEN, &labels.layer),
        (ROLE_TOKEN, &labels.role),
    ] {
        if let Some(value) = value {
            tokens.push((key.to_owned(), value.clone()));
        }
    }
    for (key, set) in [(LEAD_TOKEN, labels.lead), (PIN_TOKEN, labels.pinned)] {
        if set {
            tokens.push((key.to_owned(), "1".to_owned()));
        }
    }
    tokens
}

/// Reads the labels back from an agent's tokens.
pub(crate) fn from_tokens<'a>(
    tokens: impl IntoIterator<Item = &'a (String, String)>,
) -> AgentLabels {
    let mut labels = AgentLabels::default();
    for (key, value) in tokens {
        match key.as_str() {
            NAME_TOKEN => labels.name = Some(value.clone()),
            GROUP_TOKEN => labels.group = Some(value.clone()),
            LAYER_TOKEN => labels.layer = Some(value.clone()),
            ROLE_TOKEN => labels.role = Some(value.clone()),
            LEAD_TOKEN => labels.lead = true,
            PIN_TOKEN => labels.pinned = true,
            _ => {}
        }
    }
    labels
}

/// An agent session id as a key: trimmed, not empty, no control characters.
pub(crate) fn session_key(session: &str) -> Result<String, String> {
    let session = session.trim();
    if session.is_empty() {
        return Err("agent session id is empty".into());
    }
    if session.chars().count() > MAX_SESSION_CHARS || session.chars().any(char::is_control) {
        return Err("agent session id is not valid".into());
    }
    Ok(session.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredAgentLabels {
    #[serde(flatten)]
    pub(crate) labels: AgentLabels,
    /// When they were last set, in Unix seconds.
    #[serde(default)]
    pub(crate) updated_at: u64,
}

/// The labels of every agent session that has some.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AgentLabelStore {
    by_session: BTreeMap<String, StoredAgentLabels>,
}

impl AgentLabelStore {
    pub(crate) fn from_saved(saved: BTreeMap<String, StoredAgentLabels>) -> Self {
        let mut store = Self { by_session: saved };
        store.trim(None);
        store
    }

    pub(crate) fn saved(&self) -> &BTreeMap<String, StoredAgentLabels> {
        &self.by_session
    }

    pub(crate) fn get(&self, session: &str) -> Option<&AgentLabels> {
        self.by_session.get(session).map(|stored| &stored.labels)
    }

    /// Replaces a session's labels; empty labels remove them. True when
    /// anything changed.
    pub(crate) fn set(&mut self, session: &str, labels: AgentLabels, now: u64) -> bool {
        if is_empty(&labels) {
            return self.by_session.remove(session).is_some();
        }
        let stored = StoredAgentLabels {
            labels,
            updated_at: now,
        };
        let changed = self
            .by_session
            .get(session)
            .is_none_or(|known| known.labels != stored.labels);
        self.by_session.insert(session.to_owned(), stored);
        self.trim(Some(session));
        changed
    }

    /// Past `MAX_SESSIONS`, drops the least recently set, never `keep`.
    fn trim(&mut self, keep: Option<&str>) {
        while self.by_session.len() > MAX_SESSIONS {
            let Some(oldest) = self
                .by_session
                .iter()
                .filter(|(session, _)| Some(session.as_str()) != keep)
                .min_by_key(|(session, stored)| (stored.updated_at, (*session).clone()))
                .map(|(session, _)| session.clone())
            else {
                return;
            };
            self.by_session.remove(&oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(group: &str) -> AgentLabels {
        AgentLabels {
            group: Some(group.to_owned()),
            ..AgentLabels::default()
        }
    }

    #[test]
    fn normalizes_text_and_group_paths() {
        let labels = normalized(AgentLabels {
            name: Some("  Head ".into()),
            group: Some(" ops / / daily/".into()),
            layer: Some("   ".into()),
            role: None,
            lead: true,
            pinned: false,
        })
        .unwrap();
        assert_eq!(labels.name.as_deref(), Some("Head"));
        assert_eq!(labels.group.as_deref(), Some("ops/daily"));
        assert_eq!(labels.layer, None);
        assert!(labels.lead);

        assert!(normalized(labels_with_name("a\u{7}b")).is_err());
        assert!(normalized(labels_with_name(&"x".repeat(81))).is_err());
        assert!(normalized(self::labels("a/b/c/d/e")).is_err());
        assert_eq!(
            normalized(self::labels(" / ")).unwrap(),
            AgentLabels::default()
        );
    }

    fn labels_with_name(name: &str) -> AgentLabels {
        AgentLabels {
            name: Some(name.to_owned()),
            ..AgentLabels::default()
        }
    }

    #[test]
    fn tokens_round_trip() {
        let labels = AgentLabels {
            name: Some("Head".into()),
            group: Some("ops/daily".into()),
            layer: Some("back".into()),
            role: Some("head".into()),
            lead: true,
            pinned: true,
        };
        let tokens = tokens(&labels);
        assert_eq!(from_tokens(&tokens), labels);
        assert!(tokens
            .iter()
            .all(|(key, _)| ALL_TOKENS.contains(&key.as_str())));
        assert!(super::tokens(&AgentLabels::default()).is_empty());
    }

    #[test]
    fn store_replaces_clears_and_keeps_the_newest() {
        let mut store = AgentLabelStore::default();
        assert!(store.set("s1", labels("a"), 10));
        assert!(!store.set("s1", labels("a"), 11));
        assert!(store.set("s1", labels("b"), 12));
        assert_eq!(store.get("s1"), Some(&labels("b")));
        assert!(store.set("s1", AgentLabels::default(), 13));
        assert_eq!(store.get("s1"), None);
        assert!(!store.set("s1", AgentLabels::default(), 14));

        for index in 0..MAX_SESSIONS {
            store.set(&format!("s{index:04}"), labels("a"), index as u64);
        }
        store.set("newest", labels("a"), 0);
        assert_eq!(store.saved().len(), MAX_SESSIONS);
        assert!(store.get("newest").is_some());
        assert!(store.get("s0000").is_none());
        assert!(store.get("s0001").is_some());
    }

    #[test]
    fn session_keys_are_trimmed_and_checked() {
        assert_eq!(session_key(" abc ").unwrap(), "abc");
        assert!(session_key("  ").is_err());
        assert!(session_key("a\nb").is_err());
    }
}
