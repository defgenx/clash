//! Keepers and team presets a session proposes (`clash keeper propose`,
//! `clash team propose`, taught by the `clash-automate` skill). Pure: what a
//! draft may say, what clash changes in it, and the limits. Nothing a
//! proposal holds runs until a human saves it from the desktop editor —
//! a session must not be able to give itself a schedule, an autonomy level
//! or the right to start sessions. Contract: `docs/keepers.md` → *Proposed
//! by a session*.

use crate::application::autonomy::Autonomy;
use crate::application::teams::TeamPreset;
use crate::application::{keeper, teams};
use crate::domain::entities::AgentKind;
use crate::domain::keeper::Keeper;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Proposals waiting at once; a session past it is told to wait.
pub const MAX_PENDING: usize = 12;
/// The longest charter a proposal carries.
pub const MAX_CHARTER: usize = 20_000;
const MAX_WHY: usize = 600;

/// One proposal: what was asked for, by whom, and why. `kind` is `keeper`,
/// `team` (a preset) or `start` (a run of an existing preset); the matching
/// draft is set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub kind: String,
    pub at: i64,
    /// Who proposed it, in words (`session Review bot`, `you`).
    pub by: String,
    /// The proposing session's id; empty from a terminal of yours.
    pub by_session: String,
    pub why: String,
    pub keeper: Option<Keeper>,
    /// The keeper's charter, written when it is created.
    pub charter: String,
    pub team: Option<TeamPreset>,
    pub start: Option<TeamStart>,
    /// What clash changed in the draft, in words.
    pub notes: Vec<String>,
}

/// A team a session asks to have started (`clash team request`): which
/// preset, where, and what its lead is asked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TeamStart {
    pub preset: String,
    pub cwd: String,
    pub text: String,
}

/// The longest request a team start carries — a preset prompt's limit.
pub const MAX_START_TEXT: usize = 16 * 1024;

impl Proposal {
    /// The name it would have.
    pub fn name(&self) -> &str {
        match (&self.keeper, &self.team, &self.start) {
            (Some(k), _, _) => &k.name,
            (_, Some(t), _) => &t.name,
            (_, _, Some(s)) => &s.preset,
            _ => "",
        }
    }
}

/// A keeper draft as a session writes it: `keeper.json`'s fields, plus
/// `charter` (markdown) and `why`. Returns the proposal's body (no id, time
/// or proposer yet) or why the draft cannot be proposed.
pub fn keeper_draft(json: &str) -> Result<Proposal, String> {
    let mut v: Value = serde_json::from_str(json).map_err(|e| format!("not a JSON object: {e}"))?;
    let obj = v.as_object_mut().ok_or("not a JSON object")?;
    let charter = take_text(obj, "charter");
    let why = take_text(obj, "why");
    let mut k: Keeper = serde_json::from_value(v).map_err(|e| format!("not a keeper: {e}"))?;
    let mut notes = Vec::new();
    // What only clash sets: a proposal is a new keeper, not yet running.
    k.id = String::new();
    k.session_id = String::new();
    k.created_at = 0;
    if k.paused {
        k.paused = false;
    }
    if Autonomy::parse(&k.autonomy) == Some(Autonomy::Full) {
        k.autonomy = Autonomy::Auto.as_str().to_string();
        notes.push("It asked for full autonomy (no checks at all); it is proposed at Auto — raise it yourself if you mean it.".into());
    }
    let k = keeper::normalize(k)?;
    let charter = charter.trim().to_string();
    if charter.is_empty() {
        return Err("a keeper proposal needs a charter: what it is for, the steps it runs each time, and what it never does".into());
    }
    if charter.chars().count() > MAX_CHARTER {
        return Err(format!(
            "its charter is longer than {MAX_CHARTER} characters"
        ));
    }
    if k.wakes.is_empty() {
        notes.push("It has no wake: it works only when called.".into());
    }
    if k.may_review {
        notes.push(
            "It may post pull-request reviews, approvals and change requests included.".into(),
        );
    }
    if k.may_clean {
        notes.push(
            "It may delete build output, caches, unused worktrees and Docker leftovers.".into(),
        );
    }
    if k.may_start {
        notes.push(format!(
            "It may start sessions ({}).",
            crate::application::keeper_bus::starts_words(&k)
        ));
        if k.start_team == crate::application::teams::AUTO_TEAM {
            notes.push("It decides per job whether one runs as a team.".into());
        } else if !k.start_team.is_empty() {
            notes.push(format!("They run as the {} team.", k.start_team));
        }
    }
    Ok(Proposal {
        kind: "keeper".into(),
        why: clip(&why, MAX_WHY),
        keeper: Some(k),
        charter,
        notes,
        ..Default::default()
    })
}

