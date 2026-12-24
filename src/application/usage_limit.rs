//! A provider's usage limit, read from an agent's transcript: the turn it
//! stopped on, and whether anything answered since (`docs/sessions.md` →
//! *Usage limits*).

use crate::application::time_words::epoch_ms;
use crate::domain::entities::UsageLimit;
use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone};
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
                ..UsageLimit::default()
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
        ..UsageLimit::default()
    }))
}

/// OMP: an assistant message that ended in an error the provider gave for a
/// limit.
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
    let said = |key: &str| m.get(key).and_then(Value::as_str).unwrap_or_default();
    // Another error is not an answer either: the limit before it, if any, stands.
    refusal(
        said("provider"),
        status,
        said("errorMessage"),
        m.get("timestamp").and_then(Value::as_i64).unwrap_or(0),
    )
    .map(Signal::Limit)
}

/// Hermes: the refused request clash's plugin noted (`hermes-status.py`).
pub fn hermes(note: &Value) -> Option<UsageLimit> {
    let said = |key: &str| note.get(key).and_then(Value::as_str).unwrap_or_default();
    refusal(
        said("provider"),
        note.get("status_code").and_then(Value::as_i64).unwrap_or(0),
        said("message"),
        note.get("at").and_then(Value::as_i64).unwrap_or(0),
    )
}

/// The limit behind a provider's error at `at`, when it is one: HTTP 429 or
/// 402, or words saying so.
fn refusal(provider: &str, status: i64, text: &str, at: i64) -> Option<UsageLimit> {
    const WORDS: [&str; 9] = [
        "rate limit",
        "rate-limit",
        "usage limit",
        "budget limit",
        "key limit",
        "hit your limit",
        "quota",
        "insufficient credits",
        "too many requests",
    ];
    let lower = text.to_ascii_lowercase();
    let limited = status == 429 || status == 402 || WORDS.iter().any(|w| lower.contains(w));
    limited.then(|| UsageLimit {
        message: text.trim().to_string(),
        resets_at: reset_in(text, at).unwrap_or(0),
        at,
        provider: provider.to_string(),
    })
}

/// The reset time an error's text gives, after `at` (epoch ms): an ISO time
/// (OpenRouter's budgets), an `x-ratelimit-reset` header, or a clock time
/// (*resets 9pm (Europe/Paris)*, *resets Dec 28, 9am*: Claude).
fn reset_in(text: &str, at: i64) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    // ASCII lowercasing keeps every offset; a zone's name needs its capitals.
    let after = &text[lower.find("reset")?..];
    iso_time(text)
        .or_else(|| header_time(&lower))
        .or_else(|| clock_time(after, at))
        .filter(|reset| *reset > at)
}

fn iso_time(text: &str) -> Option<i64> {
    text.split(|c: char| c.is_whitespace() || "'\"(),;{}".contains(c))
        .find_map(|word| epoch_ms(word.trim_end_matches('.')))
}

/// `x-ratelimit-reset: <epoch>`, in seconds or milliseconds.
fn header_time(lower: &str) -> Option<i64> {
    let (_, value) = lower.split_once("x-ratelimit-reset")?;
    let digits: String = value
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    match digits.parse::<i64>().ok()? {
        ms if ms > 1_000_000_000_000 => Some(ms),
        s if s > 1_000_000_000 => Some(s * 1000),
        _ => None,
    }
}

/// The clock time `after` gives, in the zone it names, else this machine's.
fn clock_time(after: &str, at: i64) -> Option<i64> {
    let zone = after
        .split(|c: char| c.is_whitespace() || "(),.;".contains(c))
        .find_map(|word| word.parse::<chrono_tz::Tz>().ok());
    match zone {
        Some(zone) => clock_time_in(&zone, after, at),
        None => clock_time_in(&Local, after, at),
    }
}

/// The first `9pm` or `9:30am` of `after`, on the day named before it, else
/// the next one after `at`.
fn clock_time_in<Tz: TimeZone>(zone: &Tz, after: &str, at: i64) -> Option<i64> {
    let words: Vec<&str> = after
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .take(6)
        .collect();
    let (i, time) = words
        .iter()
        .enumerate()
        .find_map(|(i, w)| Some((i, twelve_hour(w)?)))?;
    let from = zone.timestamp_millis_opt(at).single()?;
    let on = |day: NaiveDate| {
        let t = zone.from_local_datetime(&day.and_time(time)).earliest()?;
        Some(t.timestamp_millis()).filter(|t| *t > at)
    };
    let today = from.date_naive();
    let named = words[..i].windows(2).find_map(|w| {
        let date = |year: i32| {
            NaiveDate::parse_from_str(&format!("{} {} {year}", w[0], w[1]), "%b %d %Y").ok()
        };
        date(today.year())
            .filter(|d| *d >= today)
            .or_else(|| date(today.year() + 1))
    });
    match named {
        Some(day) => on(day),
        None => on(today).or_else(|| on(today.succ_opt()?)),
    }
}

