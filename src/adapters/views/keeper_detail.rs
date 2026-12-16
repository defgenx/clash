//! One keeper: who it is, what wakes it, its latest calls. Contract:
//! `docs/keepers.md`.

use crate::adapters::views::keepers::{ago, keeper_keys};
use crate::adapters::views::{DetailView, Keybinding, Section};
use crate::application::activity;
use crate::application::autonomy::{self, Autonomy};
use crate::application::keeper_report;
use crate::application::proposals::{self, Proposal};
use crate::application::state::AppState;
use crate::domain::entities::AgentKind;
use crate::domain::keeper::{CallState, KeeperView};

pub struct KeeperDetailView;

fn glyph(state: CallState) -> &'static str {
    match state {
        CallState::Pending => "…",
        CallState::Sent => "✓",
        CallState::Skipped => "⊘",
        CallState::Missed => "⏰",
    }
}

/// The proposal a detail view was opened on (its row id carries
/// `proposals::ROW_PREFIX`).
fn proposal(state: &AppState) -> Option<&Proposal> {
    let id = state
        .nav
        .current()
        .context
        .as_deref()?
        .strip_prefix(proposals::ROW_PREFIX)?;
    state.store.proposals.iter().find(|p| p.id == id)
}

/// A proposal, read-only: who asked, why, what it would be. It is created
/// in the desktop app, whose editor opens on it pre-filled.
fn proposal_sections(p: &Proposal) -> Vec<Section> {
    let by = if p.by.is_empty() {
        "you"
    } else {
        p.by.as_str()
    };
    let mut s = Section::new("Proposal")
        .row("Kind", &p.kind)
        .row("By", by)
        .row("Why", &p.why);
    for n in &p.notes {
        s = s.row("Note", n);
    }
    s = s.row(
        "Create it",
        if p.kind == "start" {
            "in the clash desktop app: its inbox, or the TEAMS section"
        } else {
            "in the clash desktop app: its inbox, or the KEEPERS / TEAMS section"
        },
    );
    let mut what = Section::new(match p.kind.as_str() {
        "team" => "Team",
        "start" => "Team start",
        _ => "Keeper",
    });
    if let Some(k) = &p.keeper {
        what = what
            .row("Works in", &k.cwd)
            .row("Agent", &k.agent)
            .row("Autonomy", &k.autonomy);
        for w in &k.wakes {
            what = what.row("Wakes", &crate::application::keeper::describe_wake(&w.on));
        }
    }
    if let Some(t) = &p.team {
        for r in &t.roles {
            what = what.row(&r.name, &r.description);
        }
    }
    if let Some(t) = &p.start {
        what = what
            .row("Preset", &t.preset)
            .row("Works in", &t.cwd)
            .row("Asks", &t.text);
    }
    let mut charter = Section::new("Charter");
    for line in p.charter.lines().filter(|l| !l.trim().is_empty()).take(40) {
        charter = charter.row("", line);
    }
    vec![s, what, charter]
}

/// Steps the Run section lists (the newest).
const RUN_STEPS: usize = 12;

