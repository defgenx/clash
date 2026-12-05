//! Cutting text for display, on character boundaries.

/// `s` cut to at most `max_chars` characters, `suffix` included when cut.
pub fn truncate(s: &str, max_chars: usize, suffix: &str) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let take = max_chars.saturating_sub(suffix.chars().count());
    let truncated: String = s.chars().take(take).collect();
    format!("{truncated}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_on_characters_with_the_suffix_counted() {
        assert_eq!(truncate("short", 10, "…"), "short");
        assert_eq!(truncate("abcdef", 4, "…"), "abc…");
        assert_eq!(truncate("héllo wörld", 8, "..."), "héllo...");
        assert_eq!(truncate("——————", 3, ""), "———");
        assert_eq!(truncate("abc", 1, "..."), "...");
    }
}
