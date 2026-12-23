//! Claude Code's transcripts as usage: tokens per answer, the provider and
//! credential each request went through, and list prices, since Claude Code
//! records none. Pure; read by `infrastructure::harness::claude`.

use serde::Deserialize;

use crate::application::usage::{call_key, Billing, Price, SessionUsage, Tokens};

/// Anthropic's list prices by model id prefix, dollars per million tokens
/// `(prefix, input, output, cache read)`; the first match wins, so a longer
/// prefix comes before the one it starts with. Cache writes are derived
/// (`Price::cost`). Haiku 5.5 is its card for prompts up to 100K tokens.
const PRICES: &[(&str, f64, f64, f64)] = &[
    ("claude-fable-5-2", 8.0, 40.0, 0.20),
    ("claude-mythos-5-2", 8.0, 40.0, 0.20),
    ("claude-fable-5-1", 10.0, 50.0, 0.25),
    ("claude-mythos-5-1", 10.0, 50.0, 0.25),
    ("claude-fable-5", 10.0, 50.0, 1.0),
    ("claude-mythos-5", 10.0, 50.0, 1.0),
    ("claude-opus-5-6", 4.0, 20.0, 0.20),
    ("claude-opus-5-5", 4.0, 20.0, 0.20),
    ("claude-opus-5", 5.0, 25.0, 0.50),
    ("claude-opus-4-8", 5.0, 25.0, 0.50),
    ("claude-opus-4-7", 5.0, 25.0, 0.50),
    ("claude-opus-4-6", 5.0, 25.0, 0.50),
    ("claude-opus-4-5", 5.0, 25.0, 0.50),
    ("claude-opus-4", 15.0, 75.0, 1.50),
    ("claude-sonnet-5-6", 2.0, 10.0, 0.10),
    ("claude-sonnet-5-5", 2.0, 10.0, 0.10),
    ("claude-sonnet-5", 2.0, 10.0, 0.20),
    ("claude-sonnet-4", 3.0, 15.0, 0.30),
    ("claude-haiku-5-5", 0.10, 0.50, 0.01),
    ("claude-haiku-4-5", 1.0, 5.0, 0.10),
];

/// The list price of `model`, wherever its id carries the family name
/// (`claude-opus-5-5[1m]`, `us.anthropic.claude-opus-5-5-v1:0`).
pub fn price(model: &str) -> Option<Price> {
    let name = &model[model.find("claude-")?..];
    PRICES
        .iter()
        .find(|(prefix, ..)| name.starts_with(prefix))
        .map(|&(_, input, output, cache_read)| Price {
            input,
            output,
            cache_read,
        })
}

/// Who pays for requests made with `credential` (`api-request-route`).
pub fn billing(credential: &str) -> Billing {
    match credential {
        "login" | "oauth" => Billing::Subscription,
        "" | "none" | "unrecorded" => Billing::Unknown,
        _ => Billing::Api,
    }
}

