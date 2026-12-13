//! Text helpers: cutting for display on character boundaries, `~` paths,
//! and quoting a value into a shell word or an AppleScript string.

/// `s` cut to at most `max_chars` characters, `suffix` included when cut.
pub fn truncate(s: &str, max_chars: usize, suffix: &str) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let take = max_chars.saturating_sub(suffix.chars().count());
    let truncated: String = s.chars().take(take).collect();
    format!("{truncated}{suffix}")
}

/// `~` or `~/…` under `home`; any other path (`~bob/x` included) as it is.
pub fn expand_tilde(path: &str, home: &str) -> String {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => path.to_string(),
    }
}

/// A path or word in single quotes for `sh`.
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// `text` as an AppleScript string literal, quotes included.
pub fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_quoted_as_data() {
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(applescript_string("plain"), "\"plain\"");
        assert_eq!(
            applescript_string(r#"x" & (do shell script "id") & "\y"#),
            r#""x\" & (do shell script \"id\") & \"\\y""#
        );
    }

    #[test]
    fn cuts_on_characters_with_the_suffix_counted() {
        assert_eq!(truncate("short", 10, "…"), "short");
        assert_eq!(truncate("abcdef", 4, "…"), "abc…");
        assert_eq!(truncate("héllo wörld", 8, "..."), "héllo...");
        assert_eq!(truncate("——————", 3, ""), "———");
        assert_eq!(truncate("abc", 1, "..."), "...");
    }

    #[test]
    fn a_tilde_means_home_only_alone_or_before_a_slash() {
        assert_eq!(expand_tilde("~/w/app", "/h"), "/h/w/app");
        assert_eq!(expand_tilde("~", "/h"), "/h");
        assert_eq!(expand_tilde("~bob/x", "/h"), "~bob/x");
        assert_eq!(expand_tilde("/abs", "/h"), "/abs");
    }
}
