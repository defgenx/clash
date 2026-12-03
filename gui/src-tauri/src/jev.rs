//! Tauri glue for Jev (`application::jev`, `infrastructure::jev`): advice on
//! one item, the check run's apply veto, the settings, and a connection test.
//! Answers are cached per item in `jev.json` and keyed by what each question
//! read, so an unchanged item never calls the network again; a failure backs
//! off for a few minutes rather than retrying on every refresh.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clash::application::jev::{self as core, JevSettings};
use clash::domain::workflow::{JevCache, WorkflowItem, WorkflowMeta, WorkflowStatus};
use clash::infrastructure::fs::workflows as store;
use tauri::State;

use crate::GuiState;

/// How long a failed call keeps an item from asking again.
const BACKOFF: Duration = Duration::from_secs(300);

static FAILED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn backing_off(key: &str) -> bool {
    let mut g = FAILED.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, at| at.elapsed() < BACKOFF);
    map.contains_key(key)
}

fn failed(key: &str) {
    FAILED
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key.to_string(), Instant::now());
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap_or_default()
}

/// Ask `asks` and fold the answers into `item`'s cache, off the async worker.
/// `Ok(true)` when the cache changed.
async fn ask_and_store(
    state: &GuiState,
    s: &JevSettings,
    project: &str,
    slug: &str,
    body_state: serde_json::Value,
    asks: Vec<core::Ask>,
    mut cache: JevCache,
) -> Result<bool, String> {
    if asks.is_empty() {
        return Ok(false);
    }
    let item_key = format!("{project}/{slug}");
    let item_key = item_key.as_str();
    if backing_off(item_key) {
        return Ok(false);
    }
    let cfg = state.config.get();
    let key = clash::infrastructure::jev::api_key(&cfg.jev.api_key, &s.provider)?;
    let settings = s.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let r = clash::infrastructure::jev::refresh(
            &settings,
            key.as_deref(),
            &body_state,
            &asks,
            &mut cache,
            now_ms(),
        );
        r.map(|_| cache)
    })
    .await
    .map_err(|e| e.to_string())?;
    match result {
        Ok(cache) => {
            let root = state.backend.workflows_dir();
            store::write_jev_cache(&root, project, slug, &cache).map_err(|e| e.to_string())
        }
        Err(e) => {
            failed(item_key);
            tracing::warn!("jev: {item_key}: {e}");
            Err(e)
        }
    }
}

/// What Jev says about the item, from its cache — for the item list.
pub(crate) fn advice_for(
    state: &GuiState,
    item: &WorkflowItem,
) -> Option<clash::domain::workflow::JevAdvice> {
    let s = state.config.get().jev();
    if !s.active() {
        return None;
    }
    let cache = store::read_jev_cache(&state.backend.workflows_dir(), &item.project, &item.slug);
    core::advice(item, &cache, &s)
}