/// Whether a line can hold anything read here: most of a transcript's
/// bytes are request bodies and tool results.
fn worth_parsing(line: &str) -> bool {
    let head = &line.as_bytes()[..line.len().min(48)];
    let starts = |s: &str| head.starts_with(s.as_bytes());
    if starts("{\"type\":\"api-request-route\"")
        || starts("{\"type\":\"session-owner\"")
        || starts("{\"type\":\"ai-title\"")
    {
        return true;
    }
    !starts("{\"type\":\"api-request")
        && (line.contains("\"type\":\"assistant\"") || line.contains("\"type\":\"user\""))
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: String,
    cwd: String,
    is_sidechain: bool,
    is_meta: bool,
    provider: String,
    credential: String,
    via: String,
    ai_title: String,
    message: Message,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    id: String,
    model: String,
    usage: Option<Usage>,
    content: Content,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation: CacheCreation,
    speed: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CacheCreation {
    ephemeral_1h_input_tokens: u64,
}

/// A message's content, kept only as far as it is counted: the tools an
/// answer calls, and whether a user line is a tool's result.
#[derive(Default)]
struct Content {
    tools: Vec<String>,
    result: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    name: String,
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Content;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a string or a list of blocks")
            }
            fn visit_str<E>(self, _: &str) -> Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_unit<E>(self) -> Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> Result<Content, A::Error> {
                let mut out = Content::default();
                while let Some(b) = a.next_element::<Block>()? {
                    match b.kind.as_str() {
                        "tool_use" => out.tools.push(b.name),
                        "tool_result" => out.result = true,
                        _ => {}
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_any(V)
    }
}

fn epoch_ms(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.timestamp_millis())
}

/// One transcript line into its session's usage.
pub fn read_line(line: &str, out: &mut SessionUsage) {
    if !worth_parsing(line) {
        return;
    }
    let Ok(l) = serde_json::from_str::<Line>(line) else {
        return;
    };
    match l.kind.as_str() {
        "api-request-route" => {
            out.billing = billing(&l.credential);
            if !matches!(l.provider.as_str(), "" | "unrecorded") {
                out.provider = l.provider;
            }
        }
        // What a transcript older than the route lines still says.
        "session-owner" if out.billing == Billing::Unknown => out.billing = billing(&l.via),
        "ai-title" if !out.sub => out.title = l.ai_title,
        "assistant" => {
            let Some(at) = epoch_ms(&l.timestamp).filter(|at| out.tick(*at)) else {
                return;
            };
            if out.cwd.is_empty() {
                out.cwd = l.cwd;
            }
            for tool in &l.message.content.tools {
                out.tool(tool);
            }
            let Some(u) = l.message.usage else { return };
            // `<synthetic>`: an answer Claude Code wrote itself.
            if l.message.model.starts_with('<') {
                return;
            }
            let tokens = Tokens {
                input: u.input_tokens,
                output: u.output_tokens,
                cache_read: u.cache_read_input_tokens,
                cache_write: u.cache_creation_input_tokens,
            };
            let fast = if u.speed.as_deref() == Some("fast") {
                2.0
            } else {
                1.0
            };
            let cost = price(&l.message.model)
                .map(|p| p.cost(&tokens, u.cache_creation.ephemeral_1h_input_tokens) * fast);
            out.call(call_key(&l.message.id), at, &l.message.model, tokens, cost);
        }
        "user" => {
            let Some(_) = epoch_ms(&l.timestamp).filter(|at| out.tick(*at)) else {
                return;
            };
            if out.cwd.is_empty() {
                out.cwd = l.cwd;
            }
            if !out.sub && !l.is_sidechain && !l.is_meta && !l.message.content.result {
                out.prompts += 1;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> SessionUsage {
        SessionUsage {
            provider: "anthropic".into(),
            ..SessionUsage::default()
        }
    }

    const ANSWER: &str = r#"{"parentUuid":"p","isSidechain":false,"message":{"model":"claude-opus-5-5","id":"msg_1","role":"assistant","content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":1000000,"cache_creation_input_tokens":1000000,"cache_read_input_tokens":1000000,"output_tokens":1000000,"cache_creation":{"ephemeral_1h_input_tokens":1000000,"ephemeral_5m_input_tokens":0},"speed":"standard"}},"type":"assistant","timestamp":"2026-12-16T07:11:33.071Z","cwd":"/Users/me/app"}"#;

    #[test]
    fn an_answer_is_priced_at_its_models_list_price() {
        let mut s = fresh();
        read_line(
            r#"{"type":"api-request-route","provider":"anthropic","credential":"login","sessionId":"s"}"#,
            &mut s,
        );
        read_line(ANSWER, &mut s);
        // Its second content block, on a line of its own: the same answer.
        read_line(&ANSWER.replace("Bash", "Read"), &mut s);
        assert_eq!(s.calls.len(), 1);
        let c = &s.calls[0];
        assert!((c.cost.unwrap() - (4.0 + 20.0 + 0.2 + 8.0)).abs() < 1e-9);
        assert_eq!(c.tokens.total(), 4_000_000);
        let r = &s.routes[c.route];
        assert_eq!(
            (r.model.as_str(), r.provider.as_str(), r.billing),
            ("claude-opus-5-5", "anthropic", Billing::Subscription)
        );
        assert_eq!(s.cwd, "/Users/me/app");
        assert_eq!(s.tools["Bash"], 1);
        assert_eq!(s.tools["Read"], 1);
    }

    #[test]
    fn fast_answers_cost_double_and_unknown_models_have_no_price() {
        let mut s = fresh();
        read_line(&ANSWER.replace("\"standard\"", "\"fast\""), &mut s);
        assert!((s.calls[0].cost.unwrap() - 2.0 * 32.2).abs() < 1e-9);
        let mut s = fresh();
        read_line(&ANSWER.replace("claude-opus-5-5", "gpt-9"), &mut s);
        assert_eq!(s.calls[0].cost, None);
        let mut s = fresh();
        read_line(&ANSWER.replace("claude-opus-5-5", "<synthetic>"), &mut s);
        assert!(s.calls.is_empty());
    }

    #[test]
    fn prices_match_the_most_specific_family() {
        let input = |m: &str| price(m).map(|p| p.input);
        assert_eq!(input("claude-opus-5-5[1m]"), Some(4.0));
        assert_eq!(input("claude-opus-5-6"), Some(4.0));
        assert_eq!(input("claude-opus-5"), Some(5.0));
        assert_eq!(input("claude-opus-4-1-20250805"), Some(15.0));
        assert_eq!(input("us.anthropic.claude-sonnet-5-5-v1:0"), Some(2.0));
        assert_eq!(input("claude-sonnet-4-6"), Some(3.0));
        assert_eq!(input("glm-5.3"), None);
        // A longer prefix listed after its own start would never match.
        for (i, (later, ..)) in PRICES.iter().enumerate() {
            for (earlier, ..) in &PRICES[..i] {
                assert!(
                    !later.starts_with(earlier),
                    "{later} is hidden by {earlier}"
                );
            }
        }
    }

    #[test]
    fn the_credential_says_who_pays() {
        assert_eq!(billing("login"), Billing::Subscription);
        assert_eq!(billing("api-key"), Billing::Api);
        assert_eq!(billing("unrecorded"), Billing::Unknown);
        let mut s = fresh();
        read_line(r#"{"type":"session-owner","via":"login"}"#, &mut s);
        assert_eq!(s.billing, Billing::Subscription);
        read_line(
            r#"{"type":"api-request-route","provider":"unrecorded","credential":"unrecorded"}"#,
            &mut s,
        );
        assert_eq!(
            (s.billing, s.provider.as_str()),
            (Billing::Unknown, "anthropic")
        );
    }

    #[test]
    fn prompts_are_user_lines_that_are_not_tool_results() {
        let mut s = fresh();
        let user = |content: &str, extra: &str| {
            format!(
                r#"{{"type":"user","timestamp":"2026-12-16T07:11:33.071Z","cwd":"/x"{extra},"message":{{"role":"user","content":{content}}}}}"#
            )
        };
        read_line(&user("\"fix the build\"", ""), &mut s);
        read_line(&user(r#"[{"type":"text","text":"and this"}]"#, ""), &mut s);
        read_line(
            &user(
                r#"[{"type":"tool_result","tool_use_id":"t","content":"ok"}]"#,
                "",
            ),
            &mut s,
        );
        read_line(&user("\"meta\"", r#","isMeta":true"#), &mut s);
        assert_eq!(s.prompts, 2);
        s.next_file(true);
        read_line(&user("\"a subagent's brief\"", ""), &mut s);
        assert_eq!(s.prompts, 2);
        read_line(r#"{"type":"ai-title","aiTitle":"Sub"}"#, &mut s);
        assert_eq!(s.title, "");
        // A request body is never parsed, whatever it quotes.
        read_line(
            r#"{"type":"api-request-blob","message":{"role":"user","content":"\"type\":\"user\""}}"#,
            &mut s,
        );
        assert_eq!(s.prompts, 2);
    }
}
