//! Managing the skills agent CLIs run: the rules, no IO. The disk side is
//! `infrastructure::skill_admin`, the page `gui/dist/app/skills.js`
//! (docs/gui.md → *Skills*).

/// Where a skill comes from, which decides what may be done to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Shipped by clash and reinstalled at every start (`infrastructure::skills`).
    Clash,
    /// In an agent CLI's own skills folder, the user's to change.
    Yours,
    /// Brought by a Claude Code plugin; it comes and goes with the plugin.
    Plugin,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Clash => "clash",
            Source::Yours => "yours",
            Source::Plugin => "plugin",
        }
    }
}

/// What the Skills page can do to one copy of a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Copy it into another agent CLI's skills folder.
    Copy,
    /// Set it aside in clash's data folder, where no agent reads it.
    TurnOff,
    /// Put a skill set aside back.
    TurnOn,
    /// Write clash's own text over a hand-edited or outdated copy.
    Restore,
}

/// Why `action` is refused on a skill from `source`, or `Ok`. The page
/// offers only what passes (`gui/dist/skills-view.js` `skillActions` keeps
/// the same table).
pub fn allowed(action: Action, source: Source) -> Result<(), String> {
    match (action, source) {
        (Action::Restore, Source::Clash) => Ok(()),
        (Action::Restore, _) => Err("only clash's own skills can be restored".into()),
        (_, Source::Clash) => {
            Err("clash installs its own skills for every agent CLI at each start".into())
        }
        (Action::Copy, Source::Plugin) => Ok(()),
        (_, Source::Plugin) => {
            Err("a plugin's skills come and go with the plugin (Claude Code's /plugin)".into())
        }
        (_, Source::Yours) => Ok(()),
    }
}

/// A skill's folder name: lowercase letters, digits and dashes, as every
/// agent CLI reads them.
pub fn valid_skill_name(n: &str) -> bool {
    (1..=64).contains(&n.len())
        && !n.starts_with('-')
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Longest `SKILL.md` clash writes.
pub const MAX_SKILL_BODY: usize = 32 * 1024;

/// Longest description: an agent reads it to decide when to use the skill.
pub const MAX_DESCRIPTION: usize = 1024;

/// The `SKILL.md` of a new skill: frontmatter, a heading and the
/// instructions (a placeholder to fill in when none are given).
pub fn new_skill_text(name: &str, description: &str, instructions: &str) -> Result<String, String> {
    if !valid_skill_name(name) {
        return Err(format!(
            "not a skill name: {name:?} — lowercase letters, digits and dashes"
        ));
    }
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if description.is_empty() {
        return Err("a skill needs a description: it is how an agent knows when to use it".into());
    }
    if description.len() > MAX_DESCRIPTION {
        return Err(format!(
            "the description is longer than {MAX_DESCRIPTION} characters"
        ));
    }
    let instructions: String = instructions
        .trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    let body = if instructions.is_empty() {
        "Describe here what the agent should do, step by step, when this skill applies.".to_string()
    } else {
        instructions
    };
    let quoted = description.replace('\\', "\\\\").replace('"', "\\\"");
    let text = format!("---\nname: {name}\ndescription: \"{quoted}\"\n---\n\n# {name}\n\n{body}\n");
    if text.len() > MAX_SKILL_BODY {
        return Err("the skill is too long".into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clash_skills_are_only_restored_plugins_only_copied() {
        for a in [Action::Copy, Action::TurnOff, Action::TurnOn] {
            assert!(allowed(a, Source::Clash).is_err(), "{a:?}");
            assert!(allowed(a, Source::Yours).is_ok(), "{a:?}");
        }
        assert!(allowed(Action::Restore, Source::Clash).is_ok());
        assert!(allowed(Action::Restore, Source::Yours).is_err());
        assert!(allowed(Action::Copy, Source::Plugin).is_ok());
        assert!(allowed(Action::TurnOff, Source::Plugin).is_err());
    }

    #[test]
    fn names_are_folder_names() {
        assert!(valid_skill_name("deploy-check2"));
        for bad in ["", "-x", "Deploy", "a b", "../x", "a/b", &"x".repeat(65)] {
            assert!(!valid_skill_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_new_skill_has_frontmatter_a_heading_and_its_instructions() {
        let t = new_skill_text(
            "deploy-check",
            "  Checks a \"deploy\"\n before it goes. ",
            "1. Read it.\u{7}\n2. Check it.",
        )
        .unwrap();
        assert_eq!(
            t,
            "---\nname: deploy-check\ndescription: \"Checks a \\\"deploy\\\" before it goes.\"\n---\n\n# deploy-check\n\n1. Read it.\n2. Check it.\n"
        );
        let blank = new_skill_text("x", "Does x.", "  ").unwrap();
        assert!(blank.contains("Describe here what the agent should do"));
        assert!(new_skill_text("X", "d", "").is_err());
        assert!(new_skill_text("x", " ", "")
            .unwrap_err()
            .contains("description"));
        assert!(new_skill_text("x", &"d".repeat(MAX_DESCRIPTION + 1), "").is_err());
    }
}
