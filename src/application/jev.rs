//! Jev — TypeSafe's decision model — in the workflow pipeline. Pure half:
//! the questions clash asks, the request, reading the answers, and what an
//! answer means once thresholded. The transport is `infrastructure::jev`;
//! the full contract is `docs/workflows.md` → *Jev*.
//!
//! Jev returns probabilities, never reasoning, so every use here is a
//! judgement clash can already make another way — Jev only sharpens it. The
//! rule all of them follow: **Jev can hold something back, never start
//! something.** Its next-step pick is a hint below clash's own checks and
//! the agents' `**Next:**` lines and never feeds autopilot; on an apply it
//! can only veto (a reviewer's `yes` and the human's auto-apply tick are
//! still both required); a decision is answered only by a click; a risky
//! change only pre-selects a deep review.

use std::collections::BTreeMap;

use crate::domain::workflow::{
    AgentReviewSummary, DecisionRecord, DecisionStatus, JevAdvice, JevAnswer, JevCache, JevEntry,
    JevPick, WorkflowItem, WorkflowStatus,
};

/// OpenRouter's Decisions endpoint.
pub const OPENROUTER_DECISIONS_URL: &str = "https://openrouter.ai/api/alpha/decisions";

/// Past this, TypeSafe runs a request in its slower, less accurate
/// long-context mode; the state is kept under it.
pub const STATE_BUDGET: usize = 24_000;

/// What `[jev]` says, resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct JevSettings {
    pub enabled: bool,
    /// `openrouter` | `custom` (any endpoint speaking the same API).
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub threshold: f64,
    pub next_step: bool,
    pub apply_veto: bool,
    pub decisions: bool,
    pub review_depth: bool,
}

impl JevSettings {
    /// Anything to ask at all.
    pub fn active(&self) -> bool {
        self.enabled && (self.next_step || self.apply_veto || self.decisions || self.review_depth)
    }
}

/// The URL requests go to.
pub fn endpoint(s: &JevSettings) -> Result<String, String> {
    let base = s.base_url.trim();
    // The key rides every request, so plain HTTP only reaches this machine.
    let local_http = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|p| {
            base.strip_prefix(p)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        });
    match s.provider.as_str() {
        "openrouter" if base.is_empty() => Ok(OPENROUTER_DECISIONS_URL.to_string()),
        "openrouter" | "custom" if base.starts_with("https://") || local_http => Ok(base.to_string()),
        "openrouter" | "custom" if base.starts_with("http://") => Err(format!(
            "jev.base_url must be https:// (the API key goes with every request); plain http is only for this machine: {base}"
        )),
        "custom" if base.is_empty() => {
            Err("jev.provider = custom needs jev.base_url (the endpoint's full URL)".into())
        }
        "openrouter" | "custom" => Err(format!("jev.base_url is not an http(s) URL: {base}")),
        other => Err(format!("unknown jev.provider: {other}")),
    }
}

/// `text` cut to at most `max` bytes on a char boundary, marked when cut.
pub fn clip(text: &str, max: usize) -> String {
    let t = text.trim();
    if t.len() <= max {
        return t.to_string();
    }
    let mut end = max.saturating_sub(20);
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[… cut at {max} bytes]", &t[..end])
}