/// Its latest run: how it stands, what woke it, its steps, plan and answer
/// (`application::activity`; the desktop's run panel shows the same).
fn run_section(v: &KeeperView, running: bool) -> Section {
    let mut s = Section::new("Run");
    let Some(r) = v.runs.last() else {
        return s.row("", "none yet — when a call wakes it, its steps show here");
    };
    let status = activity::run_status(r, running);
    let when = if status == "working" {
        format!("since {}", ago(r.started_at))
    } else {
        ago(r.ended_at)
    };
    s = s.row("Status", &format!("{status} · {when}"));
    let call = v.calls.iter().find(|c| c.id == r.call_id);
    s = s.row(
        "Asked",
        &call.map_or_else(
            || r.prompt.lines().next().unwrap_or("").to_string(),
            |c| c.text.clone(),
        ),
    );
    s = s.row("Now", &activity::run_line(r, running));
    if r.skipped + r.steps.len() > RUN_STEPS {
        s = s.row(
            "",
            &format!("… {} earlier steps", r.skipped + r.steps.len() - RUN_STEPS),
        );
    }
    let from = r.steps.len().saturating_sub(RUN_STEPS);
    for (i, st) in r.steps.iter().enumerate().skip(from) {
        let current = status == "working" && i + 1 == r.steps.len();
        let verb = if current { &st.doing } else { &st.done };
        let mark = if st.failed {
            "✗"
        } else if current {
            "◐"
        } else {
            "·"
        };
        s = s.row(mark, &format!("{verb} {}", st.what));
    }
    if !r.todos.is_empty() {
        let done = r.todos.iter().filter(|t| t.state == "done").count();
        s = s.row("Plan", &format!("{done} of {} done", r.todos.len()));
        for t in &r.todos {
            let mark = match t.state.as_str() {
                "done" => "✓",
                "in-progress" => "◐",
                _ => "○",
            };
            s = s.row(mark, &t.text);
        }
    }
    if !r.started.is_empty() {
        s = s.row("Started", &r.started.join(", "));
    }
    if !r.answer.is_empty() && status == "finished" {
        for (i, line) in r
            .answer
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(8)
            .enumerate()
        {
            s = s.row(if i == 0 { "Answer" } else { "" }, line);
        }
    }
    s
}

/// Runs the Results section lists (the newest).
const RESULT_RUNS: usize = 6;

/// What its latest runs achieved, newest first: each run in a line, then
/// one line per thing it acted on (`application::keeper_report`; the
/// desktop's *What it did* shows the same).
fn results_section(v: &KeeperView) -> Section {
    let mut s = Section::new("What it did");
    if v.outcomes.is_empty() {
        return s.row("", "nothing yet — each run's results show here");
    }
    for o in v.outcomes.iter().take(RESULT_RUNS) {
        let line = if o.line.is_empty() {
            &o.status
        } else {
            &o.line
        };
        s = s.row(&ago(o.at), &format!("{} — {line}", o.woke));
        for r in &o.results {
            s = s.row("", &keeper_report::result_line(r));
        }
    }
    s
}

impl DetailView for KeeperDetailView {
    fn title(state: &AppState) -> String {
        if let Some(p) = proposal(state) {
            return format!("✦ Proposed {} {}", p.kind, p.name());
        }
        match state.current_keeper() {
            Some(v) => format!("◉ Keeper {}", v.keeper.name),
            None => "Keeper".to_string(),
        }
    }

