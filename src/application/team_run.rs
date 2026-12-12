//! A running clash team (`docs/teams.md` → *How a team runs*): its members,
//! each an ordinary clash session on its own agent, the task board and the
//! messages between them. Members act on it with `clash team …`; clash
//! delivers what is due through each member's prompt. Pure: the store is
//! `infrastructure::team_runs`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::application::teams::{self, TeamPreset, LEAD_NAME};
use crate::domain::entities::{AgentKind, Session};

/// The human, as a sender or a receiver.
pub const YOU: &str = "you";
/// Every member but the sender.
pub const ALL: &str = "all";
/// What opens every message clash delivers to a member.
pub const MESSAGE_MARK: &str = "[clash team ";
/// Messages kept once delivered, newest last.
pub const KEEP_MESSAGES: usize = 400;
pub const MAX_TASKS: usize = 200;
pub const MAX_TEXT: usize = 16 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamRun {
    /// The lead's session id.
    pub id: String,
    pub preset: String,
    pub name: String,
    pub cwd: String,
    pub created_at: i64,
    /// The lead first, then the roles in the preset's order.
    pub members: Vec<Member>,
    pub tasks: Vec<RunTask>,
    pub messages: Vec<RunMessage>,
    /// Role → the command `task done` runs before it accepts.
    pub gate: BTreeMap<String, String>,
    pub next_task: u32,
    pub next_message: u64,
    /// The lead stopped and its members were stashed with it.
    pub stopped: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// One member, as it was when the run started: a later edit of the preset
/// changes the next run, never this one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
    pub name: String,
    pub agent: String,
    pub model: String,
    pub effort: String,
    pub tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    /// Flags whoever started the run added (a keeper's autonomy).
    pub flags: Vec<String>,
    pub color: String,
    pub description: String,
    /// Its first prompt, before the messages that start it.
    pub brief: String,
    /// Empty until its first message starts it.
    pub session_id: String,
    pub started_at: i64,
}

impl Member {
    pub fn kind(&self) -> AgentKind {
        AgentKind::parse(&self.agent)
    }

    pub fn is_lead(&self) -> bool {
        self.name == LEAD_NAME
    }

