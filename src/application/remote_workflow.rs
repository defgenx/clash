//! What a paired device may do to a workflow item, decided before anything
//! runs. The device sends an [`DeviceOp`]; [`plan`] checks it against the item
//! as the GUI last listed it and answers the one [`Step`] the server may take,
//! or why not. Nothing here posts to a forge, deletes or edits files. Rules:
//! `docs/remote.md` → *Workflows*.

use serde::Deserialize;

use crate::domain::workflow::{
    DecisionStatus, ReviewTarget, WaveState, WorkflowItem, WorkflowMode, WorkflowStatus,
};

/// A change request's note, at most.
pub const MAX_NOTE: usize = 8000;
/// Passes in one check run, at most.
pub const MAX_PASSES: usize = 5;

/// The item documents a device may read. Each is also on the backend's own
/// whitelist; this is the narrower list a phone has a use for.
pub const DEVICE_DOCS: &[&str] = &[
    "plan.md",
    "handoff.md",
    "review.md",
    "agent-review.md",
    "explain-plan.md",
    "explain-diff.md",
    "drift.md",
    "explain-plan.html",
    "explain-diff.html",
];

pub fn doc_allowed(name: &str) -> bool {
    DEVICE_DOCS.contains(&name)
}

/// What a device asks for. Read with [`parse_op`], which refuses unknown ops
/// and unknown fields, so a device cannot reach a parameter the phone does
/// not show.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum DeviceOp {
    /// Start the agent the stage is waiting for, or relaunch a dead one.
    Launch,
    /// Accept the plan; `launch` starts the implementation round too.
    ApprovePlan {
        #[serde(default)]
        launch: bool,
    },
    /// Accept the change and close the item.
    ApproveDone,
    /// Record a change request; `launch` starts its round too.
    RequestChanges {
        note: String,
        #[serde(default)]
        launch: bool,
    },
    /// End a review round whose reviewer is gone or no longer wanted.
    EndRound,
    /// Run judging/explaining passes that keep their findings local.
    Check {
        passes: Vec<String>,
        #[serde(default)]
        interactive: Option<bool>,
    },
    /// Drop an open decision nobody needs to answer.
    DropDecision { id: String },
}

/// A device's request body as an op. serde's `deny_unknown_fields` does not
/// reach a field-less variant of a tagged enum, so the keys are checked here.
pub fn parse_op(body: &serde_json::Value) -> Result<DeviceOp, String> {
    let obj = body.as_object().ok_or("expected a JSON object")?;
    let op = obj.get("op").and_then(|v| v.as_str()).ok_or("no op")?;
    let fields: &[&str] = match op {
        "launch" | "approve-done" | "end-round" => &[],
        "approve-plan" => &["launch"],
        "request-changes" => &["note", "launch"],
        "check" => &["passes", "interactive"],
        "drop-decision" => &["id"],
        _ => return Err(format!("unknown op {op:?}")),
    };
    if let Some(k) = obj
        .keys()
        .find(|k| *k != "op" && !fields.contains(&k.as_str()))
    {
        return Err(format!("{op} takes no {k:?}"));
    }
    serde_json::from_value(body.clone()).map_err(|e| e.to_string())
}

/// The one thing the server does for an accepted op.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Launch {
        phase: &'static str,
    },
    Move {
        to: WorkflowStatus,
        /// The phase to launch once the move is written.
        then_launch: Option<&'static str>,
    },
    /// Its round, when launched, runs on the phase request-changes records.
    RequestChanges {
        note: String,
        launch: bool,
    },
    EndRound,
    Check {
        passes: Vec<ReviewTarget>,
        interactive: Option<bool>,
    },
    DropDecision {
        id: String,
    },
}

/// The phases a device may launch: never `pr`, which opens pull requests.
const LAUNCHABLE: &[&str] = &["plan", "revise", "implement"];

/// Waves left to sign off, or a `waves.json` nothing can start from: the
/// item's own approvals wait, and picking waves is the desktop's dialog.
fn waves_hold(item: &WorkflowItem) -> bool {
    item.waves
        .as_ref()
        .is_some_and(|b| b.issue.is_some() || b.waves.iter().any(|w| w.state != WaveState::Done))
}

fn agent_working(item: &WorkflowItem) -> bool {
    item.meta.session_id.is_some() && item.agent_alive
}

