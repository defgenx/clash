//! One keeper: who it is, what wakes it, its latest calls. Contract:
//! `docs/keepers.md`.

use crate::adapters::views::keepers::{ago, keeper_keys};
use crate::adapters::views::{DetailView, Keybinding, Section};
use crate::application::autonomy::{self, Autonomy};
use crate::application::state::AppState;
use crate::domain::entities::AgentKind;
use crate::domain::keeper::CallState;

pub struct KeeperDetailView;

fn glyph(state: CallState) -> &'static str {
    match state {
        CallState::Pending => "…",
        CallState::Sent => "✓",
        CallState::Skipped => "⊘",
        CallState::Missed => "⏰",
    }
}

impl DetailView for KeeperDetailView {
    fn title(state: &AppState) -> String {
        match state.current_keeper() {
            Some(v) => format!("◉ Keeper {}", v.keeper.name),
            None => "Keeper".to_string(),
        }
    }

    fn sections(state: &AppState) -> Vec<Section> {
        let Some(v) = state.current_keeper() else {
            return vec![Section::new("Keeper").row("", "That keeper no longer exists")];
        };
        let k = &v.keeper;
        let row = state.store.keeper_rows.iter().find(|r| r.id == k.id);
        let mut info = Section::new("Keeper")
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
                &format!("{} of {} calls", r.calls_today, r.daily_limit),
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
                &crate::application::keeper_bus::start_label(k, v.starts_today),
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
            calls = calls.row(&ago(c.at), &line);
        }
        vec![info, wakes, calls]
    }

    fn context_keybindings() -> Vec<Keybinding> {
        keeper_keys(false)
    }
}