    /// Its launch flags: model, effort, tool limits, then the starter's.
    pub fn args(&self) -> Vec<String> {
        let mut out = crate::application::team_harness::member_args(
            self.kind(),
            &self.model,
            &self.effort,
            &self.tools,
            &self.disallowed_tools,
        );
        out.extend(self.flags.iter().cloned());
        out
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    InProgress,
    Completed,
    #[default]
    #[serde(other)]
    Pending,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Pending => "pending",
            TaskStatus::InProgress => "in_progress",
            TaskStatus::Completed => "completed",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunTask {
    pub id: u32,
    pub subject: String,
    pub detail: String,
    pub owner: String,
    pub status: TaskStatus,
    pub blocked_by: Vec<u32>,
    pub result: String,
    pub created_by: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunMessage {
    pub id: u64,
    pub from: String,
    pub to: String,
    pub text: String,
    pub at: i64,
    pub delivered: bool,
    /// Empty for a message a member or you wrote; else what clash says
    /// (`task`, `done`, `idle`).
    pub event: String,
}

// ── Starting ─────────────────────────────────────────────────────────

/// A new run of `p` led by session `lead`: the lead and every role, none of
/// the roles started yet.
pub fn new_run(p: &TeamPreset, lead: &str, cwd: &str, now: i64) -> TeamRun {
    let mut members = vec![Member {
        name: LEAD_NAME.to_string(),
        agent: teams::lead_kind(p).as_str().to_string(),
        model: p.model.clone(),
        session_id: lead.to_string(),
        started_at: now,
        ..Member::default()
    }];
    members.extend(p.roles.iter().map(|r| Member {
        name: r.name.clone(),
        agent: teams::role_kind(p, r).as_str().to_string(),
        model: r.model.clone(),
        effort: r.effort.clone(),
        tools: r.tools.clone(),
        disallowed_tools: r.disallowed_tools.clone(),
        color: r.color.clone(),
        description: r.description.clone(),
        brief: teams::member_prompt(p, r),
        ..Member::default()
    }));
    let mut run = TeamRun {
        id: lead.to_string(),
        preset: p.id.clone(),
        name: if p.name.is_empty() {
            p.id.clone()
        } else {
            p.name.clone()
        },
        cwd: cwd.to_string(),
        created_at: now,
        members,
        gate: p.gate.clone(),
        next_task: 1,
        next_message: 1,
        ..TeamRun::default()
    };
    set_lead_model(&mut run, &p.model);
    run
}

/// Gives the lead `model` and settles every `inherit` role on it: the lead's
/// model on the lead's agent, else that agent's default.
pub fn set_lead_model(run: &mut TeamRun, model: &str) {
    run.members[0].model = model.to_string();
    let kind = run.members[0].kind();
    for m in run.members.iter_mut().skip(1) {
        if m.model == "inherit" {
            m.model = if m.kind() == kind {
                model.to_string()
            } else {
                String::new()
            };
        }
    }
}

impl TeamRun {
    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.name == name)
    }

    pub fn member_mut(&mut self, name: &str) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.name == name)
    }

    /// The member running in session `sid`.
    pub fn member_by_session(&self, sid: &str) -> Option<&Member> {
        self.members
            .iter()
            .find(|m| !m.session_id.is_empty() && m.session_id == sid)
    }

    pub fn task(&self, id: u32) -> Option<&RunTask> {
        self.tasks.iter().find(|t| t.id == id)
    }

    fn push(&mut self, from: &str, to: &str, text: &str, event: &str, now: i64) {
        let id = self.next_message.max(1);
        self.next_message = id + 1;
        self.messages.push(RunMessage {
            id,
            from: from.to_string(),
            to: to.to_string(),
            text: text.to_string(),
            at: now,
            // Nothing delivers to you: you read it in the team's view.
            delivered: to == YOU,
            event: event.to_string(),
        });
        trim_delivered(&mut self.messages);
    }

    /// Whether every task `t` waits on is completed.
    fn unblocked(&self, t: &RunTask) -> bool {
        t.blocked_by.iter().all(|b| {
            self.task(*b)
                .is_none_or(|bt| bt.status == TaskStatus::Completed)
        })
    }

    /// Tell `t`'s owner about it, once it is theirs and nothing blocks it.
    fn hand_out(&mut self, id: u32, by: &str, now: i64) {
        let Some(t) = self.task(id).cloned() else {
            return;
        };
        if t.owner.is_empty()
            || t.owner == by
            || t.status != TaskStatus::Pending
            || !self.unblocked(&t)
        {
            return;
        }
        let text = task_text(&t);
        self.push(by, &t.owner, &text, "task", now);
    }
}

fn trim_delivered(msgs: &mut Vec<RunMessage>) {
    let delivered = msgs.iter().filter(|m| m.delivered).count();
    if delivered > KEEP_MESSAGES {
        let mut drop = delivered - KEEP_MESSAGES;
        msgs.retain(|m| {
            if drop > 0 && m.delivered {
                drop -= 1;
                false
            } else {
                true
            }
        });
    }
}

fn task_text(t: &RunTask) -> String {
    let mut s = format!("Task #{} is yours: {}", t.id, t.subject);
    if !t.detail.is_empty() {
        s.push_str("\n\n");
        s.push_str(&t.detail);
    }
    s.push_str(&format!(
        "\n\nStart it with `{cli} task start {0}`; when it is done, \
         `{cli} task done {0} --result \"<what you did>\"`.",
        t.id,
        cli = teams::TEAM_CLI
    ));
    s
}

fn check_text(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("say something".into());
    }
    if t.len() > MAX_TEXT {
        return Err(format!("at most {} KB", MAX_TEXT / 1024));
    }
    Ok(t.to_string())
}

