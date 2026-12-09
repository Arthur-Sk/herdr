//! Claude agents whose panes closed or whose process exited while the pane
//! stayed, kept by the server so the sidebar's closed group can open them
//! again. Keyed by Claude session id and saved in session.json; the TUI learns
//! that the list changed from a reserved workspace token and reads it with
//! `agent.closed.list`.

use std::collections::BTreeMap;

pub(crate) use crate::api::schema::ClosedAgentInfo;

/// Workspace token whose value changes whenever the list does.
pub(crate) const REVISION_TOKEN: &str = "herdr.closed";
/// How many closed agents are kept, the oldest dropped first.
pub(crate) const KEPT: usize = 100;

#[derive(Debug, Default)]
pub(crate) struct ClosedAgentStore {
    by_session: BTreeMap<String, ClosedAgentInfo>,
    revision: u64,
}

impl ClosedAgentStore {
    pub(crate) fn from_saved(saved: BTreeMap<String, ClosedAgentInfo>) -> Self {
        let mut store = Self {
            by_session: saved,
            revision: 0,
        };
        store.trim();
        store
    }

    pub(crate) fn saved(&self) -> &BTreeMap<String, ClosedAgentInfo> {
        &self.by_session
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn get(&self, session: &str) -> Option<&ClosedAgentInfo> {
        self.by_session.get(session)
    }

    pub(crate) fn contains(&self, session: &str) -> bool {
        self.by_session.contains_key(session)
    }

    /// Keeps `agent` under `session`, replacing an older entry. True when
    /// anything changed.
    pub(crate) fn insert(&mut self, session: String, agent: ClosedAgentInfo) -> bool {
        if self.by_session.get(&session) == Some(&agent) {
            return false;
        }
        self.by_session.insert(session, agent);
        self.trim();
        self.revision += 1;
        true
    }

    pub(crate) fn remove(&mut self, session: &str) -> Option<ClosedAgentInfo> {
        let removed = self.by_session.remove(session);
        if removed.is_some() {
            self.revision += 1;
        }
        removed
    }

    pub(crate) fn clear(&mut self) -> bool {
        if self.by_session.is_empty() {
            return false;
        }
        self.by_session.clear();
        self.revision += 1;
        true
    }

    pub(crate) fn newest_first(&self) -> Vec<ClosedAgentInfo> {
        let mut agents = self.by_session.iter().collect::<Vec<_>>();
        agents.sort_by_key(|(session, agent)| (std::cmp::Reverse(agent.closed_at), *session));
        agents.into_iter().map(|(_, agent)| agent.clone()).collect()
    }

    fn trim(&mut self) {
        while self.by_session.len() > KEPT {
            let Some(oldest) = self
                .by_session
                .iter()
                .min_by_key(|(session, agent)| (agent.closed_at, *session))
                .map(|(session, _)| session.clone())
            else {
                return;
            };
            self.by_session.remove(&oldest);
        }
    }
}

/// The Claude session a resume command names: what follows `--resume` or `-r`.
pub(crate) fn session_of_argv(argv: &[String]) -> Option<&str> {
    argv.windows(2)
        .find(|pair| pair[0] == "--resume" || pair[0] == "-r")
        .map(|pair| pair[1].as_str())
        .filter(|session| !session.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(session: &str, closed_at: u64) -> ClosedAgentInfo {
        ClosedAgentInfo {
            pane_id: "w1:p1".into(),
            workspace_id: "w1".into(),
            title: format!("title {session}"),
            cwd: "/repo".into(),
            argv: vec!["claude-cc".into(), "--resume".into(), session.into()],
            closed_at,
        }
    }

    #[test]
    fn keeps_the_newest_hundred_and_counts_changes() {
        let mut store = ClosedAgentStore::default();
        assert!(store.insert("a".into(), agent("a", 5)));
        assert!(!store.insert("a".into(), agent("a", 5)));
        assert_eq!(store.revision(), 1);
        for index in 0..KEPT {
            store.insert(format!("s{index:03}"), agent("s", 10 + index as u64));
        }
        assert_eq!(store.saved().len(), KEPT);
        assert!(!store.contains("a"), "the oldest goes first");
        assert_eq!(
            store.newest_first().first().map(|agent| agent.closed_at),
            Some(10 + KEPT as u64 - 1)
        );
        let revision = store.revision();
        assert!(store.remove("s000").is_some());
        assert!(store.remove("s000").is_none());
        assert!(store.clear());
        assert!(!store.clear());
        assert_eq!(store.revision(), revision + 2);
    }

    #[test]
    fn the_session_follows_the_resume_flag() {
        let argv = |parts: &[&str]| {
            parts
                .iter()
                .map(|part| (*part).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            session_of_argv(&argv(&["claude-cc", "--model", "x", "--resume", "abc"])),
            Some("abc")
        );
        assert_eq!(
            session_of_argv(&argv(&["claude", "-r", "abc"])),
            Some("abc")
        );
        assert_eq!(session_of_argv(&argv(&["claude"])), None);
        assert_eq!(session_of_argv(&argv(&["claude", "--resume", " "])), None);
    }
}
