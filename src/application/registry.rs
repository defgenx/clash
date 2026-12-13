//! Pure lookups over the session registry (`domain::registry::ClashSession`
//! by key). A session answers to its key, its current conversation and its
//! whole lineage; the file itself is `infrastructure::hooks::registry`.

use std::collections::HashMap;

use crate::application::review_size::RoundModels;
use crate::domain::entities::AgentKind;
use crate::domain::registry::ClashSession;

/// Find a registry entry matching the given session ID (by registry key or claude_session_id).
pub fn find_entry<'a>(
    registry: &'a HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<(&'a String, &'a ClashSession)> {
    registry.get_key_value(session_id).or_else(|| {
        registry
            .iter()
            .find(|(_, v)| v.claude_session_id == session_id)
    })
}

/// Does this entry answer to `session_id` — as its key, as its current
/// conversation, or anywhere in its lineage?
///
/// The three are the same session at different points in its life, and which
/// one a caller holds is an accident of when it was handed the id.
pub fn entry_answers_to(key: &str, entry: &ClashSession, session_id: &str) -> bool {
    key == session_id
        || entry.claude_session_id == session_id
        || entry.previous_ids.iter().any(|p| p == session_id)
}

/// The agent CLI of the entry answering to `session_id` (key, current
/// conversation or lineage); `None` for an id the registry does not know.
pub fn registered_agent(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<AgentKind> {
    entry_for(registry, session_id).map(|(_, v)| v.agent)
}

/// The workflow item (`<project>/<slug>`) that launched `session_id`, under
/// any of its ids.
pub fn registered_workflow_item(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    entry_for(registry, session_id).and_then(|(_, v)| v.workflow_item.clone())
}

/// The keeper `session_id` is, under any of its ids.
pub fn registered_keeper(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    entry_for(registry, session_id).and_then(|(_, v)| v.keeper.clone())
}

/// Who started `session_id` (`keeper:<id>`), under any of its ids.
pub fn registered_started_by(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    entry_for(registry, session_id).and_then(|(_, v)| v.started_by.clone())
}

/// The session preset `session_id` was started from, under any of its ids.
pub fn registered_preset(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    entry_for(registry, session_id).and_then(|(_, v)| v.preset.clone())
}

/// The team preset `session_id` leads, under any of its ids.
pub fn registered_team(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    entry_for(registry, session_id).and_then(|(_, v)| v.team.clone())
}

/// The registry entry answering to `session_id` under any of its ids (key,
/// current conversation or lineage).
pub fn entry_for<'a>(
    registry: &'a HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<(&'a String, &'a ClashSession)> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
}

/// The sized-round model overrides recorded for `session_id`, under any of
/// its ids; empty when it has none.
pub fn registered_round_models(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> RoundModels {
    entry_for(registry, session_id)
        .map(|(_, v)| RoundModels {
            lead: v.lead_model.clone(),
            subagent: v.subagent_model.clone(),
        })
        .unwrap_or_default()
}

/// Was `session_id` (under any of its ids) launched by a workflow?
pub fn is_workflow_session(registry: &HashMap<String, ClashSession>, session_id: &str) -> bool {
    registry
        .iter()
        .any(|(k, v)| v.workflow && entry_answers_to(k, v, session_id))
}

/// Resolve a possibly-stale session ID to the Claude session ID that should
/// actually be resumed. After a `/clear`, the hook re-keys the entry to the
/// new conversation id and records the old id in `previous_ids`; a caller
/// holding the old id (e.g. a persisted GUI workspace pane) would otherwise
/// resume a stale pre-`/clear` transcript. Resolution order: a direct
/// `find_entry` match (current key / claude_session_id), then a `previous_ids`
/// lineage match. Returns `None` when the id is unknown to the registry.
pub fn resolve_resume_id(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    if let Some((_, entry)) = find_entry(registry, session_id) {
        if !entry.claude_session_id.is_empty() {
            return Some(entry.claude_session_id.clone());
        }
    }
    registry
        .values()
        .find(|v| v.previous_ids.iter().any(|p| p == session_id))
        .map(|v| v.claude_session_id.clone())
        .filter(|s| !s.is_empty())
}

/// Every id the entry owning `session_id` answers to — its key, its current
/// conversation and its whole lineage — with `session_id` itself always
/// included.
///
/// Which of those a caller holds is an accident of when it was handed the id,
/// so anything that must suppress a session rather than find it (a kill
/// guard, a dedupe) has to cover all of them: guarding one id lets the same
/// session come straight back under another.
pub fn session_aliases(registry: &HashMap<String, ClashSession>, session_id: &str) -> Vec<String> {
    let mut out = vec![session_id.to_string()];
    let Some((key, entry)) = registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .map(|(k, v)| (k.clone(), v))
    else {
        return out;
    };
    for id in std::iter::once(key)
        .chain(std::iter::once(entry.claude_session_id.clone()))
        .chain(entry.previous_ids.iter().cloned())
    {
        if !id.is_empty() && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Key of the entry answering to `session_id`: an exact key/conversation match
/// first, else the entry holding it in its lineage.
///
/// A live row keeps its PTY's id after a `/clear` or resume fork, and that id
/// lives only in `previous_ids` — `find_entry` alone misses it.
pub fn entry_key_for(registry: &HashMap<String, ClashSession>, session_id: &str) -> Option<String> {
    find_entry(registry, session_id)
        .or_else(|| entry_for(registry, session_id))
        .map(|(k, _)| k.clone())
}
