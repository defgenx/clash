use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::adapters::tui::theme;
use crate::application::state::InputMode;

pub fn render_input_bar(
    mode: &InputMode,
    input: &str,
    cursor_pos: usize,
    frame: &mut Frame,
    area: Rect,
) {
    let agent_prompt;
    let (prefix, style): (&str, Style) = match mode {
        InputMode::Command => (":", Style::default().fg(theme::COMMAND_COLOR)),
        InputMode::Filter => ("/", Style::default().fg(theme::FILTER_COLOR)),
        InputMode::NewSession => ("New session in: ", Style::default().fg(theme::PROMPT_COLOR)),
        InputMode::NewSessionName => ("Session name: ", Style::default().fg(theme::PROMPT_COLOR)),
        InputMode::NewSessionWorktree => (
            "Start in worktree? (y/n): ",
            Style::default().fg(theme::PROMPT_COLOR),
        ),
        InputMode::NewSessionAgent => {
            let ids: Vec<&str> = crate::application::harness::ALL
                .iter()
                .map(|k| k.as_str())
                .collect();
            agent_prompt = format!("Agent ({}): ", ids.join("/"));
            (&agent_prompt, Style::default().fg(theme::PROMPT_COLOR))
        }
        InputMode::NewScratchTitle => ("Scratch title: ", Style::default().fg(theme::PROMPT_COLOR)),
        InputMode::NewScratchDir => (
            "New folder name: ",
            Style::default().fg(theme::PROMPT_COLOR),
        ),
        InputMode::RenameScratch => ("Rename to: ", Style::default().fg(theme::PROMPT_COLOR)),
        InputMode::QueuePrompt => (
            "Follow-up (delivered when idle): ",
            Style::default().fg(theme::PROMPT_COLOR),
        ),
        InputMode::KeeperCall => (
            "Call (empty = run it as its charter says; delivered at its next idle prompt): ",
            Style::default().fg(theme::PROMPT_COLOR),
        ),
        _ => return,
    };

    let line = Line::from(vec![Span::styled(prefix, style), Span::raw(input)]);
    let paragraph = Paragraph::new(line);
    frame.render_widget(paragraph, area);

    // Kept inside the bar: a long input runs past its right edge.
    let offset = prefix.chars().count().saturating_add(cursor_pos);
    let x = area
        .x
        .saturating_add(u16::try_from(offset).unwrap_or(u16::MAX))
        .min(area.right().saturating_sub(1));
    frame.set_cursor_position((x, area.y));
}