fn recorded_phase(item: &WorkflowItem, fallback: &'static str) -> Result<&'static str, String> {
    let phase = if item.meta.phase.is_empty() {
        fallback
    } else {
        item.meta.phase.as_str()
    };
    LAUNCHABLE
        .iter()
        .copied()
        .find(|p| *p == phase)
        .ok_or_else(|| "this round opens a pull request — launch it on the desktop".to_string())
}

fn at(status: WorkflowStatus) -> String {
    format!("not at {}", status.as_str())
}

/// The passes a device may run at the item's stage: the stage's own
/// reviewer, the plan-vs-changes comparison where both exist, and the
/// stage's explainer — every one with its findings kept local.
pub fn device_passes(item: &WorkflowItem) -> Vec<ReviewTarget> {
    match item.meta.status {
        WorkflowStatus::PlanReview => vec![ReviewTarget::Plan, ReviewTarget::ExplainPlan],
        WorkflowStatus::DiffReview | WorkflowStatus::PrDraft | WorkflowStatus::PrReady => {
            let mut v = vec![ReviewTarget::Diff];
            if item.meta.mode != WorkflowMode::ReviewOnly {
                v.push(ReviewTarget::Drift);
            }
            v.push(ReviewTarget::ExplainDiff);
            v
        }
        _ => Vec::new(),
    }
}

pub fn plan(op: DeviceOp, item: &WorkflowItem) -> Result<Step, String> {
    use WorkflowStatus::*;
    let status = item.meta.status;
    match op {
        DeviceOp::Launch => {
            let phase = match status {
                Draft if item.meta.mode == WorkflowMode::Full => "plan",
                Planning | Implementing if agent_working(item) => {
                    return Err("an agent is already working on it — open its session".into())
                }
                Planning => recorded_phase(item, "plan")?,
                Implementing => recorded_phase(item, "implement")?,
                ChangesRequested => recorded_phase(item, "revise")?,
                _ => return Err(format!("nothing to launch — {}", at(status))),
            };
            Ok(Step::Launch { phase })
        }
        DeviceOp::ApprovePlan { launch } => {
            if status != PlanReview {
                return Err(format!(
                    "the plan is {}",
                    at(PlanReview).replace("not at", "not in")
                ));
            }
            if waves_hold(item) {
                return Err("this plan is in waves — pick the ones to start on the desktop".into());
            }
            Ok(Step::Move {
                to: Implementing,
                then_launch: launch.then_some("implement"),
            })
        }
        DeviceOp::ApproveDone => {
            if !matches!(status, DiffReview | PrDraft | PrReady) || !status.can_transition_to(Done)
            {
                return Err(format!("it cannot be closed — {}", at(status)));
            }
            if waves_hold(item) {
                return Err("waves are still open — sign them off on the desktop first".into());
            }
            Ok(Step::Move {
                to: Done,
                then_launch: None,
            })
        }
        DeviceOp::RequestChanges { note, launch } => {
            if !status.can_request_review() {
                return Err(format!("no change request now — {}", at(status)));
            }
            let note = note.trim();
            if note.is_empty() || note.chars().count() > MAX_NOTE {
                return Err(format!("a note of 1–{MAX_NOTE} characters"));
            }
            Ok(Step::RequestChanges {
                note: note.to_string(),
                launch,
            })
        }
        DeviceOp::EndRound => {
            if status != Reviewing {
                return Err("no review round is running".into());
            }
            Ok(Step::EndRound)
        }
        DeviceOp::Check {
            passes,
            interactive,
        } => {
            if item.run.is_some() {
                return Err("a check run is already in flight".into());
            }
            let allowed = device_passes(item);
            if allowed.is_empty() {
                return Err(format!("no checks — {}", at(status)));
            }
            if passes.is_empty() || passes.len() > MAX_PASSES {
                return Err("pick at least one check".into());
            }
            let mut out: Vec<ReviewTarget> = Vec::new();
            for p in &passes {
                let t = allowed
                    .iter()
                    .copied()
                    .find(|t| t.as_str() == p)
                    .ok_or_else(|| format!("{p:?} is not a check this stage offers"))?;
                if !out.contains(&t) {
                    out.push(t);
                }
            }
            Ok(Step::Check {
                passes: out,
                interactive,
            })
        }
        DeviceOp::DropDecision { id } => {
            let open = item
                .decisions
                .iter()
                .any(|d| d.id == id && d.status == DecisionStatus::Open);
            if !open {
                return Err("no such open decision".into());
            }
            Ok(Step::DropDecision { id })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::workflow::{WaveBoard, WaveView};

    fn item(status: WorkflowStatus) -> WorkflowItem {
        let mut i = WorkflowItem::default();
        i.meta.status = status;
        i.agent_alive = true;
        i
    }

    fn op(json: &str) -> Result<DeviceOp, String> {
        parse_op(&serde_json::from_str(json).unwrap())
    }

    #[test]
    fn only_known_ops_and_fields_parse() {
        assert_eq!(op(r#"{"op":"launch"}"#).unwrap(), DeviceOp::Launch);
        assert_eq!(
            op(r#"{"op":"approve-plan","launch":true}"#).unwrap(),
            DeviceOp::ApprovePlan { launch: true }
        );
        assert!(op(r#"{"op":"delete"}"#).is_err());
        assert!(
            op(r#"{"op":"launch","phase":"pr"}"#).is_err(),
            "no phase from the device"
        );
        assert!(op(r#"{"op":"approve-done","to":"abandoned"}"#).is_err());
        assert!(op(r#"{"op":"check","passes":["diff"],"publish":"pr-comments"}"#).is_err());
        assert!(op(r#"{}"#).is_err());
        assert!(op(r#"[]"#).is_err());
        assert!(op(r#"{"op":"request-changes","note":7}"#).is_err());
    }

    #[test]
    fn a_launch_takes_the_stage_s_phase_and_never_a_pr_round() {
        assert_eq!(
            plan(DeviceOp::Launch, &item(WorkflowStatus::Draft)),
            Ok(Step::Launch { phase: "plan" })
        );
        let mut from_plan = item(WorkflowStatus::Draft);
        from_plan.meta.mode = WorkflowMode::FromPlan;
        assert!(plan(DeviceOp::Launch, &from_plan).is_err());

        let mut queued = item(WorkflowStatus::ChangesRequested);
        assert_eq!(
            plan(DeviceOp::Launch, &queued),
            Ok(Step::Launch { phase: "revise" })
        );
        queued.meta.phase = "implement".into();
        assert_eq!(
            plan(DeviceOp::Launch, &queued),
            Ok(Step::Launch { phase: "implement" })
        );
        queued.meta.phase = "pr".into();
        assert!(plan(DeviceOp::Launch, &queued).is_err());

        assert!(plan(DeviceOp::Launch, &item(WorkflowStatus::DiffReview)).is_err());
    }

    #[test]
    fn a_working_agent_is_never_launched_twice() {
        let mut working = item(WorkflowStatus::Implementing);
        working.meta.session_id = Some("s1".into());
        assert!(plan(DeviceOp::Launch, &working).is_err());
        working.agent_alive = false;
        assert_eq!(
            plan(DeviceOp::Launch, &working),
            Ok(Step::Launch { phase: "implement" })
        );
    }

    #[test]
    fn approvals_follow_the_stage_and_wait_for_waves() {
        assert_eq!(
            plan(
                DeviceOp::ApprovePlan { launch: true },
                &item(WorkflowStatus::PlanReview)
            ),
            Ok(Step::Move {
                to: WorkflowStatus::Implementing,
                then_launch: Some("implement")
            })
        );
        assert!(plan(
            DeviceOp::ApprovePlan { launch: false },
            &item(WorkflowStatus::DiffReview)
        )
        .is_err());
        for s in [
            WorkflowStatus::DiffReview,
            WorkflowStatus::PrDraft,
            WorkflowStatus::PrReady,
        ] {
            assert_eq!(
                plan(DeviceOp::ApproveDone, &item(s)),
                Ok(Step::Move {
                    to: WorkflowStatus::Done,
                    then_launch: None
                })
            );
        }
        assert!(plan(DeviceOp::ApproveDone, &item(WorkflowStatus::PlanReview)).is_err());
        assert!(plan(DeviceOp::ApproveDone, &item(WorkflowStatus::Done)).is_err());

        let mut waved = item(WorkflowStatus::DiffReview);
        waved.waves = Some(WaveBoard {
            waves: vec![WaveView {
                id: "w1".into(),
                state: WaveState::Review,
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(plan(DeviceOp::ApproveDone, &waved).is_err());
        waved.waves.as_mut().unwrap().waves[0].state = WaveState::Done;
        assert!(plan(DeviceOp::ApproveDone, &waved).is_ok());
        waved.meta.status = WorkflowStatus::PlanReview;
        waved.waves.as_mut().unwrap().issue = Some("cycle".into());
        assert!(plan(DeviceOp::ApprovePlan { launch: false }, &waved).is_err());
    }

    #[test]
    fn a_change_request_needs_a_reviewable_stage_and_a_bounded_note() {
        let ok = plan(
            DeviceOp::RequestChanges {
                note: "  rename it  ".into(),
                launch: true,
            },
            &item(WorkflowStatus::PlanReview),
        );
        assert_eq!(
            ok,
            Ok(Step::RequestChanges {
                note: "rename it".into(),
                launch: true
            })
        );
        let s = item(WorkflowStatus::DiffReview);
        assert!(plan(
            DeviceOp::RequestChanges {
                note: " ".into(),
                launch: false
            },
            &s
        )
        .is_err());
        let long = "x".repeat(MAX_NOTE + 1);
        assert!(plan(
            DeviceOp::RequestChanges {
                note: long,
                launch: false
            },
            &s
        )
        .is_err());
        let busy = item(WorkflowStatus::Implementing);
        assert!(plan(
            DeviceOp::RequestChanges {
                note: "x".into(),
                launch: false
            },
            &busy
        )
        .is_err());
    }

    #[test]
    fn checks_are_the_stage_s_own_and_post_nothing() {
        let s = item(WorkflowStatus::DiffReview);
        let ok = plan(
            DeviceOp::Check {
                passes: vec!["diff".into(), "drift".into(), "diff".into()],
                interactive: Some(false),
            },
            &s,
        );
        assert_eq!(
            ok,
            Ok(Step::Check {
                passes: vec![ReviewTarget::Diff, ReviewTarget::Drift],
                interactive: Some(false)
            })
        );
        let check = |p: &str, i: &WorkflowItem| {
            plan(
                DeviceOp::Check {
                    passes: vec![p.into()],
                    interactive: None,
                },
                i,
            )
        };
        assert!(
            check("self-review", &s).is_err(),
            "a verdict posts to the PR"
        );
        assert!(check("respond-pr-comments", &s).is_err());
        assert!(
            check("plan", &s).is_err(),
            "a plan review at diff review reads nothing"
        );
        assert!(check("plan", &item(WorkflowStatus::PlanReview)).is_ok());
        let mut review_only = item(WorkflowStatus::DiffReview);
        review_only.meta.mode = WorkflowMode::ReviewOnly;
        assert!(check("drift", &review_only).is_err(), "no plan to compare");
        assert!(check("diff", &item(WorkflowStatus::Implementing)).is_err());
        assert!(plan(
            DeviceOp::Check {
                passes: vec![],
                interactive: None
            },
            &s
        )
        .is_err());
        let mut running = item(WorkflowStatus::DiffReview);
        running.run = Some(Default::default());
        assert!(check("diff", &running).is_err());
    }

    #[test]
    fn end_round_and_drop_need_something_to_end_or_drop() {
        assert_eq!(
            plan(DeviceOp::EndRound, &item(WorkflowStatus::Reviewing)),
            Ok(Step::EndRound)
        );
        assert!(plan(DeviceOp::EndRound, &item(WorkflowStatus::DiffReview)).is_err());
        let mut i = item(WorkflowStatus::DiffReview);
        i.decisions = vec![crate::domain::workflow::DecisionRecord {
            id: "D1".into(),
            ..Default::default()
        }];
        assert_eq!(
            plan(DeviceOp::DropDecision { id: "D1".into() }, &i),
            Ok(Step::DropDecision { id: "D1".into() })
        );
        assert!(plan(DeviceOp::DropDecision { id: "D2".into() }, &i).is_err());
        i.decisions[0].status = DecisionStatus::Answered;
        assert!(plan(DeviceOp::DropDecision { id: "D1".into() }, &i).is_err());
    }

    #[test]
    fn documents_are_a_fixed_list() {
        assert!(doc_allowed("plan.md"));
        assert!(doc_allowed("explain-diff.html"));
        for bad in [
            "meta.json",
            "../plan.md",
            "annotations.json",
            "drift.html",
            "explain-diff/3.html",
            "",
        ] {
            assert!(!doc_allowed(bad), "{bad}");
        }
    }
}