// ── What members do ──────────────────────────────────────────────────

/// `by` (a member or [`YOU`]) messages `to` (a member, [`ALL`] or [`YOU`]).
pub fn send(run: &mut TeamRun, by: &str, to: &str, text: &str, now: i64) -> Result<(), String> {
    let text = check_text(text)?;
    let to = to.trim();
    if to == ALL {
        let names: Vec<String> = run
            .members
            .iter()
            .map(|m| m.name.clone())
            .filter(|n| n != by)
            .collect();
        for n in names {
            run.push(by, &n, &text, "", now);
        }
        return Ok(());
    }
    if to != YOU && run.member(to).is_none() {
        return Err(format!("no member {to} (members: {})", names(run)));
    }
    if to == by {
        return Err("that is you".into());
    }
    run.push(by, to, &text, "", now);
    Ok(())
}

fn names(run: &TeamRun) -> String {
    run.members
        .iter()
        .map(|m| m.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A new task; its owner hears of it once nothing blocks it.
pub fn add_task(
    run: &mut TeamRun,
    by: &str,
    subject: &str,
    detail: &str,
    owner: &str,
    after: &[u32],
    now: i64,
) -> Result<u32, String> {
    let subject = check_text(subject)?;
    if subject.contains('\n') || subject.chars().count() > 200 {
        return Err("subject: one line, at most 200 characters".into());
    }
    if detail.len() > MAX_TEXT {
        return Err(format!("detail: at most {} KB", MAX_TEXT / 1024));
    }
    let owner = owner.trim();
    if !owner.is_empty() && run.member(owner).is_none() {
        return Err(format!("no member {owner} (members: {})", names(run)));
    }
    if let Some(b) = after.iter().find(|b| run.task(**b).is_none()) {
        return Err(format!("no task #{b}"));
    }
    if run.tasks.len() >= MAX_TASKS {
        return Err(format!("a team holds at most {MAX_TASKS} tasks"));
    }
    let id = run.next_task.max(1);
    run.next_task = id + 1;
    run.tasks.push(RunTask {
        id,
        subject,
        detail: detail.trim().to_string(),
        owner: owner.to_string(),
        blocked_by: after.to_vec(),
        created_by: by.to_string(),
        updated_at: now,
        ..RunTask::default()
    });
    run.hand_out(id, by, now);
    Ok(id)
}

/// Give task `id` to `owner`, who hears of it once nothing blocks it.
pub fn assign(run: &mut TeamRun, by: &str, id: u32, owner: &str, now: i64) -> Result<(), String> {
    if run.member(owner).is_none() {
        return Err(format!("no member {owner} (members: {})", names(run)));
    }
    let t = task_mut(run, id)?;
    if t.status == TaskStatus::Completed {
        return Err(format!("task #{id} is done"));
    }
    t.owner = owner.to_string();
    t.status = TaskStatus::Pending;
    t.updated_at = now;
    run.hand_out(id, by, now);
    Ok(())
}

fn task_mut(run: &mut TeamRun, id: u32) -> Result<&mut RunTask, String> {
    run.tasks
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("no task #{id}"))
}

/// `by` starts task `id`: one with no owner becomes theirs. Only its owner
/// or the lead may.
pub fn start_task(run: &mut TeamRun, by: &str, id: u32, now: i64) -> Result<(), String> {
    let blocked = {
        let t = run.task(id).ok_or_else(|| format!("no task #{id}"))?;
        (!run.unblocked(t)).then(|| t.blocked_by.clone())
    };
    let t = task_mut(run, id)?;
    if !t.owner.is_empty() && t.owner != by && by != LEAD_NAME {
        return Err(format!("task #{id} is {}'s", t.owner));
    }
    if t.status == TaskStatus::Completed {
        return Err(format!("task #{id} is done"));
    }
    if let Some(b) = blocked {
        let list: Vec<String> = b.iter().map(|x| format!("#{x}")).collect();
        return Err(format!("task #{id} waits on {}", list.join(", ")));
    }
    if t.owner.is_empty() {
        t.owner = by.to_string();
    }
    t.status = TaskStatus::InProgress;
    t.updated_at = now;
    Ok(())
}

/// The gate `task done` runs for task `id` done by `by`: its owner's role's.
pub fn gate_for<'a>(run: &'a TeamRun, id: u32, by: &str) -> Option<&'a str> {
    let owner = run
        .task(id)
        .map(|t| t.owner.as_str())
        .filter(|o| !o.is_empty())
        .unwrap_or(by);
    run.gate.get(owner).map(String::as_str)
}