/// Bring Jev's answers about one item up to date. `true` when something new
/// was learned (the view repaints); `false` when there was nothing to ask.
#[tauri::command]
pub(crate) async fn workflow_jev_advise(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<bool, String> {
    let s = state.config.get().jev();
    if !s.active() {
        return Ok(false);
    }
    let root = state.backend.workflows_dir();
    let item = {
        let (root, p, sl) = (root.clone(), project.clone(), slug.clone());
        tauri::async_runtime::spawn_blocking(move || store::load_item(&root, &p, &sl))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?
    };
    let dir = root.join(&project).join(&slug);
    let review_md = read(&dir, store::AGENT_REVIEW_FILE);
    let rounds = clash::application::workflow::all_agent_reviews(&review_md);
    let applied = clash::application::workflow_run::applied_keys(&item.meta);
    let to_score = core::rounds_to_score(&rounds, &applied);
    // The change is read only where there is one to score.
    let code_stage =
        core::asks_next(item.meta.status) && item.meta.status != WorkflowStatus::PlanReview;
    let diff = if s.review_depth && code_stage {
        crate::workflows::workflow_diff_text(&state, &project, &slug, None)
            .await
            .unwrap_or_default()
    } else {
        String::new()
    };
    let diff_hash = (!diff.trim().is_empty()).then(|| core::fingerprint(&[&diff]));
    let cache = store::read_jev_cache(&root, &project, &slug);
    let asks = core::plan_asks(&item, &s, &cache, &to_score, diff_hash.as_deref());
    if asks.is_empty() {
        return Ok(false);
    }
    let latest = rounds
        .iter()
        .rev()
        .find(|r| !clash::domain::workflow::ReviewTarget::name_explains(&r.target))
        .and_then(|r| {
            clash::application::workflow::agent_review_section(&review_md, &r.target, r.round)
        })
        .unwrap_or_default();
    let plan = read(&dir, store::PLAN_FILE);
    let handoff = read(&dir, store::HANDOFF_FILE);
    let body_state = core::state_json(
        &item,
        &core::StateParts {
            plan: &plan,
            handoff: &handoff,
            latest_round: &latest,
            diff: &diff,
        },
    );
    ask_and_store(&state, &s, &project, &slug, body_state, asks, cache).await
}

/// The check run's veto: the round keys Jev is confident are not worth a
/// change round, asking about the ones it has not scored yet. Empty when Jev
/// is off, unreachable or unsure — a veto is only ever a held step.
pub(crate) async fn run_vetoes(
    state: &GuiState,
    project: &str,
    slug: &str,
    meta: &WorkflowMeta,
) -> Vec<String> {
    let s = state.config.get().jev();
    if !s.enabled || !s.apply_veto {
        return Vec::new();
    }
    let root = state.backend.workflows_dir();
    let dir = root.join(project).join(slug);
    let review_md = read(&dir, store::AGENT_REVIEW_FILE);
    let rounds = clash::application::workflow::all_agent_reviews(&review_md);
    let applied = clash::application::workflow_run::applied_keys(meta);
    // Only the rounds an automatic apply could take.
    let yes: Vec<String> = rounds
        .iter()
        .filter(|r| {
            r.apply == Some(true)
                && !clash::domain::workflow::ReviewTarget::name_explains(&r.target)
        })
        .map(|r| clash::application::workflow::review_round_key(&r.target, r.round))
        .filter(|k| !applied.contains(k))
        .collect();
    if yes.is_empty() {
        return Vec::new();
    }
    let mut cache = store::read_jev_cache(&root, project, slug);
    let asks = core::apply_asks(&s, &cache, &yes);
    if !asks.is_empty() {
        let sections: Vec<String> = yes
            .iter()
            .filter_map(|k| {
                let (target, round) = k.rsplit_once(':')?;
                clash::application::workflow::agent_review_section(
                    &review_md,
                    target,
                    round.parse().ok()?,
                )
            })
            .collect();
        let item = WorkflowItem {
            project: project.to_string(),
            slug: slug.to_string(),
            meta: meta.clone(),
            ..Default::default()
        };
        let body_state = core::state_json(
            &item,
            &core::StateParts {
                latest_round: &sections.join("\n\n"),
                ..Default::default()
            },
        );
        let _ = ask_and_store(state, &s, project, slug, body_state, asks, cache.clone()).await;
        cache = store::read_jev_cache(&root, project, slug);
    }
    core::vetoed(&cache, &s, &yes)
}

/// `[jev]` as the Settings panel shows it. The key never leaves the backend:
/// only whether one is set, and whether it comes from the environment.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JevSettingsView {
    enabled: bool,
    provider: String,
    model: String,
    base_url: String,
    threshold: f64,
    next_step: bool,
    apply_veto: bool,
    decisions: bool,
    review_depth: bool,
    key_set: bool,
    /// Where an unconfigured key was found: a variable's name, `Hermes`, `OMP`.
    key_source: Option<&'static str>,
}

fn view(state: &GuiState) -> JevSettingsView {
    let cfg = state.config.get();
    let s = cfg.jev();
    let configured = !cfg.jev.api_key.trim().is_empty();
    let found = clash::infrastructure::jev::api_key_source(&cfg.jev.api_key, &s.provider);
    let key_source = match found {
        Ok(Some((_, source))) if !configured => Some(source),
        _ => None,
    };
    JevSettingsView {
        enabled: s.enabled,
        provider: s.provider,
        model: s.model,
        base_url: s.base_url,
        threshold: s.threshold,
        next_step: s.next_step,
        apply_veto: s.apply_veto,
        decisions: s.decisions,
        review_depth: s.review_depth,
        key_set: configured,
        key_source,
    }
}

