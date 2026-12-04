//! In-memory data store — caches domain data loaded via repository ports.
//!
//! Lives in the Application layer because it only depends on Domain types
//! and the DataRepository port trait. No filesystem or framework types here.

use std::collections::HashMap;

use crate::domain::entities::{ConversationMessage, Preset, ScratchNote, Session, Subagent};
use crate::domain::error::Result;
use crate::domain::ports::DataRepository;

/// In-memory data store with targeted refresh support.
pub struct DataStore {
    pub sessions: Vec<Session>,
    pub subagents: Vec<Subagent>,
    /// Subagents indexed by parent session ID (for tree view).
    pub subagents_by_session: HashMap<String, Vec<Subagent>>,
    pub conversation: Vec<ConversationMessage>,
    pub conversation_loaded: bool,
    /// Flattened subagents from all sessions.
    pub all_subagents: Vec<Subagent>,
    /// Cached presets (loaded from .clash/presets.json, global config, .superset/config.json).
    pub presets: Vec<Preset>,
    /// Scratch notes (free-form text files under ~/.claude/clash/scratch/).
    pub scratch_notes: Vec<ScratchNote>,
    /// Keepers as the Keepers view lists them (`docs/keepers.md`).
    pub keepers: Vec<crate::domain::keeper::KeeperView>,
    /// Whether keepers run at all (`keepers.enabled`).
    pub keepers_enabled: bool,
    /// The calls a keeper gets a day unless it sets its own.
    pub keepers_daily_calls: u32,
    /// Who posts keepers' Slack replies, in words (`SlackBy::describe`).
    pub keepers_slack: String,
    /// Keepers and teams sessions proposed, waiting for the desktop app
    /// (`application::proposals`); listed after the keepers.
    pub proposals: Vec<crate::application::proposals::Proposal>,
    /// The Keepers table, from `keepers` and `sessions`
    /// (`rebuild_keeper_rows`).
    pub keeper_rows: Vec<crate::application::keeper::KeeperRow>,
    /// The team the Team view's session leads, if any (`docs/teams.md`).
    pub team: Option<crate::application::teams::TeamLive>,
}

