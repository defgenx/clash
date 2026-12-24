//! Prompts you keep under a name and insert from the Conversation
//! composer's `/` menu (`docs/gui.md` → *Saved prompts*). Pure; the file is
//! `infrastructure::saved_prompts`.

use serde::{Deserialize, Serialize};

use crate::application::slash_commands::SlashCommand;

pub const NAME_MAX: usize = 40;
pub const TEXT_MAX: usize = 20_000;
pub const PROMPTS_MAX: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPrompt {
    /// What is typed after the slash (see [`name_of`]).
    pub name: String,
    pub text: String,
}

/// A typed name as a command's: lower case, one dash per run of anything
/// but letters, digits and `_`.
pub fn name_of(typed: &str) -> String {
    let dashed: String = typed
        .to_lowercase()
        .chars()
        .map(|c| match c {
            c if c.is_alphanumeric() || c == '_' => c,
            _ => '-',
        })
        .collect();
    let words: Vec<&str> = dashed.split('-').filter(|w| !w.is_empty()).collect();
    words.join("-")
}

/// Save `next` in place of the prompt named `was` (empty: a new one), or
/// delete `was` when `next` is `None`. The list stays sorted by name.
pub fn edit(
    list: &mut Vec<SavedPrompt>,
    was: &str,
    next: Option<SavedPrompt>,
) -> Result<(), String> {
    let Some(next) = next else {
        list.retain(|p| p.name != was);
        return Ok(());
    };
    let name = name_of(&next.name);
    let text = next.text.trim();
    if name.is_empty() {
        return Err("Give the prompt a name.".into());
    }
    if name.chars().count() > NAME_MAX {
        return Err(format!("A name has at most {NAME_MAX} characters."));
    }
    if text.is_empty() {
        return Err("Write the prompt to save.".into());
    }
    if text.chars().count() > TEXT_MAX {
        return Err(format!("A prompt has at most {TEXT_MAX} characters."));
    }
    if name != was && list.iter().any(|p| p.name == name) {
        return Err(format!("There is already a prompt named /{name}."));
    }
    let kept = list.iter().filter(|p| p.name != was).count();
    if kept >= PROMPTS_MAX {
        return Err(format!("{PROMPTS_MAX} prompts at most: delete one first."));
    }
    list.retain(|p| p.name != was);
    list.push(SavedPrompt {
        name,
        text: text.to_string(),
    });
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(())
}

/// The `/` menu with the saved prompts first. A prompt named like a command
/// hides nothing: both are listed.
pub fn with_saved(saved: Vec<SavedPrompt>, commands: Vec<SlashCommand>) -> Vec<SlashCommand> {
    saved
        .into_iter()
        .map(|p| SlashCommand {
            description: p.text.lines().next().unwrap_or_default().to_string(),
            name: p.name,
            source: "saved",
            text: Some(p.text),
        })
        .chain(commands)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(name: &str, text: &str) -> SavedPrompt {
        SavedPrompt {
            name: name.into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_name_is_typed_like_a_command() {
        assert_eq!(name_of("  Ship it, please! "), "ship-it-please");
        assert_eq!(name_of("/Été_2"), "été_2");
        assert_eq!(name_of("--/ "), "");
    }

    #[test]
    fn a_prompt_is_saved_renamed_and_deleted() {
        let mut list = Vec::new();
        edit(&mut list, "", Some(prompt("Tests", " run the tests\n"))).unwrap();
        edit(&mut list, "", Some(prompt("commit", "commit it"))).unwrap();
        assert_eq!(
            list,
            [
                prompt("commit", "commit it"),
                prompt("tests", "run the tests")
            ]
        );
        // A rename keeps one copy; a taken name is refused and loses nothing.
        edit(&mut list, "commit", Some(prompt("ship", "commit it"))).unwrap();
        assert!(edit(&mut list, "ship", Some(prompt("tests", "x"))).is_err());
        assert!(edit(&mut list, "", Some(prompt("tests", "x"))).is_err());
        assert!(edit(&mut list, "", Some(prompt("!", "x"))).is_err());
        assert!(edit(&mut list, "", Some(prompt("x", "  "))).is_err());
        assert_eq!(list.len(), 2);
        edit(&mut list, "ship", None).unwrap();
        assert_eq!(list, [prompt("tests", "run the tests")]);
    }

    #[test]
    fn the_menu_lists_saved_prompts_first_with_their_text() {
        let compact = SlashCommand {
            name: "compact".into(),
            description: String::new(),
            source: "builtin",
            text: None,
        };
        let menu = with_saved(vec![prompt("compact", "one\ntwo")], vec![compact.clone()]);
        assert_eq!(menu[0].text.as_deref(), Some("one\ntwo"));
        assert_eq!(
            (menu[0].description.as_str(), menu[0].source),
            ("one", "saved")
        );
        assert_eq!(menu[1], compact);
    }
}
