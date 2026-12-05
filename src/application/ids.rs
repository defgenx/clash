//! Ids that name folders and files: one rule for checking them and one for
//! making them from a name. The GUI's editors mirror both (`teams.js`).

/// `[a-z0-9-]`, 1..=`max` chars, not starting with `-` (an id names a folder,
/// so it never escapes its root; Claude Code refuses an agent name that
/// starts with `-`).
pub fn valid_slug(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `s` as a slug: ASCII letters and digits lowercased, every other run one
/// `-`, none at either end, at most `max` chars. May be empty.
pub fn slugify(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(max).collect();
    out.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_made_and_checked_by_one_rule() {
        assert_eq!(slugify("My Repo!", 40), "my-repo");
        assert_eq!(slugify("--x--", 40), "x");
        assert_eq!(slugify("émoji 🚀 title", 40), "moji-title");
        assert_eq!(slugify("abc-def", 4), "abc");
        assert_eq!(slugify("!!", 40), "");
        for s in ["My Repo!", "--x--", "a b c", "ci watcher 2"] {
            assert!(valid_slug(&slugify(s, 40), 40), "{s}");
        }
        assert!(!valid_slug("-x", 40) && !valid_slug("A", 40) && !valid_slug("", 40));
        assert!(!valid_slug("abcde", 4) && !valid_slug("a/b", 40) && !valid_slug("..", 40));
    }
}