/// `9pm`, `9:30am`.
fn twelve_hour(word: &str) -> Option<NaiveTime> {
    let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let full = match word.contains(':') {
        true => word.to_string(),
        false => format!(
            "{}:00{}",
            word.get(..word.len().checked_sub(2)?)?,
            word.get(word.len() - 2..)?
        ),
    };
    NaiveTime::parse_from_str(&full, "%I:%M%p").ok()
}

/// When an OpenRouter key works again, from what `GET /api/v1/key` answered:
/// the last reset among its spent budgets. `None` when none is spent (the
/// account is out of credits, say) or one never resets.
pub fn openrouter_reset(key: &Value) -> Option<i64> {
    key.pointer("/data/budgets")?
        .as_array()?
        .iter()
        .filter(|b| b["remaining_usd"].as_f64().is_some_and(|left| left <= 0.0))
        .map(|b| epoch_ms(b["resets_at"].as_str()?))
        .collect::<Option<Vec<i64>>>()?
        .into_iter()
        .max()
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
    fn a_refusal_carries_the_reset_its_text_gives() {
        let at = Local
            .with_ymd_and_hms(2026, 12, 24, 18, 0, 0)
            .unwrap()
            .timestamp_millis();
        let local = |d: u32, h: u32, m: u32| {
            let t = Local.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap();
            t.timestamp_millis()
        };
        let reset = |text: &str| refusal("p", 403, text, at).map(|l| l.resets_at);
        let budget = "Org member budget limit exceeded (weekly limit). $52.00 of $50.00 used; \
                      resets 2026-12-28T00:00:00.000Z.";
        let monday = epoch_ms("2026-12-28T00:00:00Z");
        assert_eq!(reset(budget), monday);
        assert_eq!(
            reset("Error code: 403 - {'message': 'Key limit exceeded', 'resets_at': '2026-12-28T00:00:00.000Z'}"),
            monday
        );
        assert_eq!(
            reset("Rate limit exceeded x-ratelimit-reset: 1798416000000"),
            Some(1_798_416_000_000)
        );
        assert_eq!(
            reset("You've hit your limit · resets 9pm"),
            Some(local(24, 21, 0))
        );
        assert_eq!(
            reset("You've hit your limit · resets Dec 28, 9pm (Asia/Tokyo)"),
            epoch_ms("2026-12-28T21:00:00+09:00")
        );
        assert_eq!(
            reset("You've hit your limit · resets Dec 28 at 9:30pm (America/New_York)."),
            epoch_ms("2026-12-28T21:30:00-05:00")
        );
        assert_eq!(
            reset("Usage limit, resets Dec 28, 9am UTC"),
            epoch_ms("2026-12-28T09:00:00Z")
        );
        assert_eq!(reset("Usage limit · resets 9:30am"), Some(local(25, 9, 30)));
        assert_eq!(
            reset("Usage limit · resets Dec 28, 9am"),
            Some(local(28, 9, 0))
        );
        // No time, or one already gone, is a limit with no known reset.
        assert_eq!(reset("Insufficient credits"), Some(0));
        assert_eq!(reset("Budget limit, resets 2026-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            reset("The key's workspace permits only eu.openrouter.ai"),
            None
        );
    }

    #[test]
    fn a_hermes_note_is_read_like_an_omp_error() {
        let note = serde_json::json!({
            "session_id": "K", "at": 5, "status_code": 402,
            "provider": "openrouter", "message": "Insufficient credits",
        });
        let l = hermes(&note).unwrap();
        assert_eq!(
            (l.at, l.provider.as_str(), l.resets_at),
            (5, "openrouter", 0)
        );
        assert_eq!(hermes(&serde_json::json!({ "status_code": 500 })), None);
    }

    #[test]
    fn an_openrouter_key_works_again_when_its_last_spent_budget_resets() {
        let key = |budgets: Value| serde_json::json!({ "data": { "budgets": budgets } });
        let budget = |left: f64, resets: Value| serde_json::json!({ "remaining_usd": left, "resets_at": resets });
        let (mon, first) = ("2026-12-28T00:00:00.000Z", "2027-01-01T00:00:00.000Z");
        let ask = |b: Value| openrouter_reset(&key(b));
        assert_eq!(
            ask(serde_json::json!([
                budget(0.0, mon.into()),
                budget(4.0, first.into())
            ])),
            epoch_ms(mon)
        );
        assert_eq!(
            ask(serde_json::json!([
                budget(0.0, mon.into()),
                budget(-2.0, first.into())
            ])),
            epoch_ms(first)
        );
        // Nothing spent, a lifetime budget, or an answer of another shape.
        assert_eq!(ask(serde_json::json!([budget(4.0, mon.into())])), None);
        assert_eq!(ask(serde_json::json!([budget(0.0, Value::Null)])), None);
        assert_eq!(
            openrouter_reset(&serde_json::json!({ "error": "no" })),
            None
        );
    }

    #[test]
    fn a_limit_with_a_reset_time_ends_then() {
        let l = UsageLimit {
            message: "x".into(),
            resets_at: 1_000,
            ..UsageLimit::default()
        };
        assert!(active(&l, 999));
        assert!(!active(&l, 1_000));
        assert!(active(&UsageLimit::default(), i64::MAX));
    }
}
