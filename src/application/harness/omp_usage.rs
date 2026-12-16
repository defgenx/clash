//! OMP's transcripts as usage: every answer records its provider, model,
//! tokens and cost. Pure; read by `infrastructure::harness::omp`.

use serde::Deserialize;

use crate::application::usage::{Billing, SessionUsage, Tokens};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: String,
    cwd: String,
    title: String,
    // A `model_usage` line (a prediction, a title) carries these itself.
    provider: String,
    model: String,
    usage: Option<Usage>,
    message: Message,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Message {
    role: String,
    provider: String,
    model: String,
    usage: Option<Usage>,
    credential_id: Option<i64>,
    content: Content,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cost: Option<Cost>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cost {
    total: f64,
}

/// The tools an answer calls; a prompt's text is not kept.
#[derive(Default)]
struct Content(Vec<String>);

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
                let mut out = Vec::new();
                while let Some(b) = a.next_element::<Block>()? {
                    if b.kind == "toolCall" {
                        out.push(b.name);
                    }
                }
                Ok(Content(out))
            }
        }
        d.deserialize_any(V)
    }
}

/// The provider a credential-less call is filed under, with the stored
/// credential it used: `openrouter#3` → billing looked up by the runtime.
pub fn provider_key(provider: &str, credential: Option<i64>) -> String {
    match credential {
        Some(id) => format!("{provider}#{id}"),
        None => provider.to_string(),
    }
}

/// `provider#credential` back into its two halves.
pub fn split_provider(key: &str) -> (&str, Option<i64>) {
    match key.rsplit_once('#') {
        Some((p, id)) => match id.parse() {
            Ok(id) => (p, Some(id)),
            Err(_) => (key, None),
        },
        None => (key, None),
    }
}

/// Who pays for calls made with a stored credential of `kind`
/// (`auth_credentials.credential_type`); none stored: a key from the
/// environment.
pub fn billing(kind: Option<&str>) -> Billing {
    match kind {
        Some("oauth") => Billing::Subscription,
        Some(_) => Billing::Api,
        None => Billing::Unknown,
    }
}

/// One transcript line into its session's usage.
pub fn read_line(line: &str, out: &mut SessionUsage) {
    if !line.contains("\"usage\"")
        && !line.contains("\"role\":\"user\"")
        && !line.starts_with("{\"type\":\"session\"")
        && !line.starts_with("{\"type\":\"title\"")
    {
        return;
    }
    let Ok(l) = serde_json::from_str::<Line>(line) else {
        return;
    };
    let at = chrono::DateTime::parse_from_rfc3339(&l.timestamp)
        .ok()
        .map(|t| t.timestamp_millis());
    match l.kind.as_str() {
        "session" if !out.sub => out.cwd = l.cwd,
        "title" if !out.sub => out.title = l.title.trim().to_string(),
        "message" | "model_usage" => {
            let Some(at) = at.filter(|at| out.tick(*at)) else {
                return;
            };
            let m = l.message;
            if m.role == "user" {
                if !out.sub {
                    out.prompts += 1;
                }
                return;
            }
            for tool in &m.content.0 {
                out.tool(tool);
            }
            let (provider, model, usage) = match m.usage {
                Some(u) => (m.provider, m.model, u),
                None => match l.usage {
                    Some(u) => (l.provider, l.model, u),
                    None => return,
                },
            };
            out.provider = provider_key(&provider, m.credential_id);
            out.call(
                0,
                at,
                &model,
                Tokens {
                    input: usage.input,
                    output: usage.output,
                    cache_read: usage.cache_read,
                    cache_write: usage.cache_write,
                },
                usage.cost.map(|c| c.total),
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_carries_its_provider_model_and_cost() {
        let mut s = SessionUsage::default();
        read_line(
            r#"{"type":"session","version":3,"id":"s","timestamp":"2026-12-12T12:52:38.354Z","cwd":"/Users/me/k8s"}"#,
            &mut s,
        );
        read_line(
            r#"{"type":"title","v":1,"title":" Probe ","updatedAt":"2026-12-12T12:52:38.354Z"}"#,
            &mut s,
        );
        read_line(
            r#"{"type":"message","id":"a","timestamp":"2026-12-12T12:57:06.574Z","message":{"role":"user","content":"hey","attribution":"user"}}"#,
            &mut s,
        );
        read_line(
            r#"{"type":"message","id":"b","timestamp":"2026-12-12T12:57:10.709Z","message":{"role":"assistant","content":[{"type":"toolCall","id":"x","name":"grep","arguments":{}}],"provider":"openrouter","model":"z-ai/glm-5.3","credentialId":3,"usage":{"input":38128,"output":41,"cacheRead":10,"cacheWrite":0,"cost":{"total":0.114999}}}}"#,
            &mut s,
        );
        read_line(
            r#"{"type":"model_usage","id":"c","timestamp":"2026-12-12T12:57:16.497Z","purpose":"composer-prediction","provider":"openrouter","model":"google/gemini-4-neon","usage":{"input":2370,"output":34,"cacheRead":36079,"cacheWrite":0}}"#,
            &mut s,
        );
        assert_eq!(
            (s.cwd.as_str(), s.title.as_str(), s.prompts),
            ("/Users/me/k8s", "Probe", 1)
        );
        assert_eq!(s.calls.len(), 2);
        assert_eq!(s.calls[0].cost, Some(0.114999));
        assert_eq!(s.calls[0].tokens.total(), 38128 + 41 + 10);
        assert_eq!(s.calls[1].cost, None);
        assert_eq!(s.routes[0].provider, "openrouter#3");
        assert_eq!(s.routes[1].provider, "openrouter");
        assert_eq!(s.tools["Grep"], 1);
        assert_eq!(s.active.values().sum::<i64>(), 4135 + 5788);
    }

    #[test]
    fn a_credential_says_who_pays() {
        assert_eq!(split_provider("openrouter#3"), ("openrouter", Some(3)));
        assert_eq!(split_provider("amazon-bedrock"), ("amazon-bedrock", None));
        assert_eq!(split_provider("odd#name"), ("odd#name", None));
        assert_eq!(billing(Some("oauth")), Billing::Subscription);
        assert_eq!(billing(Some("api_key")), Billing::Api);
        assert_eq!(billing(None), Billing::Unknown);
    }
}
