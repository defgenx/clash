//! The Keepers table (`:keepers`). Rows are `application::keeper::KeeperRow`;
//! contract: `docs/keepers.md`.

use ratatui::style::Style;
use ratatui::widgets::Cell;

use crate::adapters::tui::theme;
use crate::adapters::views::{ColumnDef, Keybinding, TableView};
use crate::application::keeper::KeeperRow;
use crate::application::state::AppState;

pub struct KeepersTable;

/// How long since `ms` (epoch millis), from the clock now.
pub fn ago(ms: i64) -> String {
    crate::application::time_words::ago_ms(ms, chrono::Utc::now().timestamp_millis())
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
        match item.daily_limit {
            Some(n) => format!("{}/{n}", item.calls_today),
            None => format!("{}/∞", item.calls_today),
        },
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
        "waiting for you" | "paused" | "holding calls" => theme::STATUS_PROMPTING,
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
        Keybinding::new("p", "Pause / resume: nothing wakes it"),
        Keybinding::new("h", "Hold its calls / resume: they wait for you"),
        Keybinding::new("x", "Cancel its next waiting call"),
        Keybinding::new(
            "X",
            "Clear every waiting call, start request, result that needs you and skipped call",
        ),
        Keybinding::new("S", "Stop its run and clear what is waiting"),
        Keybinding::new("r", "Run its failed or stopped call again"),
        Keybinding::new("e", "Edit its charter"),
        Keybinding::new("E", "Open its notebook"),
    ]);
    keys
}