impl Default for DataStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DataStore {
    /// Recompute the Keepers table after keepers or sessions changed.
    pub fn rebuild_keeper_rows(&mut self) {
        self.keeper_rows = crate::application::keeper::keeper_rows(
            &self.keepers,
            &self.sessions,
            self.keepers_enabled,
            self.keepers_daily_calls,
        );
        self.keeper_rows.extend(
            self.proposals
                .iter()
                .map(crate::application::proposals::keeper_row),
        );
    }

    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            subagents: Vec::new(),
            subagents_by_session: HashMap::new(),
            conversation: Vec::new(),
            conversation_loaded: false,
            all_subagents: Vec::new(),
            presets: Vec::new(),
            scratch_notes: Vec::new(),
            keepers: Vec::new(),
            keepers_enabled: false,
            keepers_daily_calls: 0,
            keepers_slack: String::new(),
            proposals: Vec::new(),
            keeper_rows: Vec::new(),
            team: None,
        }
    }

    /// Reload the scratch-note list from disk.
    pub fn refresh_scratch_notes(&mut self, backend: &dyn DataRepository) -> Result<()> {
        self.scratch_notes = backend.load_scratch_notes()?;
        Ok(())
    }

    /// Sort sessions by section (Active → Done → Fail), then alphabetically by name.
    ///
    /// Re-sort sessions by section then name. Called after in-memory name
    /// changes so the list stays ordered between merge-based refresh cycles.
    pub fn sort_sessions(&mut self) {
        self.sessions.sort_by(|a, b| {
            let name_key = |s: &Session| s.name.clone().unwrap_or_else(|| s.id.clone());
            a.status
                .section()
                .cmp(&b.status.section())
                .then_with(|| name_key(a).to_lowercase().cmp(&name_key(b).to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    pub fn refresh_subagents(
        &mut self,
        backend: &dyn DataRepository,
        project: &str,
        session_id: &str,
    ) -> Result<()> {
        self.subagents = backend.load_subagents(project, session_id)?;
        Ok(())
    }

    /// Delta-based subagent reloading: only reload subagents for sessions whose
    /// status or subagent_count changed since the last refresh.
    pub fn refresh_changed_subagents(
        &mut self,
        backend: &dyn DataRepository,
        previous_sessions: &[Session],
    ) {
        let old_by_id: HashMap<&str, &Session> = previous_sessions
            .iter()
            .map(|s| (s.id.as_str(), s))
            .collect();

        for session in &self.sessions {
            if session.subagent_count == 0 || session.project.is_empty() {
                self.subagents_by_session.remove(&session.id);
                continue;
            }
            let changed = !old_by_id.get(session.id.as_str()).is_some_and(|old| {
                old.subagent_count == session.subagent_count && old.status == session.status
            });
            if changed {
                if let Ok(subs) = backend.load_subagents(&session.project, &session.id) {
                    if subs.is_empty() {
                        self.subagents_by_session.remove(&session.id);
                    } else {
                        self.subagents_by_session.insert(session.id.clone(), subs);
                    }
                }
            }
        }
        // Remove entries for sessions that no longer exist
        let current_ids: std::collections::HashSet<&str> =
            self.sessions.iter().map(|s| s.id.as_str()).collect();
        self.subagents_by_session
            .retain(|k, _| current_ids.contains(k.as_str()));
        self.rebuild_flat_subagents();
    }

    /// Flatten `subagents_by_session` into `all_subagents` (sorted for stable ordering).
    pub fn rebuild_flat_subagents(&mut self) {
        self.all_subagents.clear();
        for subs in self.subagents_by_session.values() {
            for sa in subs {
                self.all_subagents.push(sa.clone());
            }
        }
        // Sort to ensure deterministic order regardless of HashMap iteration order.
        self.all_subagents
            .sort_by(|a, b| b.last_modified.cmp(&a.last_modified).then(a.id.cmp(&b.id)));
    }

    pub fn find_session(&self, session_id: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == session_id)
    }

    /// Find a subagent by ID, searching both the flat list and the per-session map.
    pub fn find_subagent(&self, agent_id: &str) -> Option<&Subagent> {
        // Check the flat list first (loaded when navigating to Subagents view)
        if let Some(sa) = self.subagents.iter().find(|s| s.id == agent_id) {
            return Some(sa);
        }
        // Fall back to the per-session map (loaded for tree view)
        for subs in self.subagents_by_session.values() {
            if let Some(sa) = subs.iter().find(|s| s.id == agent_id) {
                return Some(sa);
            }
        }
        None
    }

    pub fn load_conversation(
        &mut self,
        backend: &dyn DataRepository,
        project: &str,
        session_id: &str,
    ) -> Result<()> {
        self.conversation = backend.load_conversation(project, session_id)?;
        self.conversation_loaded = true;
        Ok(())
    }

    pub fn load_subagent_conversation(
        &mut self,
        backend: &dyn DataRepository,
        project: &str,
        session_id: &str,
        agent_id: &str,
    ) -> Result<()> {
        self.conversation = backend.load_subagent_conversation(project, session_id, agent_id)?;
        self.conversation_loaded = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::SessionStatus;

    /// Minimal mock that only implements load_sessions for merge tests.
    struct MockBackend {
        sessions: Vec<Session>,
    }

    impl crate::domain::ports::DataRepository for MockBackend {
        fn load_sessions(&self) -> crate::domain::error::Result<Vec<Session>> {
            Ok(self.sessions.clone())
        }
        fn load_subagents(
            &self,
            _project: &str,
            _session_id: &str,
        ) -> crate::domain::error::Result<Vec<Subagent>> {
            Ok(vec![])
        }
        fn load_conversation(
            &self,
            _project: &str,
            _session_id: &str,
        ) -> crate::domain::error::Result<Vec<crate::domain::entities::ConversationMessage>>
        {
            Ok(vec![])
        }
        fn load_subagent_conversation(
            &self,
            _project: &str,
            _session_id: &str,
            _agent_id: &str,
        ) -> crate::domain::error::Result<Vec<crate::domain::entities::ConversationMessage>>
        {
            Ok(vec![])
        }
    }

    #[test]
    fn test_rebuild_flat_subagents() {
        use crate::domain::entities::Subagent;
        let mut store = DataStore::new();
        store.subagents_by_session.insert(
            "s1".to_string(),
            vec![
                Subagent {
                    id: "sa1".to_string(),
                    parent_session_id: "s1".to_string(),
                    ..Default::default()
                },
                Subagent {
                    id: "sa2".to_string(),
                    parent_session_id: "s1".to_string(),
                    ..Default::default()
                },
            ],
        );
        store.subagents_by_session.insert(
            "s2".to_string(),
            vec![Subagent {
                id: "sa3".to_string(),
                parent_session_id: "s2".to_string(),
                ..Default::default()
            }],
        );
        store.rebuild_flat_subagents();
        assert_eq!(store.all_subagents.len(), 3);
    }

    #[test]
    fn test_refresh_changed_subagents_only_reloads_changed() {
        let mut store = DataStore::new();
        store.sessions = vec![
            Session {
                id: "s1".to_string(),
                project: "proj".to_string(),
                subagent_count: 2,
                status: SessionStatus::Running,
                ..Default::default()
            },
            Session {
                id: "s2".to_string(),
                project: "proj".to_string(),
                subagent_count: 1,
                status: SessionStatus::Waiting,
                ..Default::default()
            },
        ];
        // Pre-populate s2 subagents (unchanged)
        store.subagents_by_session.insert(
            "s2".to_string(),
            vec![Subagent {
                id: "sa-existing".to_string(),
                parent_session_id: "s2".to_string(),
                ..Default::default()
            }],
        );

        // Previous: s1 had different status, s2 was the same
        let previous = vec![
            Session {
                id: "s1".to_string(),
                project: "proj".to_string(),
                subagent_count: 2,
                status: SessionStatus::Thinking, // changed
                ..Default::default()
            },
            Session {
                id: "s2".to_string(),
                project: "proj".to_string(),
                subagent_count: 1,
                status: SessionStatus::Waiting, // same
                ..Default::default()
            },
        ];

        let backend = MockBackend { sessions: vec![] };
        store.refresh_changed_subagents(&backend, &previous);

        // s1 was changed → reloaded (MockBackend returns empty → removed)
        assert!(!store.subagents_by_session.contains_key("s1"));
        // s2 was unchanged → kept from before
        assert!(store.subagents_by_session.contains_key("s2"));
        assert_eq!(store.subagents_by_session["s2"][0].id, "sa-existing");
    }
}