    fn sections(state: &AppState) -> Vec<Section> {
        if let Some(p) = proposal(state) {
            return proposal_sections(p);
        }
        let Some(v) = state.current_keeper() else {
            return vec![Section::new("Keeper").row("", "That keeper no longer exists")];
        };
        let k = &v.keeper;
        let row = state.store.keeper_rows.iter().find(|r| r.id == k.id);
        let mut info = Section::new("Keeper");
        if !v.about.is_empty() {
            info = info.row("What it is for", &v.about);
        }
        info = info
            .row("Id", &k.id)
            .row("State", row.map(|r| r.state).unwrap_or(""))
            .row("Works in", &k.cwd)
            .row("Agent", row.map(|r| r.agent.as_str()).unwrap_or(&k.agent));
        if let Some(level) = Autonomy::parse(&k.autonomy) {
            let kind = AgentKind::parse(&k.agent);
            let m = autonomy::mapping(kind, level);
            let nearest = if m.exact { "" } else { ", the nearest it has" };
            info = info
                .row(
                    "Autonomy",
                    &format!(
                        "{} — {} on {}{nearest}",
                        level.label(),
                        m.native,
                        kind.as_str()
                    ),
                )
                .row("", level.detail());
        }
        info = info.row("Home", &v.home);
        if let Some(r) = row {
            info = info.row(
                "Today",
                &match r.daily_limit {
                    Some(n) => format!("{} of {n} calls", r.calls_today),
                    None => format!("{} calls, no limit", r.calls_today),
                },
            );
        }
        if !k.report.is_empty() {
            info = info.row(
                "Replies to",
                &crate::application::keeper::report_label(&k.report),
            );
        }
        if !k.skill.is_empty() {
            info = info.row("Your calls run", &k.skill);
        }
        if k.wakes
            .iter()
            .any(|w| matches!(w.on, crate::domain::keeper::WakeOn::Slack { .. }))
        {
            info = info.row("Slack replies", &state.store.keepers_slack);
        }
        if k.propose {
            info = info.row("Proposes", "may file draft workflow items");
        }
        if !k.rules.is_empty() {
            info = info.row("Standing rules", &k.rules.len().to_string());
        }
        if !v.rule_proposals.is_empty() {
            info = info.row(
                "Proposed rules",
                &format!(
                    "{} waiting for you — accept or decline in the desktop app",
                    v.rule_proposals.len()
                ),
            );
        }
        info = info.row(
            "Notebook",
            &crate::application::keeper::notebook_line(v.notebook_bytes, v.marks),
        );
        info = info
            .row(
                "Accepts calls from",
                &crate::application::keeper_bus::accepts_label(&k.accepts),
            )
            .row(
                "May tell",
                crate::application::keeper_bus::tell_label(&k.tell),
            )
            .row(
                "May start",
                &crate::application::keeper_bus::start_label(k, v.starts_running, v.starts_waiting),
            )
            .row(
                "Posts reviews",
                crate::application::keeper_bus::review_label(k),
            );
        let mut wakes = Section::new("Wakes");
        if k.wakes.is_empty() {
            wakes = wakes.row("", "none — it works when you call it");
        }
        for (w, text) in k.wakes.iter().zip(&v.wakes) {
            let mut line = text.clone();
            if !w.skill.is_empty() {
                line.push_str(&format!(" · runs {}", w.skill));
            }
            if let Some(next) = v.next.get(&w.id) {
                line.push_str(&format!(" · next {next}"));
            }
            if !w.enabled {
                line.push_str(" · off");
            }
            wakes = wakes.row("", &line);
        }
        let running = state
            .store
            .sessions
            .iter()
            .any(|s| s.keeper.as_deref() == Some(k.id.as_str()) && s.is_running);
        let run = run_section(v, running);
        let mut calls = Section::new("Calls");
        if v.calls.is_empty() {
            calls = calls.row("", "none yet");
        }
        for c in v.calls.iter().take(20) {
            let mut line = format!("{} {}", glyph(c.state), c.source);
            if !c.reason.is_empty() {
                line.push_str(&format!(" · {}", c.reason));
            }
            if !c.note.is_empty() {
                line.push_str(&format!(" — {}", c.note));
            }
            if !c.replied.is_empty() {
                line.push_str(&format!(" · reply {}", c.replied));
            }
            if let Some(r) = v.runs.iter().find(|r| r.call_id == c.id) {
                line.push_str(&format!(" → {}", activity::run_status(r, running)));
            }
            calls = calls.row(&ago(c.at), &line);
        }
        vec![info, results_section(v), run, wakes, calls]
    }

    fn context_keybindings() -> Vec<Keybinding> {
        keeper_keys(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::nav::ViewKind;
    use crate::domain::keeper::Keeper;

    #[test]
    fn the_keeper_says_first_what_it_is_for() {
        let mut state = AppState::new();
        state.store.keepers = vec![KeeperView {
            keeper: Keeper {
                id: "ci".into(),
                name: "CI".into(),
                ..Default::default()
            },
            about: "Says why CI broke on my PRs".into(),
            ..Default::default()
        }];
        state.nav.push(ViewKind::KeeperDetail, Some("ci".into()));
        let info = &KeeperDetailView::sections(&state)[0];
        assert_eq!(
            info.rows[0],
            (
                "What it is for".to_string(),
                "Says why CI broke on my PRs".to_string()
            )
        );
    }
}
