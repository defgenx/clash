//! The Keepers table (`:keepers`). Rows are `application::keeper::KeeperRow`;
//! contract: `docs/keepers.md`.

use ratatui::style::Style;
use ratatui::widgets::Cell;

use crate::adapters::views::{ColumnDef, Keybinding, TableView};
use crate::application::keeper::KeeperRow;
use crate::application::state::AppState;
use crate::infrastructure::tui::theme;

pub struct KeepersTable;

/// `5 min ago`, `3 h ago` — how long since `ms` (epoch millis).
pub fn ago(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let s = ((chrono::Utc::now().timestamp_millis() - ms) / 1000).max(0);
    match s {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

fn texts(item: &KeeperRow) -> Vec<String> {
    let last = match (item.now.is_empty(), item.now_at) {
        (true, _) => "—".to_string(),
        (false, 0) => item.now.clone(),
        (false, at) => format!("{} ({})", item.now, ago(at)),
    };
    vec![
        item.name.clone(),
        item.state.to_string(),
        item.wakes.clone(),
        format!("{}/{}", item.calls_today, item.daily_limit),
        if item.next.is_empty() {
            "—".to_string()
        } else {
            item.next.clone()
        },
        last,
    ]
}

fn state_color(state: &str) -> ratatui::style::Color {
    match state {
        "working" => theme::STATUS_THINKING,
        "awake, idle" | "finished" => theme::STATUS_RUNNING,
        "failed" => theme::ERROR_COLOR,
        "proposed" => theme::STATUS_STARTING,
        "waiting for you" | "paused" => theme::STATUS_PROMPTING,
        "call due" | "waking up" => theme::STATUS_WAITING,
        _ => theme::STATUS_IDLE,
    }
}

impl TableView for KeepersTable {
    type Item = KeeperRow;

    fn columns() -> Vec<ColumnDef> {
        vec![
            ColumnDef::flex("NAME", 4, 24),
            ColumnDef::flex("STATE", 5, 16),
            ColumnDef::flex("WAKES", 8, 40),
            ColumnDef::flex("TODAY", 5, 8),
            ColumnDef::flex("NEXT", 4, 12),
            ColumnDef::new("NOW / LAST RUN", 40),
        ]
    }

    fn row_texts(item: &KeeperRow, _tick: usize) -> Vec<String> {
        texts(item)
    }

    fn row(item: &KeeperRow, _tick: usize) -> Vec<Cell<'static>> {
        let t = texts(item);
        vec![
            Cell::from(t[0].clone()).style(theme::name_style()),
            Cell::from(t[1].clone()).style(Style::default().fg(state_color(item.state))),
            Cell::from(t[2].clone()).style(Style::default().fg(theme::DESCRIPTION_COLOR)),
            Cell::from(t[3].clone()).style(Style::default().fg(theme::COUNT_COLOR)),
            Cell::from(t[4].clone()).style(Style::default().fg(theme::TEXT_DIM)),
            Cell::from(t[5].clone()).style(Style::default().fg(theme::TEXT_DIM)),
        ]
    }

    fn items(state: &AppState) -> Vec<&KeeperRow> {
        state.store.keeper_rows.iter().collect()
    }

    fn context_keybindings() -> Vec<Keybinding> {
        keeper_keys(true)
    }

    fn empty_message() -> &'static str {
        "No keepers yet. Create one in the desktop app (◉ Keepers); it then runs here too."
    }
}

/// The keys both Keepers views share; `list` adds the list's own.
pub fn keeper_keys(list: bool) -> Vec<Keybinding> {
    let mut keys = Vec::new();
    if list {
        keys.push(Keybinding::new("Enter", "Keeper details and calls"));
    }
    keys.extend([
        Keybinding::new("c", "Call it (delivered at its next idle prompt)"),
        Keybinding::new("a", "Attach to its session"),
        Keybinding::new("p", "Pause / resume its wakes"),
        Keybinding::new("x", "Cancel its next waiting call"),
        Keybinding::new("r", "Run its failed or stopped call again"),
        Keybinding::new("e", "Edit its charter"),
        Keybinding::new("E", "Open its notebook"),
    ]);
    keys
}