/// A short, stable fingerprint of `parts`.
pub fn fingerprint(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.bytes().chain(std::iter::once(0x1f)) {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

// ── Questions ───────────────────────────────────────────────────────────

/// The stages where Jev is asked what comes next: the item is parked on the
/// human, so there is a choice to make.
pub fn asks_next(status: WorkflowStatus) -> bool {
    matches!(
        status,
        WorkflowStatus::PlanReview
            | WorkflowStatus::DiffReview
            | WorkflowStatus::PrDraft
            | WorkflowStatus::PrReady
    )
}

/// The `**Next:**` words Jev may choose from at `status`, with what each
/// means. Mirrors the recommender's vocabulary (`NEXT_ACTIONS` in
/// `application::workflow` and `wf-next.js`).
pub fn next_choices(status: WorkflowStatus) -> Vec<(&'static str, &'static str)> {
    let apply = (
        "apply",
        "The latest review round's findings are real and an executor should fix them now.",
    );
    let approve = (
        "approve",
        "The work at this stage is done and correct: approve it and move on.",
    );
    if status == WorkflowStatus::PlanReview {
        return vec![
            apply,
            approve,
            (
                "plan-review",
                "The plan needs an independent review (or another one) before it is approved.",
            ),
        ];
    }
    vec![
        apply,
        approve,
        (
            "code-review",
            "The code needs a review (or a fresh one after the last fix) before it is approved.",
        ),
        (
            "deep-review",
            "The change is risky or subtle enough that its review should be thorough.",
        ),
        (
            "drift",
            "The change should be compared with the plan: it may build something other than what was agreed.",
        ),
        (
            "answer-comments",
            "Reviewers' PR threads are waiting on an answer.",
        ),
    ]
}

fn choice_question(instructions: &str, choices: &[(String, String)]) -> serde_json::Value {
    let criteria: serde_json::Map<String, serde_json::Value> = choices
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    serde_json::json!({ "type": "choice", "instructions": instructions, "criteria": criteria })
}

/// What should the human do next.
pub fn next_question(status: WorkflowStatus) -> serde_json::Value {
    let choices: Vec<(String, String)> = next_choices(status)
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    choice_question(
        "This software-change workflow item is waiting on its human. Which step should come next?",
        &choices,
    )
}

/// Is a review round worth a change round.
pub fn apply_question() -> serde_json::Value {
    serde_json::json!({
        "type": "noul",
        "instructions": "Are this review round's findings worth a change round now — real defects, missing work or broken contracts an executor can fix — rather than nits, wording, style, or questions only a human can settle?",
        "criteria": {
            "true": "At least one finding is a real problem an executor should fix before approval.",
            "false": "The findings are minor, cosmetic, already handled, or need a human decision, not code."
        }
    })
}

/// How risky is the change.
pub fn risk_question() -> serde_json::Value {
    serde_json::json!({
        "type": "score",
        "instructions": "How risky is this code change to ship?",
        "criteria": [
            "Trivial: mechanical or local, low blast radius.",
            "Moderate: an ordinary feature or fix.",
            "Risky: security, data, money, concurrency, migrations, public APIs, or a wide blast radius."
        ]
    })
}

/// Which option of an open decision a careful engineer would pick.
pub fn decision_question(d: &DecisionRecord) -> Option<serde_json::Value> {
    if d.options.len() < 2 {
        return None;
    }
    let choices: Vec<(String, String)> = d
        .options
        .iter()
        .map(|o| (o.key.clone(), clip(&o.text, 600)))
        .collect();
    Some(choice_question(
        &format!(
            "An agent working this item asked: {}\nWhich option should the human pick, given the plan and the hand-off?",
            clip(&d.text, 1200)
        ),
        &choices,
    ))
}

/// A question name Jev accepts: the key's letters, digits and underscores.
pub fn question_name(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

// ── Keys and fingerprints ───────────────────────────────────────────────
// A key names a question about one thing; its fingerprint says what that
// thing looked like when Jev answered. An answer counts only while both
// still match.

pub fn next_key(item: &WorkflowItem) -> String {
    format!("next@{}:{}", item.meta.status, item.meta.iteration)
}

pub fn apply_key(round_key: &str) -> String {
    format!("apply@{round_key}")
}

pub fn decision_key(id: &str) -> String {
    format!("decision@{id}")
}

pub fn risk_key(item: &WorkflowItem) -> String {
    format!("risk@{}", item.meta.iteration)
}

/// The latest judging round (explanations judge nothing).
fn latest_judging(item: &WorkflowItem) -> Option<&AgentReviewSummary> {
    item.last_agent_review.as_ref()
}

/// What the next-step question read: the stage, the latest round and its
/// call, what is open, and what the agent said comes next.
pub fn next_fingerprint(item: &WorkflowItem) -> String {
    let round = latest_judging(item)
        .map(|r| format!("{}:{}:{:?}:{}", r.target, r.round, r.apply, r.next))
        .unwrap_or_default();
    let open: Vec<&str> = item
        .decisions
        .iter()
        .filter(|d| d.status == DecisionStatus::Open)
        .map(|d| d.id.as_str())
        .collect();
    let handoff = item.handoff.as_ref().map(|h| h.next.as_str()).unwrap_or("");
    fingerprint(&[
        item.meta.status.as_str(),
        &item.meta.iteration.to_string(),
        &round,
        &item.open_annotations.to_string(),
        &open.join(","),
        handoff,
        &item.meta.applied_review_key,
    ])
}

pub fn decision_fingerprint(d: &DecisionRecord) -> String {
    let opts: Vec<String> = d
        .options
        .iter()
        .map(|o| format!("{}={}", o.key, o.text))
        .collect();
    fingerprint(&[&d.text, &opts.join("|")])
}

// ── What to ask ─────────────────────────────────────────────────────────

/// One question to send: where its answer is cached, what it read, and the
/// question itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub key: String,
    pub fingerprint: String,
    pub question: serde_json::Value,
}

fn fresh(cache: &JevCache, key: &str, fp: &str) -> bool {
    cache.entries.get(key).is_some_and(|e| e.fingerprint == fp)
}

/// Everything worth asking about `item` that `cache` cannot answer yet.
/// `rounds` are the review round keys whose apply is worth scoring;
/// `diff_hash` is the item's current diff, when it has one.
pub fn plan_asks(
    item: &WorkflowItem,
    s: &JevSettings,
    cache: &JevCache,
    rounds: &[String],
    diff_hash: Option<&str>,
) -> Vec<Ask> {
    let mut out = Vec::new();
    if !s.active() {
        return out;
    }
    let status = item.meta.status;
    if s.next_step && asks_next(status) {
        let (key, fp) = (next_key(item), next_fingerprint(item));
        if !fresh(cache, &key, &fp) {
            out.push(Ask {
                key,
                fingerprint: fp,
                question: next_question(status),
            });
        }
    }
    out.extend(apply_asks(s, cache, rounds));
    if s.decisions {
        for d in item
            .decisions
            .iter()
            .filter(|d| d.status == DecisionStatus::Open)
        {
            let (key, fp) = (decision_key(&d.id), decision_fingerprint(d));
            if fresh(cache, &key, &fp) {
                continue;
            }
            if let Some(question) = decision_question(d) {
                out.push(Ask {
                    key,
                    fingerprint: fp,
                    question,
                });
            }
        }
    }
    // A change exists to score only past the plan.
    if s.review_depth && asks_next(status) && status != WorkflowStatus::PlanReview {
        if let Some(hash) = diff_hash.filter(|h| !h.is_empty()) {
            let key = risk_key(item);
            if !fresh(cache, &key, hash) {
                out.push(Ask {
                    key,
                    fingerprint: hash.to_string(),
                    question: risk_question(),
                });
            }
        }
    }
    out
}

/// The apply questions `cache` cannot answer yet, for round keys `rounds`.
pub fn apply_asks(s: &JevSettings, cache: &JevCache, rounds: &[String]) -> Vec<Ask> {
    if !s.enabled || !s.apply_veto {
        return Vec::new();
    }
    rounds
        .iter()
        // A round is immutable once written, so its key is its fingerprint.
        .filter(|r| !fresh(cache, &apply_key(r), r))
        .map(|r| Ask {
            key: apply_key(r),
            fingerprint: r.clone(),
            question: apply_question(),
        })
        .collect()
}

/// The judging rounds worth scoring: not applied yet, and either the latest
/// one or one whose reviewer said `Apply: yes` (the rounds an automatic
/// apply could take), as round keys.
pub fn rounds_to_score(rounds: &[AgentReviewSummary], applied: &[String]) -> Vec<String> {
    let judging: Vec<&AgentReviewSummary> = rounds
        .iter()
        .filter(|r| !crate::domain::workflow::ReviewTarget::name_explains(&r.target))
        .collect();
    let last = judging.len().saturating_sub(1);
    judging
        .iter()
        .enumerate()
        .filter(|(i, r)| *i == last || r.apply == Some(true))
        .map(|(_, r)| crate::application::workflow::review_round_key(&r.target, r.round))
        .filter(|k| !applied.contains(k))
        .collect()
}

/// What Jev reads about the item: its identity and stage, the plan and the
/// hand-off, the latest review round, what is open, and the change. Kept
/// under [`STATE_BUDGET`] so a request stays in Jev's fast mode.
#[derive(Debug, Clone, Default)]
pub struct StateParts<'a> {
    pub plan: &'a str,
    pub handoff: &'a str,
    pub latest_round: &'a str,
    pub diff: &'a str,
}

pub fn state_json(item: &WorkflowItem, parts: &StateParts) -> serde_json::Value {
    let decisions: Vec<serde_json::Value> = item
        .decisions
        .iter()
        .filter(|d| d.status == DecisionStatus::Open)
        .map(|d| serde_json::json!({ "id": d.id, "question": clip(&d.text, 600), "recommended": d.recommended }))
        .collect();
    let mut state = serde_json::json!({
        "item": item.meta.title,
        "stage": item.meta.status.as_str(),
        "iteration": item.meta.iteration,
        "open_diff_comments": item.open_annotations,
        "open_decisions": decisions,
    });
    let mut put = |k: &str, v: &str, max: usize| {
        if !v.trim().is_empty() {
            state[k] = serde_json::Value::String(clip(v, max));
        }
    };
    // The budget, split by what decides most: the latest round, then the
    // plan, then the change, then the hand-off.
    put("latest_review_round", parts.latest_round, 8_000);
    put("plan", parts.plan, 6_000);
    put("change", parts.diff, 6_000);
    put("handoff", parts.handoff, 3_000);
    state
}

/// The request body: one state, every question at once (Jev answers them in
/// parallel).
pub fn request_body(model: &str, state: &serde_json::Value, asks: &[Ask]) -> serde_json::Value {
    let questions: serde_json::Map<String, serde_json::Value> = asks
        .iter()
        .map(|a| (question_name(&a.key), a.question.clone()))
        .collect();
    serde_json::json!({ "model": model, "state": state, "questions": questions })
}

// ── Answers ─────────────────────────────────────────────────────────────

fn prob(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().filter(|p| (0.0..=1.0).contains(p))
}

/// The answers in a response, by question name. Lenient: an answer missing a
/// field, or a value outside [0, 1], reads as no answer — never as a yes.
/// Accepts OpenRouter's `answers` wrapper and a bare map of answers.
pub fn parse_answers(body: &str) -> Result<BTreeMap<String, JevAnswer>, String> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("Jev answered something that is not JSON: {e}"))?;
    if let Some(err) = v.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("error");
        return Err(format!("Jev refused: {msg}"));
    }
    let map = v
        .get("answers")
        .and_then(|a| a.as_object())
        .or_else(|| v.as_object())
        .ok_or("Jev answered without answers")?;
    let mut out = BTreeMap::new();
    for (name, a) in map {
        let Some(kind) = a.get("type").and_then(|t| t.as_str()) else {
            continue;
        };
        let probabilities: BTreeMap<String, f64> = a
            .get("probabilities")
            .and_then(|p| p.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| prob(v).map(|p| (k.clone(), p)))
                    .collect()
            })
            .unwrap_or_default();
        out.insert(
            name.clone(),
            JevAnswer {
                kind: kind.to_string(),
                noul: a.get("noul").and_then(prob),
                choice: a.get("choice").and_then(|c| c.as_str()).map(str::to_string),
                score: a
                    .get("score")
                    .and_then(|s| s.as_f64())
                    .filter(|s| s.is_finite() && *s >= 0.0),
                probabilities,
                confidence: a.get("confidence").and_then(prob),
            },
        );
    }
    Ok(out)
}

