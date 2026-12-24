//! Search over every past conversation: what a query asks for, whether a
//! message answers it, and the line shown for it (`docs/gui.md` → *Search
//! all conversations*). Reading the transcripts is
//! `infrastructure::conversation_search`.

use crate::application::text::truncate;
use crate::domain::entities::AgentKind;
use serde::Serialize;

/// How many conversations one search answers with.
pub const MAX_FOUND: usize = 60;
/// Letters a query needs before it is run.
pub const MIN_LETTERS: usize = 3;
/// How much of a message is shown around what was found.
const SNIPPET_CHARS: usize = 200;
const TITLE_CHARS: usize = 90;

/// What is looked for: a message holding every word, letter case aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    words: Vec<String>,
    /// A plain ASCII run a line must hold to be worth parsing: a transcript
    /// writes it as it is, where quotes and accents may be escaped.
    needle: Vec<u8>,
}

impl Query {
    /// `None` for a query too short to search for.
    pub fn parse(text: &str) -> Option<Self> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        if words.iter().map(|w| w.chars().count()).sum::<usize>() < MIN_LETTERS {
            return None;
        }
        let needle = words
            .iter()
            .flat_map(|w| w.split(|c: char| !c.is_ascii_alphanumeric()))
            .max_by_key(|run| run.len())
            .unwrap_or_default()
            .as_bytes()
            .to_vec();
        Some(Self { words, needle })
    }

    /// The run every matching line holds, lowercase; empty when the query
    /// has none, and every line must be read.
    pub fn needle(&self) -> &[u8] {
        &self.needle
    }

    pub fn words(&self) -> &[String] {
        &self.words
    }

    pub fn matches(&self, text: &str) -> bool {
        let low = text.to_lowercase();
        self.words.iter().all(|w| low.contains(w.as_str()))
    }

    /// The part of `text` around the first of its words, on one line.
    pub fn snippet(&self, text: &str) -> String {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        // Lowercasing can change a letter's length, so positions are counted
        // in characters of the lowercase text, never in bytes of the original.
        let low: Vec<char> = flat
            .chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect();
        let at = self
            .words
            .iter()
            .filter_map(|w| {
                let w: Vec<char> = w.chars().collect();
                low.windows(w.len()).position(|x| x == w)
            })
            .min()
            .unwrap_or(0);
        let from = at.saturating_sub(SNIPPET_CHARS / 3);
        let shown: String = flat.chars().skip(from).take(SNIPPET_CHARS).collect();
        let more = low.len() > from + SNIPPET_CHARS;
        format!(
            "{}{}{}",
            if from > 0 { "…" } else { "" },
            shown.trim(),
            if more { "…" } else { "" }
        )
    }
}

/// One conversation that answers a query, told by its newest message that does.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    /// The session to open: the one clash lists it under, else the
    /// conversation's own id.
    pub id: String,
    pub agent: AgentKind,
    /// The transcript's project folder name, which reads a conversation clash
    /// no longer lists; empty where the agent CLI has none.
    pub project: String,
    pub cwd: String,
    /// Its name in clash, else its first prompt.
    pub title: String,
    pub snippet: String,
    /// Whether you said it, rather than the agent.
    pub you: bool,
    /// When, epoch ms.
    pub at: i64,
    /// How many of its messages answer the query.
    pub hits: usize,
}

impl Found {
    /// Count a message that answers `query`; the newest is the one shown.
    pub fn note(&mut self, query: &Query, you: bool, at: i64, text: &str) {
        self.hits += 1;
        if self.hits == 1 || at >= self.at {
            self.at = at;
            self.you = you;
            self.snippet = query.snippet(text);
        }
    }
}

/// A first prompt as a title.
pub fn title_of(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    truncate(line, TITLE_CHARS, "…")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchReport {
    /// Newest first.
    pub found: Vec<Found>,
    /// Conversations read, of `total`: fewer when the time or the list ran out.
    pub searched: usize,
    pub total: usize,
}

/// Several agents' reports as one, newest first; a session found under two
/// conversation ids (a fork copies its parent) is one row.
pub fn merge(reports: Vec<SearchReport>) -> SearchReport {
    let mut out = SearchReport::default();
    let mut all: Vec<Found> = Vec::new();
    for r in reports {
        out.searched += r.searched;
        out.total += r.total;
        all.extend(r.found);
    }
    all.sort_by(|a, b| b.at.cmp(&a.at).then(a.id.cmp(&b.id)));
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(f.id.clone()));
    all.truncate(MAX_FOUND);
    out.found = all;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_needs_every_word_in_one_message() {
        let q = Query::parse("  Kafka  LAG ").unwrap();
        assert!(q.matches("the lag on kafka is back"));
        assert!(!q.matches("kafka is fine"));
        assert_eq!(q.needle(), b"kafka");
        assert_eq!(Query::parse("ab"), None);
        assert_eq!(Query::parse("  "), None);
        // Nothing plain to look for: every line is read.
        assert!(Query::parse("éèà").unwrap().needle().is_empty());
        assert_eq!(Query::parse("don't").unwrap().needle(), b"don");
    }

    #[test]
    fn the_snippet_is_one_line_around_the_match() {
        let q = Query::parse("needle").unwrap();
        assert_eq!(q.snippet("a\n  NEEDLE here"), "a NEEDLE here");
        let long = format!("{} needle {}", "x".repeat(500), "y".repeat(500));
        let s = q.snippet(&long);
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("needle"));
        assert!(s.chars().count() <= SNIPPET_CHARS + 2);
        // A letter that grows when lowercased moves nothing.
        let s = q.snippet(&format!("{} needle", "İ".repeat(300)));
        assert!(s.ends_with("needle"), "{s}");
    }

    #[test]
    fn the_newest_message_is_the_one_shown() {
        let q = Query::parse("bug").unwrap();
        let mut f = Found::default();
        f.note(&q, true, 10, "a bug");
        f.note(&q, false, 30, "fixed the bug");
        f.note(&q, true, 20, "which bug");
        assert_eq!((f.hits, f.at, f.you), (3, 30, false));
        assert_eq!(f.snippet, "fixed the bug");
    }

    #[test]
    fn reports_merge_newest_first_one_row_a_session() {
        let f = |id: &str, at| Found {
            id: id.into(),
            at,
            ..Found::default()
        };
        let r = |found, n| SearchReport {
            found,
            searched: n,
            total: n + 1,
        };
        let m = merge(vec![
            r(vec![f("a", 1), f("b", 5)], 2),
            r(vec![f("a", 9)], 3),
        ]);
        let ids: Vec<_> = m.found.iter().map(|x| (x.id.as_str(), x.at)).collect();
        assert_eq!(ids, [("a", 9), ("b", 5)]);
        assert_eq!((m.searched, m.total), (5, 7));
    }

    #[test]
    fn a_title_is_the_first_line_said() {
        assert_eq!(title_of("\n  Fix the login \nplease"), "Fix the login");
        assert_eq!(title_of(&"a".repeat(200)).chars().count(), TITLE_CHARS);
    }
}