/// `by` completes task `id`: the lead hears of it, and each task it
/// unblocks goes to its owner.
pub fn complete_task(
    run: &mut TeamRun,
    by: &str,
    id: u32,
    result: &str,
    now: i64,
) -> Result<(), String> {
    if result.len() > MAX_TEXT {
        return Err(format!("result: at most {} KB", MAX_TEXT / 1024));
    }
    let t = task_mut(run, id)?;
    if !t.owner.is_empty() && t.owner != by && by != LEAD_NAME {
        return Err(format!("task #{id} is {}'s", t.owner));
    }
    if t.status == TaskStatus::Completed {
        return Err(format!("task #{id} is already done"));
    }
    if t.owner.is_empty() {
        t.owner = by.to_string();
    }
    t.status = TaskStatus::Completed;
    t.result = result.trim().to_string();
    t.updated_at = now;
    let t = t.clone();
    if by != LEAD_NAME {
        let mut text = format!("{by} finished task #{}: {}", t.id, t.subject);
        if !t.result.is_empty() {
            text.push_str("\n\n");
            text.push_str(&t.result);
        }
        run.push(by, LEAD_NAME, &text, "done", now);
    }
    let waiting: Vec<u32> = run
        .tasks
        .iter()
        .filter(|w| w.blocked_by.contains(&id))
        .map(|w| w.id)
        .collect();
    for w in waiting {
        run.hand_out(w, LEAD_NAME, now);
    }
    Ok(())
}

/// The lead hears that `name` ended a turn with work still in progress.
pub fn idle_notice(run: &mut TeamRun, name: &str, now: i64) -> bool {
    if name == LEAD_NAME {
        return false;
    }
    let open: Vec<String> = run
        .tasks
        .iter()
        .filter(|t| t.owner == name && t.status == TaskStatus::InProgress)
        .map(|t| format!("#{} {}", t.id, t.subject))
        .collect();
    if open.is_empty() {
        return false;
    }
    let text = format!(
        "{name} stopped with {} still in progress — ask it where it stands, \
         or mark the task done yourself.",
        open.join("; ")
    );
    run.push(name, LEAD_NAME, &text, "idle", now);
    true
}

// ── Delivery ─────────────────────────────────────────────────────────

/// Each member's undelivered messages, oldest first.
pub fn due(run: &TeamRun) -> BTreeMap<String, Vec<RunMessage>> {
    let mut out: BTreeMap<String, Vec<RunMessage>> = BTreeMap::new();
    for m in run.messages.iter().filter(|m| !m.delivered) {
        if run.member(&m.to).is_some() {
            out.entry(m.to.clone()).or_default().push(m.clone());
        }
    }
    out
}