/// Fold a response's answers into the cache, one entry per ask that got one.
pub fn record(
    cache: &mut JevCache,
    asks: &[Ask],
    answers: &BTreeMap<String, JevAnswer>,
    model: &str,
    now: i64,
) {
    for a in asks {
        if let Some(answer) = answers.get(&question_name(&a.key)) {
            cache.entries.insert(
                a.key.clone(),
                JevEntry {
                    fingerprint: a.fingerprint.clone(),
                    at: now,
                    model: model.to_string(),
                    answer: answer.clone(),
                },
            );
        }
    }
}

// ── What the answers mean ───────────────────────────────────────────────

/// A choice made with at least `threshold` probability on its own label.
fn confident_choice(a: &JevAnswer, threshold: f64) -> Option<JevPick> {
    let label = a.choice.as_ref()?;
    let p = *a.probabilities.get(label)?;
    (p >= threshold).then(|| JevPick {
        label: label.clone(),
        p,
    })
}

/// `a`'s probabilities over `labels`, likeliest first: what Jev weighed,
/// shown as it is and never acted on.
fn spread(a: &JevAnswer, labels: &[&str]) -> Vec<JevPick> {
    let mut out: Vec<JevPick> = labels
        .iter()
        .filter_map(|l| {
            a.probabilities.get(*l).map(|p| JevPick {
                label: l.to_string(),
                p: *p,
            })
        })
        .collect();
    out.sort_by(|x, y| y.p.total_cmp(&x.p).then_with(|| x.label.cmp(&y.label)));
    out
}

