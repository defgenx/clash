//! Times read from text, and how long ago something happened in the words both
//! frontends use. The desktop and the phone say the same through `agoWords` in
//! `gui/dist/status-info.js`.

/// Epoch millis of an RFC 3339 time.
pub fn epoch_ms(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.timestamp_millis())
}

/// `elapsed` seconds as "just now", "5 min ago", "3 h ago", "2 d ago",
/// "4 mo ago" or "1 y ago".
pub fn ago(elapsed: i64) -> String {
    let s = elapsed.max(0);
    if s < 60 {
        return "just now".into();
    }
    if s < 3600 {
        return format!("{} min ago", s / 60);
    }
    if s < 86_400 {
        return format!("{} h ago", s / 3600);
    }
    let d = s / 86_400;
    if d < 30 {
        format!("{d} d ago")
    } else if d < 365 {
        format!("{} mo ago", d / 30)
    } else {
        format!("{} y ago", d / 365)
    }
}

/// How long ago `at_ms` (epoch millis) was, from `now_ms`; empty when unknown.
pub fn ago_ms(at_ms: i64, now_ms: i64) -> String {
    if at_ms <= 0 {
        return String::new();
    }
    ago((now_ms - at_ms) / 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_the_desktop_says_them() {
        assert_eq!(ago(-5), "just now");
        assert_eq!(ago(59), "just now");
        assert_eq!(ago(5 * 60), "5 min ago");
        assert_eq!(ago(2 * 3600 + 59), "2 h ago");
        assert_eq!(ago(3 * 86_400), "3 d ago");
        assert_eq!(ago(65 * 86_400), "2 mo ago");
        assert_eq!(ago(400 * 86_400), "1 y ago");
        assert_eq!(ago_ms(0, 10_000), "");
        assert_eq!(ago_ms(1_000, 61_000), "1 min ago");
    }

    #[test]
    fn the_desktop_has_the_same_steps() {
        let js = include_str!("../../gui/dist/status-info.js");
        for step in ["just now", "min ago", "h ago", "d ago", "mo ago", "y ago"] {
            assert!(js.contains(step), "status-info.js lacks {step:?}");
        }
    }
}