/// What a member is sent for `msgs`, in one prompt.
pub fn delivery_text(run: &TeamRun, msgs: &[RunMessage]) -> String {
    msgs.iter()
        .map(|m| {
            let what = match m.event.as_str() {
                "task" => "a task",
                "done" => "a finished task",
                "idle" => "a note",
                _ => "a message",
            };
            format!(
                "{MESSAGE_MARK}{} · {what} from {}]\n{}",
                run.preset, m.from, m.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The prompt that starts `member` with `msgs`: its brief, then them.
pub fn first_prompt(run: &TeamRun, member: &Member, msgs: &[RunMessage]) -> String {
    format!("{}\n\n{}", member.brief, delivery_text(run, msgs))
}

pub fn mark_delivered(run: &mut TeamRun, ids: &[u64]) {
    for m in run.messages.iter_mut() {
        if ids.contains(&m.id) {
            m.delivered = true;
        }
    }
    trim_delivered(&mut run.messages);
}

// ── The board ────────────────────────────────────────────────────────

/// `clash team board` as `me` sees it.
pub fn board_text(run: &TeamRun, me: &str) -> String {
    let mut out = format!(
        "Team {} ({}) — you are {me}\n\nMembers:\n",
        run.name, run.preset
    );
    for m in &run.members {
        let model = if m.model.is_empty() {
            "default model"
        } else {
            &m.model
        };
        let state = if m.session_id.is_empty() {
            "not started — starts with its first message"
        } else {
            "started"
        };
        out.push_str(&format!(
            "  {:<14} {} · {model} · {state}\n",
            m.name, m.agent
        ));
        if !m.description.is_empty() {
            out.push_str(&format!("  {:<14} {}\n", "", m.description));
        }
    }
    out.push_str("\nTasks:\n");
    if run.tasks.is_empty() {
        out.push_str("  none yet\n");
    }
    for t in &run.tasks {
        let owner = if t.owner.is_empty() {
            "nobody"
        } else {
            &t.owner
        };
        let mut line = format!("  #{} [{}] {owner}: {}", t.id, t.status.as_str(), t.subject);
        if !t.blocked_by.is_empty() {
            let b: Vec<String> = t.blocked_by.iter().map(|x| format!("#{x}")).collect();
            line.push_str(&format!(" (after {})", b.join(", ")));
        }
        out.push_str(&line);
        out.push('\n');
        if !t.result.is_empty() {
            out.push_str(&format!("      result: {}\n", first_line(&t.result)));
        }
    }
    out
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

/// The run's tasks in the team view's shape.
pub fn view_tasks(run: &TeamRun) -> Vec<teams::Task> {
    run.tasks
        .iter()
        .map(|t| teams::Task {
            id: t.id.to_string(),
            subject: t.subject.clone(),
            description: if t.result.is_empty() {
                t.detail.clone()
            } else {
                format!("{}\n\nResult: {}", t.detail, t.result)
                    .trim()
                    .to_string()
            },
            owner: t.owner.clone(),
            status: t.status.as_str().to_string(),
            blocked_by: t.blocked_by.iter().map(|b| b.to_string()).collect(),
            blocks: run
                .tasks
                .iter()
                .filter(|o| o.blocked_by.contains(&t.id))
                .map(|o| o.id.to_string())
                .collect(),
            ..teams::Task::default()
        })
        .collect()
}

/// Runs kept this long after their last activity once the lead stopped.
pub const KEEP_STOPPED_MS: i64 = 30 * 24 * 3_600_000;

/// When anything last happened in the run.
pub fn last_activity(run: &TeamRun) -> i64 {
    let msgs = run.messages.iter().map(|m| m.at);
    let tasks = run.tasks.iter().map(|t| t.updated_at);
    let members = run.members.iter().map(|m| m.started_at);
    msgs.chain(tasks)
        .chain(members)
        .fold(run.created_at, i64::max)
}

/// Whether a run can go: its lead stopped, and nothing happened for
/// [`KEEP_STOPPED_MS`].
pub fn expired(run: &TeamRun, now: i64) -> bool {
    run.stopped && now - last_activity(run) > KEEP_STOPPED_MS
}

// ── The team view ────────────────────────────────────────────────────

/// What a member's session is doing, in the team view's words.
fn doing(row: Option<&Session>) -> (&'static str, Option<bool>) {
    use crate::domain::entities::SessionStatus as S;
    match row {
        None => ("not started", None),
        Some(r) if !r.is_running => ("stopped", Some(false)),
        Some(r) => match r.status {
            S::Starting => ("starting", Some(true)),
            S::Running | S::Thinking => ("working", Some(true)),
            S::Prompting => ("waiting for your approval", Some(true)),
            S::Errored => ("errored", Some(false)),
            _ => ("at its prompt", Some(false)),
        },
    }
}

/// The run as the team view shows it, its members' state read from the
/// session list.
pub fn live_view(run: &TeamRun, sessions: &[Session]) -> teams::TeamLive {
    let row = |sid: &str| -> Option<&Session> {
        (!sid.is_empty())
            .then(|| sessions.iter().find(|s| s.id == sid))
            .flatten()
    };
    let lead_running = row(&run.id).is_some_and(|s| s.is_running);
    let members = run
        .members
        .iter()
        .map(|m| {
            let (what, active) = doing(row(&m.session_id));
            let task = run
                .tasks
                .iter()
                .find(|t| t.owner == m.name && t.status == TaskStatus::InProgress)
                .map(|t| format!("#{} {}", t.id, t.subject))
                .unwrap_or_default();
            teams::MemberView {
                name: m.name.clone(),
                session_id: m.session_id.clone(),
                agent: m.agent.clone(),
                agent_type: crate::application::team_harness::harness(m.kind())
                    .label()
                    .to_string(),
                model: m.model.clone(),
                color: m.color.clone(),
                lead: m.is_lead(),
                is_active: active,
                joined_at: m.started_at,
                backend_type: "clash".into(),
                doing: what.to_string(),
                task,
                ..teams::MemberView::default()
            }
        })
        .collect();
    let color = |name: &str| {
        run.member(name)
            .map(|m| m.color.clone())
            .unwrap_or_default()
    };
    let messages = run
        .messages
        .iter()
        .rev()
        .take(teams::MAX_MESSAGES)
        .rev()
        .map(|m| teams::MessageView {
            from: m.from.clone(),
            to: m.to.clone(),
            at: chrono::DateTime::from_timestamp_millis(m.at)
                .map(|d| d.to_rfc3339())
                .unwrap_or_default(),
            summary: first_line(&m.text).chars().take(120).collect(),
            text: m.text.clone(),
            read: m.delivered,
            event: m.event.clone(),
            color: color(&m.from),
        })
        .collect();
    // What members asked you, newest last, until you answer.
    let last_yours = run
        .messages
        .iter()
        .filter(|m| m.from == YOU)
        .map(|m| m.id)
        .max()
        .unwrap_or(0);
    let needs_you = if lead_running {
        run.messages
            .iter()
            .filter(|m| m.to == YOU && m.id > last_yours)
            .map(|m| teams::NeedsYou {
                kind: "question".into(),
                text: m.text.clone(),
                from: m.from.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };
    teams::TeamLive {
        team: teams::TeamInfo {
            name: run.name.clone(),
            lead_session_id: run.id.clone(),
            created_at: run.created_at,
            preset: Some(run.preset.clone()),
        },
        members,
        tasks: view_tasks(run),
        messages,
        needs_you,
        orphaned: !lead_running && row(&run.id).is_none(),
        gone: 0,
    }
}

/// Members other than the lead whose sessions run: what stopping the lead
/// would stop.
pub fn running_members(run: &TeamRun, sessions: &[Session]) -> u32 {
    run.members
        .iter()
        .filter(|m| !m.is_lead() && !m.session_id.is_empty())
        .filter(|m| {
            sessions
                .iter()
                .any(|s| s.id == m.session_id && s.is_running)
        })
        .count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::teams::Role;

    fn preset() -> TeamPreset {
        TeamPreset {
            id: "crew".into(),
            name: "Crew".into(),
            agent: "omp".into(),
            roles: vec![
                Role {
                    name: "dev".into(),
                    description: "writes code".into(),
                    agent: "claude".into(),
                    model: "opus".into(),
                    ..Role::default()
                },
                Role {
                    name: "qa".into(),
                    description: "tests".into(),
                    ..Role::default()
                },
            ],
            gate: BTreeMap::from([("dev".to_string(), "make test".to_string())]),
            ..TeamPreset::default()
        }
    }

    fn run() -> TeamRun {
        new_run(&preset(), "lead-sid", "/repo", 1)
    }

    #[test]
    fn an_inherit_role_takes_the_lead_model_only_on_the_lead_agent() {
        let mut p = preset();
        p.model = "gpt-5".into();
        p.roles[0].model = "inherit".into();
        p.roles[1].model = "inherit".into();
        let mut r = new_run(&p, "lead", "/repo", 1);
        assert_eq!(
            r.member("dev").unwrap().model,
            "",
            "dev runs on another agent"
        );
        assert_eq!(r.member("qa").unwrap().model, "gpt-5");
        set_lead_model(&mut r, "other");
        assert_eq!(r.member("qa").unwrap().model, "gpt-5", "already settled");
        assert!(!r
            .member("qa")
            .unwrap()
            .args()
            .contains(&"inherit".to_string()));
    }

    #[test]
    fn a_run_mixes_agents_and_starts_only_its_lead() {
        let r = run();
        let agents: Vec<(&str, &str, &str)> = r
            .members
            .iter()
            .map(|m| (m.name.as_str(), m.agent.as_str(), m.session_id.as_str()))
            .collect();
        assert_eq!(
            agents,
            vec![
                (LEAD_NAME, "omp", "lead-sid"),
                ("dev", "claude", ""),
                ("qa", "omp", "")
            ]
        );
        assert_eq!(r.member("dev").unwrap().args(), vec!["--model", "opus"]);
        assert_eq!(r.member_by_session("lead-sid").unwrap().name, LEAD_NAME);
        assert!(r.member_by_session("").is_none());
    }

    #[test]
    fn a_task_reaches_its_owner_once_nothing_blocks_it() {
        let mut r = run();
        let a = add_task(&mut r, LEAD_NAME, "build it", "the API", "dev", &[], 2).unwrap();
        let b = add_task(&mut r, LEAD_NAME, "test it", "", "qa", &[a], 2).unwrap();
        let d = due(&r);
        assert_eq!(d.len(), 1);
        assert!(d["dev"][0]
            .text
            .starts_with("Task #1 is yours: build it\n\nthe API"));
        assert!(start_task(&mut r, "qa", b, 3)
            .unwrap_err()
            .contains("waits on #1"));
        assert!(start_task(&mut r, "qa", a, 3)
            .unwrap_err()
            .contains("dev's"));
        start_task(&mut r, "dev", a, 3).unwrap();
        complete_task(&mut r, "dev", a, "done, see api.rs", 4).unwrap();
        let d = due(&r);
        assert_eq!(d[LEAD_NAME][0].event, "done");
        assert!(d[LEAD_NAME][0].text.contains("see api.rs"));
        assert_eq!(d["qa"][0].event, "task");
        assert_eq!(gate_for(&r, a, "dev"), Some("make test"));
        assert_eq!(gate_for(&r, b, "qa"), None);
    }

    #[test]
    fn messages_go_to_one_member_everyone_or_you() {
        let mut r = run();
        send(&mut r, "dev", ALL, "hi", 1).unwrap();
        send(&mut r, "dev", YOU, "a question", 1).unwrap();
        assert!(send(&mut r, "dev", "nobody", "x", 1)
            .unwrap_err()
            .contains("no member"));
        assert!(send(&mut r, "dev", "dev", "x", 1).is_err());
        assert!(send(&mut r, "dev", "qa", "  ", 1).is_err());
        let d = due(&r);
        assert_eq!(d.keys().collect::<Vec<_>>(), vec!["qa", LEAD_NAME]);
        let ids: Vec<u64> = d["qa"].iter().map(|m| m.id).collect();
        let text = delivery_text(&r, &d["qa"]);
        assert_eq!(text, "[clash team crew · a message from dev]\nhi");
        mark_delivered(&mut r, &ids);
        assert!(!due(&r).contains_key("qa"));
        assert!(r.messages.iter().any(|m| m.to == YOU && m.delivered));
    }

    #[test]
    fn a_member_that_stops_mid_task_is_reported_to_the_lead() {
        let mut r = run();
        let a = add_task(&mut r, LEAD_NAME, "build", "", "dev", &[], 1).unwrap();
        assert!(!idle_notice(&mut r, "dev", 2));
        start_task(&mut r, "dev", a, 2).unwrap();
        assert!(idle_notice(&mut r, "dev", 3));
        assert!(!idle_notice(&mut r, LEAD_NAME, 3));
        assert_eq!(due(&r)[LEAD_NAME][0].event, "idle");
    }

    #[test]
    fn the_board_and_the_view_show_every_task() {
        let mut r = run();
        let a = add_task(&mut r, LEAD_NAME, "build", "", "dev", &[], 1).unwrap();
        add_task(&mut r, LEAD_NAME, "test", "", "", &[a], 1).unwrap();
        let b = board_text(&r, "qa");
        assert!(b.contains("you are qa"));
        assert!(b.contains("#1 [pending] dev: build"));
        assert!(b.contains("#2 [pending] nobody: test (after #1)"));
        assert!(b.contains("dev            claude · opus · not started"));
        let v = view_tasks(&r);
        assert_eq!(v[0].blocks, vec!["2"]);
        assert_eq!(v[1].blocked_by, vec!["1"]);
    }

    fn row(id: &str, running: bool, status: crate::domain::entities::SessionStatus) -> Session {
        Session {
            id: id.into(),
            is_running: running,
            status,
            ..Session::default()
        }
    }

    #[test]
    fn the_view_reads_each_member_from_its_session() {
        use crate::domain::entities::SessionStatus as S;
        let mut r = run();
        r.member_mut("dev").unwrap().session_id = "dev-sid".into();
        let a = add_task(&mut r, LEAD_NAME, "build", "", "dev", &[], 1).unwrap();
        start_task(&mut r, "dev", a, 2).unwrap();
        send(&mut r, "qa", YOU, "which DB?", 3).unwrap();
        let rows = [
            row("lead-sid", true, S::Waiting),
            row("dev-sid", true, S::Thinking),
        ];
        let v = live_view(&r, &rows);
        let doing: Vec<(&str, &str, &str)> = v
            .members
            .iter()
            .map(|m| (m.name.as_str(), m.doing.as_str(), m.task.as_str()))
            .collect();
        assert_eq!(
            doing,
            vec![
                (LEAD_NAME, "at its prompt", ""),
                ("dev", "working", "#1 build"),
                ("qa", "not started", "")
            ]
        );
        assert_eq!(v.members[1].agent_type, "Claude Code");
        assert_eq!(v.needs_you[0].text, "which DB?");
        assert_eq!(running_members(&r, &rows), 1);
        send(&mut r, YOU, "qa", "postgres", 4).unwrap();
        assert!(live_view(&r, &rows).needs_you.is_empty());
        assert!(!v.orphaned);
        assert!(live_view(&r, &[]).orphaned);
    }

    #[test]
    fn only_a_stopped_run_left_alone_for_a_month_expires() {
        let mut r = run();
        send(&mut r, "dev", "qa", "hi", 10).unwrap();
        let later = 11 + KEEP_STOPPED_MS;
        assert!(!expired(&r, later), "its lead still runs");
        r.stopped = true;
        assert!(expired(&r, later));
        assert!(!expired(&r, later - 2));
    }

    #[test]
    fn delivered_messages_are_trimmed_and_waiting_ones_kept() {
        let mut r = run();
        for i in 0..(KEEP_MESSAGES + 10) {
            send(&mut r, "dev", YOU, &format!("m{i}"), 1).unwrap();
        }
        send(&mut r, "dev", "qa", "keep me", 1).unwrap();
        assert_eq!(r.messages.len(), KEEP_MESSAGES + 1);
        assert!(r
            .messages
            .iter()
            .any(|m| m.text == "keep me" && !m.delivered));
    }
}
