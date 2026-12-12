use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use super::centered::centered_rect;

use crate::adapters::tui::theme;

/// A single step in the guided tour.
pub struct TourStep {
    pub title: &'static str,
    pub body: &'static [&'static str],
    /// Key hints shown in bold for this step.
    pub keys: &'static [(&'static str, &'static str)],
}

/// All tour steps.
pub const TOUR_STEPS: &[TourStep] = &[
    TourStep {
        title: "Welcome to clash",
        body: &[
            "clash is a terminal UI for managing Claude Code and OMP sessions.",
            "",
            "This guided tour will walk you through the main features.",
            "You can restart it anytime with  :tour",
        ],
        keys: &[],
    },
    TourStep {
        title: "Sessions View",
        body: &[
            "The Sessions view is your home screen. It shows every session across all your projects.",
            "",
            "Sessions are grouped into four sections: Active (working), Done (idle/stashed), Fail (errored), and External — wild claude processes started outside clash, kept at the bottom so they don't interleave with clash-managed rows.",
            "Within each section, sessions are sorted alphabetically by name for stable ordering.",
            "Press  A  to cycle through showing only one section at a time.",
            "",
            "Each row shows the session's status, project, summary, active agents, git branch, and worktree (⊟ project/name).",
            "",
            "Status indicators:",
        ],
        keys: &[
            ("PROMPTING", "The agent needs your approval (tool use)"),
            ("WAITING", "The agent is waiting for your text input"),
            ("BACKGROUND", "At its prompt, with shells, tasks or teammates still running"),
            ("THINKING", "The agent is reasoning / generating"),
            ("RUNNING", "The agent is actively executing tools"),
            ("STARTING", "Session just spawned"),
            ("IDLE", "Session exited or inactive"),
        ],
    },
    TourStep {
        title: "Navigating Sessions",
        body: &[
            "Use these keys to navigate and manage sessions:",
        ],
        keys: &[
            ("j / k", "Move selection up / down"),
            ("g / G", "Jump to first / last"),
            ("i / Enter", "Inspect session details"),
            ("a", "Attach to a session (live terminal)"),
            ("p", "View git diff for session"),
            ("e", "Open project in IDE"),
            ("o", "Open session in new pane/tab"),
            ("O", "Open ALL running sessions (confirm first)"),
            ("c / n", "Create session (picks from presets if available)"),
            ("s", "Stash / unstash session"),
            ("S", "Stash / unstash ALL sessions"),
            ("R", "Reload a session on the newest binary"),
            ("w", "Open in git worktree"),
            ("d", "Delete selected session"),
            ("D", "Delete ALL sessions"),
            ("Tab", "Expand / collapse subagents"),
            ("A", "Cycle section filter (Active/Done/Fail/External)"),
            ("/", "Filter sessions by text"),
        ],
    },
    TourStep {
        title: "Attaching to Sessions",
        body: &[
            "Press  a  to attach inline — the TUI suspends and you interact with the agent directly. Press  o  to open in a new pane or tab instead (clash stays visible).",
            "",
            "A status bar at the bottom shows the session name, project, and git branch while attached.",
            "",
            "While attached:",
        ],
        keys: &[
            ("Ctrl+B", "Detach / close pane"),
            ("Esc", "Detach (inline only)"),
        ],
    },
    TourStep {
        title: "Queued Follow-ups",
        body: &[
            "You don't have to wait for an agent to finish to tell it what comes next. Press  f  on a session and type the follow-up: clash delivers it to that session the moment it is idle at its input prompt.",
            "",
            "The row shows  \u{29d6}n  while prompts are pending, and a queued prompt is never delivered to a tool-approval question \u{2014} only to the free-form input prompt.",
        ],
        keys: &[
            ("f", "Queue a follow-up for the selected session"),
            ("F", "Cancel one queued follow-up (or all of them)"),
        ],
    },
    TourStep {
        title: "Creating Sessions",
        body: &[
            "Press  c  or  n  to create a new session.",
            "",
            "You'll be prompted for the working directory. The default is where you launched clash. Edit the path or press Enter to accept.",
            "",
            "The last prompt picks the agent: claude (Claude Code) or omp (OMP / oh-my-pi), pre-filled with general.default_agent.",
            "",
            "You can also use the command:",
        ],
        keys: &[
            (":new <path>", "Create session in a specific directory"),
            (":new <path> --name N", "Create it under a name"),
            (":new --agent omp <path>", "Create an OMP session there"),
            (":rename <name>", "Rename session (from detail view)"),
        ],
    },
    TourStep {
        title: "Subagents & Visual Indicators",
        body: &[
            "Sessions that spawn subagents show a  count  in the AGENTS column.",
            "",
            "Press  Tab  to expand a session row and see its subagents inline.",
            "",
            "Status summary and indicators:",
        ],
        keys: &[
            ("3 (1! 2\u{25ce})", "3 agents: 1 prompting, 2 thinking"),
            ("\u{25b6} / \u{25bc}", "Collapsed / expanded subagents"),
            ("\u{229e}", "Session open in external pane/tab"),
            (
                "\u{1f33f}",
                "Wild session — outside clash. Grouped under EXTERNAL section. `a` takes over and attaches (latest conversation, one confirm). `:external` lists them all",
            ),
            ("\u{229f}", "Session in a git worktree"),
        ],
    },
    TourStep {
        title: "Session Detail",
        body: &[
            "Press  Enter  on a session to see its details: full conversation, metadata, and subagent list.",
            "",
            "From Session Detail:",
        ],
        keys: &[
            ("Enter / s", "View subagents table"),
            ("a", "Attach to this session"),
            ("e", "Open project in IDE"),
            ("o", "Open in new pane/tab"),
            ("w", "Open in git worktree"),
            ("d", "Delete this session"),
            ("j / k", "Scroll the detail view"),
        ],
    },
    TourStep {
        title: "Diff View",
        body: &[
            "Press  p  on a session (or  :diff  in command mode) to view its git diff.",
            "",
            "The diff view shows a two-panel layout: a file list on the left and the selected file's diff on the right.",
            "Each file shows its addition/deletion counts. The diff auto-refreshes every ~3 seconds while the session is active.",
        ],
        keys: &[
            ("p", "Open diff from Sessions or Session Detail"),
            (":diff", "Open diff via command mode"),
            ("r", "Refresh diff manually"),
            ("j / k", "Scroll diff content"),
            ("n / p", "Next / previous file"),
            ("Esc", "Go back"),
        ],
    },
    TourStep {
        title: "Scratches",
        body: &[
            "Press  :scratch  (or  :notes ) to open Scratches — an IntelliJ-style tree of free-form notes and folders kept inside clash.",
            "",
            "Each note is a plain text file under ~/.clash/scratch/ by default (configurable), so you can reopen it anytime or edit it outside clash too. Organize them into folders: 'A' makes a folder, new notes land in the selected folder, and Enter expands/collapses folders. Press 'm' to move the selected note or folder into another folder (or back to the root).",
            "",
            "Opening a note shows an editor picker — terminal editors (vim, nvim, emacs, nano…) open in a new pane, GUI editors (VS Code, Cursor, Zed…) launch alongside. (The GUI also reorganizes by drag-and-drop.)",
        ],
        keys: &[
            (":scratch", "Open the Scratches tree"),
            ("a / c / n", "New note (in the selected folder)"),
            ("A", "New folder"),
            ("Enter", "Open a file / expand-collapse a folder"),
            ("e", "Open the selected note in an editor"),
            ("r", "Rename the selected entry"),
            ("m", "Move the selected entry to another folder"),
            ("y", "Copy the path (absolute / relative / file name)"),
            ("d", "Delete the selected entry (folders: recursive)"),
        ],
    },
    TourStep {
        title: "Keepers",
        body: &[
            "Press  :keepers  to list your keepers — sessions with a charter that clash wakes on a schedule, on its own signals, from outside (a webhook, a GitHub comment, a labelled ticket, Slack) or when you call them, and stashes again once idle.",
            "",
            "This TUI runs them as the desktop app does: it delivers their calls at the next idle prompt, wakes the ones asleep, posts their replies and polls GitHub, Linear, Jira and Slack. Only one clash runs keepers at a time. Keepers are made and edited in the desktop app (◉ Keepers); its webhook and workflow proposals need it too.",
        ],
        keys: &[
            (":keepers", "Open the Keepers list"),
            ("Enter", "Its details and latest calls"),
            ("c", "Call it"),
            ("a", "Attach to its session"),
            ("p", "Pause / resume: nothing wakes it"),
            ("h", "Hold its calls / resume: they wait for you"),
            ("x", "Cancel its next waiting call"),
            ("X", "Clear every waiting call, start request, result that needs you and skipped call"),
            ("S", "Stop its run and clear what is waiting"),
            ("r", "Run its failed or stopped call again"),
            ("e / E", "Edit its charter / open its notebook"),
        ],
    },
    TourStep {
        title: "Teams",
        body: &[
            "With  teams.enabled = true  in config.toml, clash runs teams: a lead and one session per role, each on Claude Code, OMP or Hermes, sharing a task board and messages through  clash team . A team preset names its roles; members start when the lead first gives them work.",
            "",
            "Start a preset's lead with  clash team start <id>  (clash team list shows them). On a lead or a member, press  t  for the members, tasks and latest messages. Stashing or reloading a lead pauses its members until the team has work again, and dropping it ends them, so clash asks first. Presets are made and edited in the desktop app.",
        ],
        keys: &[
            ("t", "The selected session's team (read-only)"),
            ("a", "Attach to the lead (team view)"),
            ("Esc", "Back to the session"),
        ],
    },
    TourStep {
        title: "Workflows (GUI)",
        body: &[
            "The clash GUI adds Workflows — an all-in-one plan → review → implement → PR pipeline: launch a planning agent, approve or request changes, annotate the diff with line-level comments, and mark the draft PR ready once validated.",
            "",
            "An item can also skip ahead: start it from a plan you already have (a file, a scratch note, pasted text), or review-only from an existing PR or branch — clash checks the branch out and gives you just the diff-review ⇄ changes-requested loop, no planning phase.",
            "",
            "Items live as plain files under ~/.clash/workflows/ (per-iteration history included), so everything stays consultable from a terminal too. The TUI will grow a read-only view; for now, launch the GUI to use Workflows.",
        ],
        keys: &[],
    },
    TourStep {
        title: "Commands & Filtering",
        body: &[
            "Press  :  to enter command mode. Type a command and press Enter.",
            "",
            "Press  /  to enter filter mode. Type to filter the current table by text. Press  Esc  to clear.",
            "",
            "Press  ?  anytime to see context-sensitive keybindings.",
        ],
        keys: &[
            (":", "Command mode"),
            ("/", "Filter mode"),
            ("?", "Help overlay (scrollable)"),
            (
                ":active / :all / :external",
                "Filter sessions (active / all / wild + external only)",
            ),
            (":update", "Update clash to latest version"),
            ("Esc", "Go back / cancel"),
            ("q", "Quit clash (stashes sessions)"),
        ],
    },
    TourStep {
        title: "Configuration",
        body: &[
            "clash reads one config file, shared with the GUI. Run  clash config --path  to find it.",
            "",
            "Start from  clash config --defaults  — the full annotated file, ready to copy lines out of.",
            "Not sure why a setting isn't applying?  clash config --show-effective  prints the merged",
            "result and names the layer each value came from (default, user, project, environment).",
            "",
            "Edits apply immediately — clash watches the file, so there's no restart. Use  :reload  to",
            "force it. A typo never loses your settings: clash keeps the last good values, shows the",
            "error with its line and column, and refuses to overwrite the file until you fix it.",
        ],
        keys: &[
            (":config", "Show the config file path"),
            (":reload", "Re-read config.toml now"),
            ("clash config --defaults", "Print the annotated defaults"),
            (
                "clash config --show-effective",
                "Print the merged config with per-key provenance",
            ),
            ("clash config --validate", "Check the file and report problems"),
        ],
    },
    TourStep {
        title: "You're ready!",
        body: &[
            "That covers the essentials. Here's a quick cheat sheet:",
            "",
            "  Sessions are your home screen",
            "  a  to attach inline,  e  to open in IDE",
            "  o  to open in pane/tab",
            "  O  to open all running sessions at once",
            "  Tab expands subagents inline",
            "  \u{229e} = open externally,  \u{1f33f} = wild claude (`a` takes over; `:external` lists),  \u{229f} = git worktree",
            "  Status updates in real-time via hooks",
            "  :update keeps clash up to date",
            "",
            "Run  :tour  anytime to revisit this guide.",
            "Press  ?  for context help on any screen.",
        ],
        keys: &[],
    },
];

