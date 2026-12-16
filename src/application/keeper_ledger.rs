//! A keeper's marks: what it already handled (a PR at a commit, a ticket, a
//! CI run), kept as key → note so its notebook holds no such list. Pure;
//! the store is `infrastructure::keepers`. `docs/keepers.md` → *Marks*.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const MAX_KEY: usize = 200;
pub const MAX_NOTE: usize = 300;
pub const MAX_MARKS: usize = 2000;
/// A mark older than this is dropped at the next write.
pub const KEEP_DAYS: i64 = 90;

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub note: String,
    /// Epoch millis of the last write.
    pub at: i64,
}

/// `ledger.json`: key → mark.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
    pub marks: BTreeMap<String, Mark>,
}

/// A key is one word of printable characters: it is what a later `seen`
/// must spell again.
pub fn clean_key(raw: &str) -> Result<String, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err("a mark needs a key (one word, such as owner/repo#12)".into());
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("a mark's key is one word: no spaces".into());
    }
    if key.chars().count() > MAX_KEY {
        return Err(format!("a mark's key is at most {MAX_KEY} characters"));
    }
    Ok(key.to_string())
}

/// One line of plain text, cut at [`MAX_NOTE`].
pub fn clean_note(raw: &str) -> String {
    let line: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    line.chars().take(MAX_NOTE).collect()
}

/// Record `key` (replacing an older mark for it), then drop what is too old
/// or past the limit.
pub fn mark(l: &mut Ledger, key: &str, note: &str, now: i64) -> Result<(), String> {
    let key = clean_key(key)?;
    l.marks.insert(
        key,
        Mark {
            note: clean_note(note),
            at: now,
        },
    );
    prune(l, now);
    Ok(())
}

/// Drop marks older than [`KEEP_DAYS`], then the oldest past [`MAX_MARKS`].
pub fn prune(l: &mut Ledger, now: i64) {
    let oldest = now - KEEP_DAYS * DAY_MS;
    l.marks.retain(|_, m| m.at >= oldest);
    if l.marks.len() > MAX_MARKS {
        let mut ages: Vec<i64> = l.marks.values().map(|m| m.at).collect();
        ages.sort_unstable();
        let cut = ages[l.marks.len() - MAX_MARKS];
        l.marks.retain(|_, m| m.at >= cut);
    }
}

/// `key note…` lines, as `mark -` reads them; blank lines are skipped.
pub fn parse_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let (key, note) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            (!key.is_empty()).then(|| (key.to_string(), note.to_string()))
        })
        .collect()
}

/// What `seen` prints: the note and how long ago it was marked.
pub fn seen_line(m: Option<&Mark>, now: i64) -> String {
    let Some(m) = m else {
        return "not seen".into();
    };
    let days = (now - m.at).max(0) / DAY_MS;
    let when = match days {
        0 => "today".to_string(),
        1 => "yesterday".to_string(),
        n => format!("{n} days ago"),
    };
    if m.note.is_empty() {
        format!("seen (marked {when})")
    } else {
        format!("seen: {} (marked {when})", m.note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_replaced_by_key_and_read_back() {
        let mut l = Ledger::default();
        mark(&mut l, "acme/api#12", "abc123  deep\nreview", 1_000).unwrap();
        mark(&mut l, " acme/api#12 ", "def456 standard", 2_000).unwrap();
        assert_eq!(l.marks.len(), 1);
        assert_eq!(
            seen_line(l.marks.get("acme/api#12"), 2_000),
            "seen: def456 standard (marked today)"
        );
        assert_eq!(seen_line(l.marks.get("acme/api#13"), 2_000), "not seen");
        mark(&mut l, "bare", "", 2_000).unwrap();
        assert_eq!(
            seen_line(l.marks.get("bare"), 2_000 + 3 * DAY_MS),
            "seen (marked 3 days ago)"
        );
    }

    #[test]
    fn a_key_is_one_word_and_a_note_one_capped_line() {
        assert!(clean_key("").is_err());
        assert!(clean_key("two words").is_err());
        assert!(clean_key(&"k".repeat(MAX_KEY + 1)).is_err());
        assert_eq!(clean_note("a\tb\n c"), "a b c");
        assert_eq!(clean_note(&"n".repeat(MAX_NOTE + 9)).len(), MAX_NOTE);
    }

    #[test]
    fn old_marks_and_marks_past_the_limit_are_dropped() {
        let mut l = Ledger::default();
        let now = 200 * DAY_MS;
        mark(&mut l, "old", "", now - (KEEP_DAYS + 1) * DAY_MS).unwrap();
        mark(&mut l, "new", "", now).unwrap();
        assert_eq!(l.marks.keys().collect::<Vec<_>>(), ["new"]);
        for i in 0..MAX_MARKS as i64 + 5 {
            mark(&mut l, &format!("k{i}"), "", now + i).unwrap();
        }
        assert_eq!(l.marks.len(), MAX_MARKS);
        assert!(!l.marks.contains_key("k0"), "the oldest go first");
        assert!(l.marks.contains_key(&format!("k{}", MAX_MARKS + 4)));
    }

    #[test]
    fn stdin_lines_are_a_key_then_its_note() {
        assert_eq!(
            parse_lines("acme/api#12 abc123 deep\n\n  solo  \n"),
            [
                ("acme/api#12".to_string(), "abc123 deep".to_string()),
                ("solo".to_string(), String::new())
            ]
        );
    }
}