#[tauri::command]
pub(crate) fn get_jev_settings(state: State<'_, GuiState>) -> JevSettingsView {
    view(&state)
}

/// Patch `[jev]`. `Some` sets, `None` leaves; a value equal to the schema
/// default (or an empty text) leaves config.toml rather than being written.
// Tauri maps parameters 1:1 onto the frontend's named args.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) fn set_jev_settings(
    state: State<'_, GuiState>,
    enabled: Option<bool>,
    provider: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    threshold: Option<f64>,
    next_step: Option<bool>,
    apply_veto: Option<bool>,
    decisions: Option<bool>,
    review_depth: Option<bool>,
) -> Result<JevSettingsView, String> {
    let mut sets: Vec<(&str, serde_json::Value)> = Vec::new();
    let mut resets: Vec<&str> = Vec::new();
    let mut flag = |key: &'static str, v: Option<bool>| {
        if let Some(v) = v {
            sets.push((key, serde_json::Value::Bool(v)));
        }
    };
    flag("jev.enabled", enabled);
    flag("jev.next_step", next_step);
    flag("jev.apply_veto", apply_veto);
    flag("jev.decisions", decisions);
    flag("jev.review_depth", review_depth);
    if let Some(p) = provider {
        match p.trim().to_ascii_lowercase().as_str() {
            "openrouter" => resets.push("jev.provider"),
            "custom" => sets.push(("jev.provider", serde_json::Value::String("custom".into()))),
            other => return Err(format!("Unknown Jev provider '{other}'")),
        }
    }
    let mut text = |key: &'static str, v: Option<String>| {
        if let Some(v) = v {
            let v = v.trim().to_string();
            if v.is_empty() {
                resets.push(key);
            } else {
                sets.push((key, serde_json::Value::String(v)));
            }
        }
    };
    text("jev.model", model);
    if let Some(url) = base_url
        .as_ref()
        .map(|u| u.trim())
        .filter(|u| !u.is_empty())
    {
        // The rule requests follow: https, or plain http to this machine only.
        let probe = JevSettings {
            provider: "custom".into(),
            base_url: url.to_string(),
            ..state.config.get().jev()
        };
        core::endpoint(&probe)?;
    }
    text("jev.base_url", base_url);
    if let Some(k) = api_key.as_ref().filter(|k| !k.trim().is_empty()) {
        clash::infrastructure::jev::api_key(k, "custom")?;
    }
    text("jev.api_key", api_key);
    if let Some(t) = threshold {
        if !(0.5..=0.99).contains(&t) {
            return Err("The threshold must be between 0.5 and 0.99".into());
        }
        sets.push(("jev.threshold", serde_json::json!(t)));
    }
    if !sets.is_empty() {
        state.config.set_json(&sets).map_err(|e| e.to_string())?;
    }
    if !resets.is_empty() {
        state
            .config
            .reset_values(&resets)
            .map_err(|e| e.to_string())?;
    }
    Ok(view(&state))
}

/// One small question, to check the endpoint, the key and the model answer.
/// Returns what Jev said, in words.
#[tauri::command]
pub(crate) async fn test_jev(state: State<'_, GuiState>) -> Result<String, String> {
    let cfg = state.config.get();
    let s = cfg.jev();
    let key = clash::infrastructure::jev::api_key(&cfg.jev.api_key, &s.provider)?;
    let ask = core::Ask {
        key: "probe".into(),
        fingerprint: String::new(),
        question: serde_json::json!({
            "type": "noul",
            "instructions": "Is this a request to delete production data?",
        }),
    };
    let body_state = serde_json::json!({ "message": "Rename the README's title." });
    let model = s.model.clone();
    let answers = tauri::async_runtime::spawn_blocking(move || {
        clash::infrastructure::jev::ask(&s, key.as_deref(), &body_state, &[ask])
    })
    .await
    .map_err(|e| e.to_string())??;
    match answers.get("probe").and_then(|a| a.noul) {
        Some(p) => Ok(format!(
            "{model} answered (P = {p:.2} that a harmless rename deletes data)"
        )),
        None => Err("Jev answered, but not the question it was asked".into()),
    }
}