/// A team preset draft: `team.json`'s fields plus `why`. Its id comes from
/// its name when it names none.
pub fn team_draft(json: &str) -> Result<Proposal, String> {
    let mut v: Value = serde_json::from_str(json).map_err(|e| format!("not a JSON object: {e}"))?;
    let obj = v.as_object_mut().ok_or("not a JSON object")?;
    let why = take_text(obj, "why");
    let mut p: TeamPreset =
        serde_json::from_value(v).map_err(|e| format!("not a team preset: {e}"))?;
    if p.id.trim().is_empty() {
        p.id = crate::application::ids::slugify(&p.name, 40);
    }
    let p = teams::validated(&p)?;
    Ok(Proposal {
        kind: "team".into(),
        why: clip(&why, MAX_WHY),
        team: Some(p),
        ..Default::default()
    })
}

/// A request to start the `preset` team in `cwd` (absolute), its lead asked
/// `text`.
pub fn start_draft(preset: &str, cwd: &str, text: &str, why: &str) -> Result<Proposal, String> {
    let preset = preset.trim().to_ascii_lowercase();
    if !teams::valid_id(&preset) {
        return Err(format!("{preset:?} is not a team preset id"));
    }
    let cwd = cwd.trim();
    if !cwd.starts_with('/') {
        return Err("the folder must be an absolute path".into());
    }
    let text = text.trim();
    if text.is_empty() {
        return Err("say what the team should do".into());
    }
    if text.len() > MAX_START_TEXT {
        return Err(format!(
            "the request is longer than {} KB",
            MAX_START_TEXT / 1024
        ));
    }
    Ok(Proposal {
        kind: "start".into(),
        why: clip(why, MAX_WHY),
        start: Some(TeamStart {
            preset,
            cwd: cwd.to_string(),
            text: text.to_string(),
        }),
        ..Default::default()
    })
}

/// Where a new proposal goes among those waiting: replacing the one of the
/// same kind and name the same proposer filed (a session revising its own
/// draft), else added — unless [`MAX_PENDING`] are waiting already.
pub fn place(pending: &[Proposal], new: &Proposal) -> Result<Option<String>, String> {
    let same = pending.iter().find(|p| {
        p.kind == new.kind
            && p.by_session == new.by_session
            && p.name().eq_ignore_ascii_case(new.name())
    });
    if let Some(p) = same {
        return Ok(Some(p.id.clone()));
    }
    if pending.len() >= MAX_PENDING {
        return Err(format!(
            "{MAX_PENDING} proposals are waiting already — wait until they are reviewed in the clash desktop app"
        ));
    }
    Ok(None)
}

/// The id a TUI row carries for a proposal: never a keeper id (those are
/// slugs), so a row can tell the two apart.
pub const ROW_PREFIX: &str = "proposal:";