/// A risk score at or past this asks for a deep review: most of the weight
/// is on the top level.
pub const DEEP_AT: f64 = 1.5;

/// Round keys Jev is confident are not worth a change round. A missing or
/// unreadable answer vetoes nothing.
pub fn vetoed(cache: &JevCache, s: &JevSettings, rounds: &[String]) -> Vec<String> {
    if !s.enabled || !s.apply_veto {
        return Vec::new();
    }
    rounds
        .iter()
        .filter(|r| {
            cache
                .entries
                .get(&apply_key(r))
                .filter(|e| &e.fingerprint == *r)
                .and_then(|e| e.answer.noul)
                .is_some_and(|p| p <= 1.0 - s.threshold)
        })
        .cloned()
        .collect()
}

/// What Jev advises on `item` as it stands, from `cache`. `None` when Jev is
/// off or has nothing current to say.
pub fn advice(item: &WorkflowItem, cache: &JevCache, s: &JevSettings) -> Option<JevAdvice> {
    if !s.active() {
        return None;
    }
    let current = |key: &str, fp: &str| cache.entries.get(key).filter(|e| e.fingerprint == fp);
    let mut out = JevAdvice {
        threshold: s.threshold,
        ..Default::default()
    };
    if s.next_step && asks_next(item.meta.status) {
        let vocab: Vec<&str> = next_choices(item.meta.status)
            .iter()
            .map(|(k, _)| *k)
            .collect();
        let entry = current(&next_key(item), &next_fingerprint(item));
        out.next = entry
            .and_then(|e| confident_choice(&e.answer, s.threshold))
            .filter(|p| vocab.contains(&p.label.as_str()));
        if let Some(e) = entry {
            out.next_spread = spread(&e.answer, &vocab);
            out.asked_at = out.asked_at.max(e.at);
        }
    }
    if s.apply_veto {
        for (key, e) in &cache.entries {
            let Some(round) = key.strip_prefix("apply@") else {
                continue;
            };
            if e.fingerprint == round {
                if let Some(p) = e.answer.noul {
                    out.apply.insert(round.to_string(), p);
                }
            }
        }
        let rounds: Vec<String> = out.apply.keys().cloned().collect();
        out.vetoed = vetoed(cache, s, &rounds);
    }
    if s.decisions {
        for d in item
            .decisions
            .iter()
            .filter(|d| d.status == DecisionStatus::Open)
        {
            let entry = current(&decision_key(&d.id), &decision_fingerprint(d));
            let pick = entry
                .and_then(|e| confident_choice(&e.answer, s.threshold))
                .filter(|p| d.options.iter().any(|o| o.key == p.label));
            if let Some(pick) = pick {
                out.decisions.insert(d.id.clone(), pick);
            }
            let keys: Vec<&str> = d.options.iter().map(|o| o.key.as_str()).collect();
            if let Some(e) = entry {
                if let Some(top) = spread(&e.answer, &keys).into_iter().next() {
                    out.leanings.insert(d.id.clone(), top);
                }
                out.asked_at = out.asked_at.max(e.at);
            }
        }
    }
    if s.review_depth {
        // The risk is asked per iteration; within one, the latest answer.
        let entry = cache.entries.get(&risk_key(item));
        out.risk = entry.and_then(|e| e.answer.score);
        out.deep = out.risk.is_some_and(|r| r >= DEEP_AT);
        if out.risk.is_some() {
            out.asked_at = out.asked_at.max(entry.map_or(0, |e| e.at));
        }
    }
    if s.apply_veto {
        for (key, e) in &cache.entries {
            if key
                .strip_prefix("apply@")
                .is_some_and(|r| r == e.fingerprint)
            {
                out.asked_at = out.asked_at.max(e.at);
            }
        }
    }
    let empty = out.next.is_none()
        && out.next_spread.is_empty()
        && out.apply.is_empty()
        && out.decisions.is_empty()
        && out.leanings.is_empty()
        && out.risk.is_none();
    (!empty).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::workflow::{DecisionOption, WorkflowMeta};

    fn on() -> JevSettings {
        JevSettings {
            enabled: true,
            provider: "openrouter".into(),
            model: "typesafe/jev-1.14".into(),
            base_url: String::new(),
            threshold: 0.9,
            next_step: true,
            apply_veto: true,
            decisions: true,
            review_depth: true,
        }
    }

    fn item(status: WorkflowStatus) -> WorkflowItem {
        WorkflowItem {
            meta: WorkflowMeta {
                title: "Auth".into(),
                status,
                iteration: 2,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn decision(id: &str) -> DecisionRecord {
        DecisionRecord {
            id: id.into(),
            text: "Keep the flag?".into(),
            options: vec![
                DecisionOption {
                    key: "a".into(),
                    text: "keep".into(),
                },
                DecisionOption {
                    key: "b".into(),
                    text: "drop".into(),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_endpoint_is_openrouters_unless_told_otherwise() {
        let mut s = on();
        assert_eq!(endpoint(&s).unwrap(), OPENROUTER_DECISIONS_URL);
        s.provider = "custom".into();
        assert!(endpoint(&s).is_err(), "custom needs a URL");
        s.base_url = "https://jev.internal/decisions".into();
        assert_eq!(endpoint(&s).unwrap(), "https://jev.internal/decisions");
        s.base_url = "ftp://x".into();
        assert!(endpoint(&s).is_err());
        // The key goes with every request: plain HTTP reaches this machine only.
        s.base_url = "http://jev.example.com/decisions".into();
        assert!(endpoint(&s).is_err());
        s.base_url = "http://127.0.0.1:8080/decisions".into();
        assert!(endpoint(&s).is_ok());
        s.base_url = "http://127.0.0.1.evil.example/decisions".into();
        assert!(
            endpoint(&s).is_err(),
            "a look-alike host is not this machine"
        );
        s.provider = "other".into();
        assert!(endpoint(&s).is_err());
    }

    #[test]
    fn a_parked_item_asks_every_question_once() {
        let mut it = item(WorkflowStatus::DiffReview);
        it.decisions = vec![decision("D1")];
        let asks = plan_asks(
            &it,
            &on(),
            &JevCache::default(),
            &["diff:1".into()],
            Some("h1"),
        );
        let keys: Vec<_> = asks.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "next@diff-review:2",
                "apply@diff:1",
                "decision@D1",
                "risk@2"
            ]
        );

        // Answered and unchanged: nothing more to ask.
        let mut cache = JevCache::default();
        let mut answers = BTreeMap::new();
        for a in &asks {
            answers.insert(
                question_name(&a.key),
                JevAnswer {
                    kind: "noul".into(),
                    noul: Some(0.5),
                    ..Default::default()
                },
            );
        }
        record(&mut cache, &asks, &answers, "m", 1);
        assert!(plan_asks(&it, &on(), &cache, &["diff:1".into()], Some("h1")).is_empty());
        // A changed diff re-asks the risk only.
        let again = plan_asks(&it, &on(), &cache, &["diff:1".into()], Some("h2"));
        assert_eq!(
            again.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(),
            ["risk@2"]
        );
    }

    #[test]
    fn jev_off_or_working_asks_nothing_it_should_not() {
        let mut s = on();
        s.enabled = false;
        assert!(plan_asks(
            &item(WorkflowStatus::DiffReview),
            &s,
            &JevCache::default(),
            &[],
            Some("h")
        )
        .is_empty());
        // An agent is working: no next step, and no risk without a diff.
        let asks = plan_asks(
            &item(WorkflowStatus::Implementing),
            &on(),
            &JevCache::default(),
            &[],
            None,
        );
        assert!(asks.is_empty());
        // The plan stage has no change to score.
        let asks = plan_asks(
            &item(WorkflowStatus::PlanReview),
            &on(),
            &JevCache::default(),
            &[],
            Some("h"),
        );
        assert_eq!(
            asks.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(),
            ["next@plan-review:2"]
        );
    }

    #[test]
    fn answers_are_read_leniently_and_never_as_a_yes_by_default() {
        let body = r#"{"id":"gen-dec-1","model":"typesafe/jev-1.14-20261101","answers":{
            "next_diff_review_2":{"type":"choice","choice":"approve","confidence":0.8,"probabilities":{"approve":0.93,"code_review":0.07}},
            "apply_diff_1":{"type":"noul","noul":0.04},
            "bad":{"type":"noul","noul":7},
            "risk_2":{"type":"score","score":1.8,"probabilities":{"0":0,"1":0.2,"2":0.8}},
            "nope":{"type":"refusal"}
        },"usage":{"input_tokens":400,"output_tokens":40}}"#;
        let a = parse_answers(body).unwrap();
        assert_eq!(a["next_diff_review_2"].choice.as_deref(), Some("approve"));
        assert_eq!(a["apply_diff_1"].noul, Some(0.04));
        assert_eq!(a["bad"].noul, None, "out of range is no answer");
        assert_eq!(a["risk_2"].score, Some(1.8));
        assert_eq!(a["nope"].kind, "refusal");
        let err = parse_answers(r#"{"error":{"code":402,"message":"Insufficient credits"}}"#)
            .unwrap_err();
        assert!(err.contains("Insufficient credits"));
        assert!(parse_answers("not json").is_err());
        // The direct shape (no wrapper) reads the same.
        let bare = parse_answers(r#"{"is_urgent":{"type":"noul","noul":0.999}}"#).unwrap();
        assert_eq!(bare["is_urgent"].noul, Some(0.999));
    }

    #[test]
    fn advice_is_thresholded_and_only_about_the_item_as_it_is() {
        let mut it = item(WorkflowStatus::DiffReview);
        it.decisions = vec![decision("D1"), decision("D2")];
        let asks = plan_asks(
            &it,
            &on(),
            &JevCache::default(),
            &["diff:1".into(), "diff:2".into()],
            Some("h"),
        );
        let ans = |kind: &str, f: &dyn Fn(&mut JevAnswer)| {
            let mut a = JevAnswer {
                kind: kind.into(),
                ..Default::default()
            };
            f(&mut a);
            a
        };
        let mut answers = BTreeMap::new();
        answers.insert(
            question_name("next@diff-review:2"),
            ans("choice", &|a| {
                a.choice = Some("code-review".into());
                a.probabilities.insert("code-review".into(), 0.95);
            }),
        );
        answers.insert(
            question_name("apply@diff:1"),
            ans("noul", &|a| a.noul = Some(0.05)),
        );
        answers.insert(
            question_name("apply@diff:2"),
            ans("noul", &|a| a.noul = Some(0.6)),
        );
        answers.insert(
            question_name("decision@D1"),
            ans("choice", &|a| {
                a.choice = Some("b".into());
                a.probabilities.insert("b".into(), 0.97);
            }),
        );
        answers.insert(
            question_name("decision@D2"),
            ans("choice", &|a| {
                a.choice = Some("a".into());
                a.probabilities.insert("a".into(), 0.6);
            }),
        );
        answers.insert(
            question_name("risk@2"),
            ans("score", &|a| a.score = Some(1.7)),
        );
        let mut cache = JevCache::default();
        record(&mut cache, &asks, &answers, "m", 1);

        let adv = advice(&it, &cache, &on()).unwrap();
        assert_eq!(adv.next.as_ref().unwrap().label, "code-review");
        assert_eq!(adv.vetoed, ["diff:1"], "only a confident no vetoes");
        assert_eq!(
            adv.decisions.keys().collect::<Vec<_>>(),
            ["D1"],
            "a 0.6 pick is no pick"
        );
        assert!(adv.deep);
        // Shown, not acted on: the 0.6 leaning, the spread, when it answered.
        assert_eq!(
            adv.leanings["D2"],
            JevPick {
                label: "a".into(),
                p: 0.6
            }
        );
        assert_eq!(adv.leanings["D1"].label, "b");
        assert_eq!(adv.next_spread[0].label, "code-review");
        assert_eq!(adv.asked_at, 1);

        // The item moved on: the next-step answer no longer applies.
        it.open_annotations = 3;
        assert!(advice(&it, &cache, &on()).unwrap().next.is_none());
        // A pick outside the stage's vocabulary is ignored.
        let mut plan = item(WorkflowStatus::PlanReview);
        let asks = plan_asks(&plan, &on(), &JevCache::default(), &[], None);
        let mut wrong = BTreeMap::new();
        wrong.insert(
            question_name(&asks[0].key),
            ans("choice", &|a| {
                a.choice = Some("drift".into());
                a.probabilities.insert("drift".into(), 0.99);
            }),
        );
        let mut c2 = JevCache::default();
        record(&mut c2, &asks, &wrong, "m", 1);
        plan.decisions.clear();
        assert!(advice(&plan, &c2, &on()).is_none());
    }

    #[test]
    fn an_unsure_next_step_is_shown_as_a_spread_and_picks_nothing() {
        let it = item(WorkflowStatus::PlanReview);
        let asks = plan_asks(&it, &on(), &JevCache::default(), &[], None);
        let mut answers = BTreeMap::new();
        let mut a = JevAnswer {
            kind: "choice".into(),
            choice: Some("apply".into()),
            ..Default::default()
        };
        for (l, p) in [
            ("apply", 0.5),
            ("approve", 0.41),
            ("plan-review", 0.09),
            ("drift", 0.3),
        ] {
            a.probabilities.insert(l.into(), p);
        }
        answers.insert(question_name(&asks[0].key), a);
        let mut cache = JevCache::default();
        record(&mut cache, &asks, &answers, "m", 7);
        let adv = advice(&it, &cache, &on()).unwrap();
        assert!(adv.next.is_none(), "0.5 is under the threshold");
        let labels: Vec<_> = adv.next_spread.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(
            labels,
            ["apply", "approve", "plan-review"],
            "the stage's words only, likeliest first"
        );
        assert_eq!(adv.asked_at, 7);
    }

    #[test]
    fn the_rounds_scored_are_the_latest_and_the_ones_an_apply_could_take() {
        let r = |target: &str, round, apply| AgentReviewSummary {
            target: target.into(),
            round,
            apply,
            ..Default::default()
        };
        let rounds = vec![
            r("diff", 1, Some(true)),
            r("diff", 2, Some(false)),
            r("explain-diff", 1, None),
            r("drift", 1, None),
        ];
        assert_eq!(rounds_to_score(&rounds, &[]), ["diff:1", "drift:1"]);
        assert_eq!(rounds_to_score(&rounds, &["diff:1".into()]), ["drift:1"]);
        assert!(rounds_to_score(&[], &[]).is_empty());
    }

    #[test]
    fn the_state_stays_in_the_fast_mode_budget() {
        let it = item(WorkflowStatus::DiffReview);
        let big = "x".repeat(100_000);
        let parts = StateParts {
            plan: &big,
            handoff: &big,
            latest_round: &big,
            diff: &big,
        };
        let state = state_json(&it, &parts);
        assert!(
            state.to_string().len() < STATE_BUDGET,
            "{}",
            state.to_string().len()
        );
        let body = request_body(
            "typesafe/jev-1.14",
            &state,
            &plan_asks(&it, &on(), &JevCache::default(), &[], None),
        );
        assert_eq!(body["model"], "typesafe/jev-1.14");
        assert!(body["questions"]["next_diff_review_2"]["criteria"]["approve"].is_string());
        // Cutting never splits a character.
        assert!(clip(&"é".repeat(50), 31).is_char_boundary(0));
    }
}