/// Render the tour overlay.
pub fn render_tour(step_index: usize, frame: &mut Frame, area: Rect) {
    let step = match TOUR_STEPS.get(step_index) {
        Some(s) => s,
        None => return,
    };

    let popup_area = centered_rect(65, 70, area);
    frame.render_widget(Clear, popup_area);

    let mut lines: Vec<Line> = Vec::new();

    // Body text
    for &text in step.body {
        if text.is_empty() {
            lines.push(Line::from(""));
        } else {
            lines.push(Line::from(Span::styled(
                text,
                Style::default().fg(theme::TEXT),
            )));
        }
    }

    // Key hints
    if !step.keys.is_empty() {
        lines.push(Line::from(""));
        for &(key, desc) in step.keys {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {:<16}", key),
                    Style::default()
                        .fg(theme::CLAUDE_COLOR)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(desc, Style::default().fg(theme::TEXT_DIM)),
            ]));
        }
    }

    // Footer with navigation
    lines.push(Line::from(""));
    lines.push(Line::from(""));

    let step_num = step_index + 1;
    let total = TOUR_STEPS.len();
    let is_last = step_index == total - 1;

    let nav_text = if is_last {
        format!(
            "  Step {}/{}  │  Enter: finish   Esc: close",
            step_num, total
        )
    } else {
        format!(
            "  Step {}/{}  │  Enter: next   Esc: skip tour",
            step_num, total
        )
    };
    lines.push(Line::from(Span::styled(
        nav_text,
        Style::default().fg(theme::MUTED),
    )));

    let block = Block::default()
        .title(format!(" {} ", step.title))
        .title_style(
            Style::default()
                .fg(theme::DIALOG_TITLE)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::DIALOG_BORDER))
        .style(Style::default().bg(theme::BG));

    let paragraph = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, popup_area);
}