/// A proposal as a row of the TUI's Keepers table, after the keepers: it is
/// reviewed and created in the desktop app.
pub fn keeper_row(p: &Proposal) -> keeper::KeeperRow {
    let wakes = p
        .keeper
        .as_ref()
        .map(|k| {
            k.wakes
                .iter()
                .map(|w| keeper::describe_wake(&w.on))
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();
    keeper::KeeperRow {
        id: format!("{ROW_PREFIX}{}", p.id),
        name: p.name().to_string(),
        state: "proposed",
        agent: p
            .keeper
            .as_ref()
            .map_or_else(|| AgentKind::default().as_str().into(), |k| k.agent.clone()),
        wakes: match p.kind.as_str() {
            "team" => "a team preset".into(),
            "start" => "a team start".into(),
            _ => wakes,
        },
        calls_today: 0,
        daily_limit: None,
        next: String::new(),
        now: format!(
            "✦ by {} — create it in the desktop app",
            if p.by.is_empty() { "you" } else { &p.by }
        ),
        now_at: p.at,
    }
}

fn take_text(obj: &mut serde_json::Map<String, Value>, key: &str) -> String {
    match obj.remove(key) {
        Some(Value::String(s)) => s,
        _ => String::new(),
    }
}

fn clip(s: &str, max: usize) -> String {
    crate::application::text::truncate(s.trim(), max, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_start_names_an_existing_shape_and_says_what_to_do() {
        let p = start_draft(" Review-Panel ", "/w/repo", "  Review PR 12. ", "you asked").unwrap();
        assert_eq!(p.kind, "start");
        assert_eq!(p.name(), "review-panel");
        let s = p.start.as_ref().unwrap();
        assert_eq!(
            (s.cwd.as_str(), s.text.as_str()),
            ("/w/repo", "Review PR 12.")
        );
        assert!(start_draft("../x", "/w", "go", "").is_err());
        assert!(start_draft("crew", "repo", "go", "").is_err());
        assert!(start_draft("crew", "/w", "  ", "").is_err());
        assert!(start_draft("crew", "/w", &"x".repeat(MAX_START_TEXT + 1), "").is_err());
        assert_eq!(keeper_row(&p).wakes, "a team start");
    }

    const KEEPER: &str = r##"{
        "name": "Review requests",
        "cwd": "/w",
        "agent": "claude",
        "autonomy": "full",
        "id": "taken",
        "sessionId": "s-1",
        "paused": true,
        "mayStart": true,
        "parallelStarts": 4,
        "wakes": [{"on": {"kind": "every", "minutes": 30}, "prompt": "Run the sweep."}],
        "charter": "# Review requests\n\nI start reviews.\n",
        "why": "You asked for every review request to get a review session."
    }"##;

    #[test]
    fn a_keeper_draft_is_new_capped_at_auto_and_carries_its_charter() {
        let p = keeper_draft(KEEPER).unwrap();
        let k = p.keeper.as_ref().unwrap();
        assert_eq!(p.kind, "keeper");
        assert_eq!(
            (k.id.as_str(), k.session_id.as_str(), k.paused),
            ("", "", false),
            "clash's own fields are cleared"
        );
        assert_eq!(k.autonomy, "auto");
        assert!(p.notes[0].contains("full autonomy"));
        assert!(p.notes.iter().any(|n| n.contains("at most 4 at once")));
        assert_eq!(p.charter, "# Review requests\n\nI start reviews.");
        assert_eq!(k.wakes[0].id, "w1", "the keeper's own rules ran");
        assert_eq!(p.name(), "Review requests");
    }

    #[test]
    fn a_keeper_draft_is_refused_with_the_reason() {
        assert!(keeper_draft("[]")
            .unwrap_err()
            .contains("not a JSON object"));
        let no_charter = KEEPER.replace(
            r##""charter": "# Review requests\n\nI start reviews.\n","##,
            "",
        );
        assert!(keeper_draft(&no_charter)
            .unwrap_err()
            .contains("needs a charter"));
        let no_cwd = KEEPER.replace(r#""cwd": "/w","#, "");
        assert_eq!(
            keeper_draft(&no_cwd).unwrap_err(),
            "A keeper needs a folder to work in"
        );
        let wake = KEEPER.replace(r#""kind": "every""#, r#""kind": "nope""#);
        assert_eq!(keeper_draft(&wake).unwrap_err(), "Unknown wake kind");
    }

    #[test]
    fn a_team_draft_gets_an_id_from_its_name_and_the_presets_rules() {
        let json = r#"{"name": "PR review", "scope": "project", "project": "/w",
            "roles": [{"name": "security", "description": "Security review", "instructions": "Look for holes."},
                      {"name": "tests", "description": "Test review", "instructions": "Check the tests."}],
            "why": "Large PRs."}"#;
        let p = team_draft(json).unwrap();
        let t = p.team.as_ref().unwrap();
        assert_eq!(
            (t.id.as_str(), t.roles.len(), p.why.as_str()),
            ("pr-review", 2, "Large PRs.")
        );
        let bad = r#"{"name": "Empty", "roles": []}"#;
        assert!(team_draft(bad).is_err(), "a preset with no role is refused");
    }

    #[test]
    fn a_proposal_is_a_row_the_tui_tells_apart() {
        let mut p = keeper_draft(KEEPER).unwrap();
        p.id = "p1".into();
        p.by = "session Bot".into();
        let row = keeper_row(&p);
        assert_eq!(
            (row.id.as_str(), row.state, row.name.as_str()),
            ("proposal:p1", "proposed", "Review requests")
        );
        assert_eq!(row.wakes, "every 30 min");
        assert!(row.now.contains("by session Bot"));
    }

    #[test]
    fn a_revision_replaces_the_proposers_own_draft_and_the_queue_is_bounded() {
        let mut first = keeper_draft(KEEPER).unwrap();
        first.id = "p1".into();
        first.by_session = "s9".into();
        let mut again = first.clone();
        again.id = String::new();
        assert_eq!(
            place(std::slice::from_ref(&first), &again),
            Ok(Some("p1".into()))
        );
        again.by_session = "other".into();
        assert_eq!(
            place(std::slice::from_ref(&first), &again),
            Ok(None),
            "someone else's is not replaced"
        );
        let full: Vec<Proposal> = (0..MAX_PENDING)
            .map(|i| Proposal {
                id: format!("p{i}"),
                kind: "team".into(),
                ..Default::default()
            })
            .collect();
        assert!(place(&full, &again)
            .unwrap_err()
            .contains("waiting already"));
    }
}
