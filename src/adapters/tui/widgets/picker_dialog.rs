use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::centered::centered_rect;
use crate::adapters::tui::theme;
use crate::application::state::PickerDialog;

/// Render a picker dialog overlay.
pub fn render_picker_dialog(picker: &PickerDialog, frame: &mut Frame, area: Rect) {
    // Scale height with item count: min 20%, max 60%. +4 for the borders,
    // the blank line and the footer.
    let needed = picker.items.len().saturating_add(4);
    let percent_y = (needed.saturating_mul(100) / usize::from(area.height.max(1))).clamp(20, 60);
    let popup_area = centered_rect(50, percent_y as u16, area);

    frame.render_widget(Clear, popup_area);

    // The items that fit, scrolled so the selected one is among them.
    let rows = usize::from(popup_area.height.saturating_sub(4)).max(1);
    let first = (picker.selected + 1).saturating_sub(rows);
    let mut lines = Vec::new();
    for (i, item) in picker.items.iter().enumerate().skip(first).take(rows) {
        let is_selected = i == picker.selected;
        let prefix = if is_selected { "> " } else { "  " };

        let label_style = if is_selected {
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::TEXT_DIM)
        };

        let mut spans = vec![
            Span::styled(prefix, label_style),
            Span::styled(&item.label, label_style),
        ];
        if !item.description.is_empty() {
            spans.push(Span::styled(
                format!("  {}", item.description),
                Style::default().fg(theme::MUTED),
            ));
        }
        lines.push(Line::from(spans));
    }

    // Footer
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(" j/k", theme::help_key_style()),
        Span::raw(" Navigate  "),
        Span::styled("Enter", theme::help_key_style()),
        Span::raw(" Select  "),
        Span::styled("Esc", theme::help_key_style()),
        Span::raw(" Cancel"),
    ]));

    let block = Block::default()
        .title(format!(" {} ", picker.title))
        .title_style(Style::default().fg(theme::ACCENT))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::ACCENT));

    let paragraph = Paragraph::new(lines).block(block);
    frame.render_widget(paragraph, popup_area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::state::{PickerAction, PickerItem};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn a_long_list_scrolls_to_the_selected_item() {
        let picker = PickerDialog {
            title: "Move to".into(),
            items: (0..1000)
                .map(|i| PickerItem {
                    label: format!("folder-{i}"),
                    description: String::new(),
                    value: i.to_string(),
                })
                .collect(),
            selected: 999,
            on_select_action: PickerAction::SelectPreset {
                project_dir: String::new(),
            },
        };
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|f| render_picker_dialog(&picker, f, f.area()))
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("folder-999"), "the selection is on screen");
        assert!(
            !screen.contains("folder-0 "),
            "the top of the list scrolled away"
        );
    }
}
