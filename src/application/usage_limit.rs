//! A provider's usage limit, read from an agent's transcript: the turn it
//! stopped on, and whether anything answered since (`docs/sessions.md` →
//! *Usage limits*).

use crate::domain::entities::UsageLimit;
use serde_json::Value;

/// What one transcript line says about a usage limit.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Signal {
    Limit(UsageLimit),
    /// A real answer: whatever limit came before it is over.
    Answered,
}

/// The limit the newest of `lines` stopped on, unless an answer came after
/// it. Claude Code and OMP transcripts; anything else says nothing.
pub fn latest<'a>(lines: impl DoubleEndedIterator<Item = &'a str>) -> Option<UsageLimit> {
    lines.rev().find_map(signal).and_then(|s| match s {
        Signal::Limit(l) => Some(l),
        Signal::Answered => None,
    })
}

/// Whether `limit` still holds at `now` (epoch ms): one with no reset time
/// holds until an answer clears it.
pub fn active(limit: &UsageLimit, now: i64) -> bool {
    limit.resets_at == 0 || limit.resets_at > now
}

fn signal(line: &str) -> Option<Signal> {
    if !line.contains("assistant") && !line.contains("limit") {
        return None;
    }
    let v = serde_json::from_str::<Value>(line).ok()?;
    match v.get("type").and_then(Value::as_str)? {
        "message" => omp(&v),
        _ => claude_code(&v),
    }
}

/// Claude Code: an assistant line flagged `apiError: usage_limit_reached`
/// (or `error: rate_limit`), its text the line the terminal shows; the
/// `informational` notice it writes when it waits for the reset.
fn claude_code(v: &Value) -> Option<Signal> {
    let kind = v.get("type").and_then(Value::as_str)?;
    if kind == "system" {
        let text = v.get("content").and_then(Value::as_str).unwrap_or_default();
        let notice = v.get("subtype").and_then(Value::as_str) == Some("informational")
            && text.starts_with("Usage limit reached");
        return notice.then(|| {
            Signal::Limit(UsageLimit {
                message: text.trim().to_string(),
                resets_at: 0,
            })
        });
    }
    if kind != "assistant" || v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let limited = v.get("apiError").and_then(Value::as_str) == Some("usage_limit_reached")
        || v.get("error").and_then(Value::as_str) == Some("rate_limit");
    if !limited {
        let error = v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true);
        return (!error).then_some(Signal::Answered);
    }
    let text = v
        .pointer("/apiErrorParams/plan_limit_line")
        .and_then(Value::as_str)
        .or_else(|| v.pointer("/message/content/0/text").and_then(Value::as_str))
        .unwrap_or("Usage limit reached");
    let resets = v
        .pointer("/apiErrorParams/rate_limit_info/resetsAt")
        .or_else(|| v.pointer("/quotaLimits/resetsAt"))
        .and_then(Value::as_i64)
        .map_or(0, |s| s * 1000);
    Some(Signal::Limit(UsageLimit {
        message: text.trim().to_string(),
        resets_at: resets,
    }))
}

/// OMP: an assistant message that ended in an error the provider gave for a
/// limit — HTTP 429 or 402, or words saying so.
fn omp(v: &Value) -> Option<Signal> {
    let m = v.get("message")?;
    if m.get("role").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    if m.get("stopReason").and_then(Value::as_str) != Some("error") {
        return Some(Signal::Answered);
    }
    let status = m
        .get("errorStatus")
        .and_then(|s| s.as_i64().or_else(|| s.as_str()?.parse().ok()))
        .unwrap_or(0);
    let text = m
        .get("errorMessage")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let lower = text.to_ascii_lowercase();
    let words = [
        "rate limit",
        "rate-limit",
        "usage limit",
        "quota",
        "insufficient credits",
        "too many requests",
    ];
    if status == 429 || status == 402 || words.iter().any(|w| lower.contains(w)) {
        return Some(Signal::Limit(UsageLimit {
            message: text.trim().to_string(),
            resets_at: 0,
        }));
    }
    // Another error is not an answer either: the limit before it, if any, stands.
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIT: &str = r#"{"type":"assistant","isSidechain":false,"message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"You've hit your 5-hour limit · resets 9pm (Europe/Paris)"}]},"apiError":"usage_limit_reached","apiErrorParams":{"rate_limit_info":{"status":"rejected","resetsAt":1796414400},"plan_limit_line":"You've hit your 5-hour limit · resets 9pm (Europe/Paris)"},"error":"rate_limit","isApiErrorMessage":true}"#;
    const ANSWER: &str = r#"{"type":"assistant","message":{"model":"claude-opus-5-5","role":"assistant","content":[{"type":"text","text":"Done."}],"stop_reason":"end_turn"}}"#;
    const PROMPT: &str = r#"{"type":"user","message":{"role":"user","content":"go on"}}"#;

    #[test]
    fn a_claude_code_limit_holds_until_an_answer() {
        let l = latest([ANSWER, PROMPT, HIT].into_iter()).unwrap();
        assert_eq!(
            l.message,
            "You've hit your 5-hour limit · resets 9pm (Europe/Paris)"
        );
        assert_eq!(l.resets_at, 1_796_414_400_000);
        // Asking again changes nothing until something answers.
        assert!(latest([HIT, PROMPT].into_iter()).is_some());
        assert_eq!(latest([HIT, PROMPT, ANSWER].into_iter()), None);
        assert_eq!(latest([ANSWER].into_iter()), None);
        assert_eq!(latest(std::iter::empty()), None);
        // The notice Claude Code writes while it waits for the reset.
        let wait = r#"{"type":"system","subtype":"informational","content":"Usage limit reached · set to continue automatically at 9pm","level":"notice"}"#;
        assert_eq!(latest([ANSWER, wait].into_iter()).unwrap().resets_at, 0);
        // A subagent's limit is not the session's.
        let side = HIT.replace(r#""isSidechain":false"#, r#""isSidechain":true"#);
        assert_eq!(latest([ANSWER, side.as_str()].into_iter()), None);
    }

    #[test]
    fn an_omp_limit_is_a_429_402_or_says_so() {
        let err = |status: &str, msg: &str| {
            format!(
                r#"{{"type":"message","message":{{"role":"assistant","stopReason":"error","errorStatus":"{status}","errorMessage":"{msg}"}}}}"#
            )
        };
        let ok = r#"{"type":"message","message":{"role":"assistant","stopReason":"stop"}}"#;
        for e in [
            err("429", "Too Many Requests"),
            err("402", "Payment required"),
            err("400", "Rate limit exceeded for model"),
        ] {
            let l = latest([ok, e.as_str()].into_iter()).unwrap();
            assert!(!l.message.is_empty());
        }
        // Another error is no limit, and does not clear one.
        let other = err("403", "wrong region");
        assert_eq!(latest([ok, other.as_str()].into_iter()), None);
        let limited = err("429", "slow down");
        assert!(latest([limited.as_str(), other.as_str()].into_iter()).is_some());
        assert_eq!(latest([limited.as_str(), ok].into_iter()), None);
    }

    #[test]
    fn a_limit_with_a_reset_time_ends_then() {
        let l = UsageLimit {
            message: "x".into(),
            resets_at: 1_000,
        };
        assert!(active(&l, 999));
        assert!(!active(&l, 1_000));
        assert!(active(&UsageLimit::default(), i64::MAX));
    }
}
