//! The team a session is in: members, the task board and the message
//! timeline — a clash run, or read-only from Claude Code's files
//! (`docs/teams.md`).

use crate::adapters::views::{DetailView, Keybinding, Section};
use crate::application::state::AppState;
use crate::application::teams::{self, TeamLive};

pub struct TeamDetailView;

/// Messages shown, newest last.
const MESSAGES: usize = 30;

/// `HH:MM` of an ISO timestamp, on this machine's clock; the text itself
/// when it is not one.
fn clock(at: &str) -> String {
    clock_in(at, &chrono::Local)
}

fn clock_in<Tz: chrono::TimeZone>(at: &str, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match chrono::DateTime::parse_from_rfc3339(at) {
        Ok(when) => when.with_timezone(zone).format("%H:%M").to_string(),
        Err(_) => at.to_string(),
    }
}

fn team_sections(live: &TeamLive) -> Vec<Section> {
    let mut info = Section::new("Team").row("Name", &live.team.name);
    if let Some(p) = &live.team.preset {
        info = info.row("Preset", p);
    }
    info = info.row(
        "Lead",
        if live.orphaned {
            "gone — its teammates are gone too"
        } else {
            "running"
        },
    );
    if let Some(note) = teams::gone_note(live.gone) {
        info = info.row("Earlier run", &note);
    }
    for n in &live.needs_you {
        info = info.row("Needs you", &n.text);
    }
    let mut members = Section::new("Teammates");
    for m in &live.members {
        let state = match (m.lead, m.is_active) {
            (true, _) => "lead",
            // A clash member's `doing` already says it.
            _ if m.backend_type == "clash" => "",
            (false, Some(true)) => "working",
            (false, Some(false)) => "idle",
            (false, None) => "",
        };
        let mut line = m.agent_type.clone();
        if !m.model.is_empty() {
            line.push_str(&format!(" · {}", m.model));
        }
        if !state.is_empty() {
            line.push_str(&format!(" · {state}"));
        }
        if !m.doing.is_empty() {
            line.push_str(&format!(" — {}", m.doing));
        }
        members = members.row(&m.name, &line);
    }
    let mut tasks = Section::new("Tasks");
    if live.tasks.is_empty() {
        tasks = tasks.row("", "none yet");
    }
    for t in &live.tasks {
        let mut line = format!("[{}] {}", t.status, t.subject);
        if !t.owner.is_empty() {
            line.push_str(&format!(" — {}", t.owner));
        }
        if !t.blocked_by.is_empty() {
            line.push_str(&format!(" (after #{})", t.blocked_by.join(", #")));
        }
        tasks = tasks.row(&format!("#{}", t.id), &line);
    }
    let mut messages = Section::new("Messages");
    if live.messages.is_empty() {
        messages = messages.row("", "none yet");
    }
    let skip = live.messages.len().saturating_sub(MESSAGES);
    for m in live.messages.iter().skip(skip) {
        let text = m.text.lines().next().unwrap_or("");
        let line = if m.event.is_empty() {
            format!("{} → {}: {text}", m.from, m.to)
        } else {
            format!("· {text}")
        };
        messages = messages.row(&clock(&m.at), &line);
    }
    vec![info, members, tasks, messages]
}

impl DetailView for TeamDetailView {
    fn title(state: &AppState) -> String {
        match &state.store.team {
            Some(live) => format!(
                "Team {}",
                live.team.preset.as_deref().unwrap_or(&live.team.name)
            ),
            None => "Team".to_string(),
        }
    }

    fn sections(state: &AppState) -> Vec<Section> {
        match &state.store.team {
            Some(live) => team_sections(live),
            None => {
                vec![Section::new("Team").row("", "This session is in no team (docs/teams.md)")]
            }
        }
    }

    fn context_keybindings() -> Vec<Keybinding> {
        vec![
            Keybinding::new("a", "Attach to the lead"),
            Keybinding::new("j/k", "Scroll"),
            Keybinding::new("Esc", "Back"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::teams;

    #[test]
    fn a_team_reads_as_teammates_tasks_and_messages() {
        let cfg = teams::parse_config(
            r#"{"name":"session-x","leadSessionId":"L","members":[
                {"name":"team-lead","agentType":"team-lead"},
                {"name":"core","agentType":"crew-core","model":"sonnet","isActive":false}]}"#,
        )
        .unwrap();
        let inbox = teams::parse_inbox(
            r#"[{"from":"core","text":"done\nmore","timestamp":"2026-12-04T10:05:00Z"},
                {"from":"core","text":"{\"type\":\"idle_notification\",\"from\":\"core\"}","timestamp":"2026-12-04T10:06:00Z"}]"#,
        );
        let task = teams::parse_task(
            r#"{"id":"2","subject":"S","owner":"core","status":"pending","blockedBy":["1"]}"#,
        )
        .unwrap();
        let live = teams::live(
            &cfg,
            &[("team-lead".into(), inbox)],
            vec![task],
            Some("crew".into()),
            true,
            &Default::default(),
            &[],
        );
        let s = team_sections(&live);
        let rows = |i: usize| s[i].rows.clone();
        assert!(rows(0).contains(&(
            "Needs you".into(),
            "every teammate is idle with 1 task open".into()
        )));
        assert!(rows(1).contains(&("core".into(), "crew-core · sonnet · idle".into())));
        assert_eq!(
            rows(2),
            [("#2".into(), "[pending] S — core (after #1)".into())]
        );
        assert_eq!(
            rows(3)[0],
            (
                clock("2026-12-04T10:05:00Z"),
                "core → team-lead: done".into()
            )
        );
        assert_eq!(rows(3)[1].1, "· core is idle");
        assert_eq!(clock("yesterday"), "yesterday");
        // A time is shown where the reader is, not in UTC.
        let paris = chrono::FixedOffset::east_opt(3600).unwrap();
        assert_eq!(clock_in("2026-12-04T23:30:00Z", &paris), "00:30");
        assert_eq!(clock_in("2026-12-04T10:05:00+02:00", &paris), "09:05");
    }
}
