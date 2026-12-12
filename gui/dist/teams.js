// Teams — the pure half (docs/teams.md). Preset listings and the editor's
// draft, the live view of a running team, and the guard's question.
// The pages, the Inspector card and the dialogs are the *Teams* section of
// app.js.
(function () {
  "use strict";
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);

  // The same lists are enforced by src/application/teams.rs (`problems`).
  const TEAM_AGENTS = [
    { value: "claude", label: "Claude Code" },
    { value: "omp", label: "OMP" },
    { value: "hermes", label: "Hermes" },
  ];
  /// Claude Code's models when the agent options are not loaded yet.
  const TEAM_MODELS = [
    { value: "", label: "Default" },
    { value: "inherit", label: "Same as the lead" },
    { value: "fable", label: "Fable" },
    { value: "opus", label: "Opus" },
    { value: "sonnet", label: "Sonnet" },
    { value: "haiku", label: "Haiku" },
  ];
  const TEAM_EFFORTS = ["", "low", "medium", "high", "xhigh", "max"];
  const TEAM_COLORS = ["red", "blue", "green", "yellow", "purple", "orange", "pink", "cyan"];
  const LEAD_NAME = "team-lead";
  const MAX_ROLES = 10;

  /// A listing's export state — its roles written as Claude Code subagent
  /// files, which a team never needs — as words and a tone (`ok` · `warn`).
  const TEAM_INSTALL_STATES = {
    "not-installed": { label: "", tone: "dim", action: "" },
    installed: { label: "Exported to Claude Code", tone: "ok", action: "" },
    outdated: { label: "Export out of date", tone: "warn", action: "Update export" },
    edited: { label: "Export edited outside clash", tone: "warn", action: "Update export…" },
  };

  /// One listing entry: a preset with its `install` state flattened in.
  function teamPresetRow(entry) {
    const preset = entry || {};
    const id = preset.install || "not-installed";
    const st = TEAM_INSTALL_STATES[id] || TEAM_INSTALL_STATES["not-installed"];
    return { preset, state: id, label: st.label, tone: st.tone, action: st.action };
  }

  /// "3 roles · in clash" / "3 roles · every project".
  function teamPresetSummary(p) {
    const n = (p.roles || []).length;
    const where = p.scope === "user" ? "every project" : p.project ? `in ${baseName(p.project)}` : "no project yet";
    return `${n} role${n === 1 ? "" : "s"} · ${where}`;
  }

  function baseName(path) {
    const parts = String(path || "").replace(/\/+$/, "").split("/");
    return parts[parts.length - 1] || path;
  }

  /// `[a-z0-9-]` from any text, at most `max` long, never starting with `-`.
  function teamSlug(text, max = 40) {
    return String(text || "")
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, max)
      .replace(/-+$/, "");
  }

  const teamAgentLabel = (a) => (TEAM_AGENTS.find((x) => x.value === a) || TEAM_AGENTS[0]).label;
  /// The agent the lead runs on; empty is Claude Code.
  const teamLeadAgent = (d) => (d && d.agent) || "claude";
  /// The agent a role runs on: its own, else the lead's.
  const teamRoleAgent = (d, r) => (r && r.agent) || teamLeadAgent(d);

  /// The agent picker's choices from `options` (`keeper_harness_options`):
  /// a role's first is the lead's agent; one not installed says so.
  function teamAgentChoices(options, { role = false, lead = "claude" } = {}) {
    const installed = (a) => {
      const o = (options || []).find((x) => x.agent === a);
      return !o || o.installed !== false;
    };
    const out = TEAM_AGENTS.map((a) => ({ value: a.value, label: installed(a.value) ? a.label : `${a.label} (not installed)` }));
    return role ? [{ value: "", label: `Same as the lead (${teamAgentLabel(lead)})` }, ...out] : out;
  }

  /// The model picker's choices for `agent`: what clash offers for it, a
  /// role's "Same as the lead", and `current` when it is none of those.
  function teamModelChoices(options, agent, current = "", { role = false } = {}) {
    const o = (options || []).find((x) => x.agent === agent);
    let out = o ? (o.models || []).map((m) => ({ value: m.value, label: m.value ? m.label : "Default" })) : null;
    if (!out) out = agent === "claude" ? TEAM_MODELS.filter((m) => m.value !== "inherit") : [{ value: "", label: "Default" }];
    if (!out.some((m) => m.value === "")) out.unshift({ value: "", label: "Default" });
    if (role) out.splice(1, 0, { value: "inherit", label: "Same as the lead" });
    if (current && !out.some((m) => m.value === current)) out.push({ value: current, label: current });
    return out;
  }

  /// How `agent` keeps a member to its tool lists; mirrors `enforces` in
  /// application/team_harness.rs.
  function teamToolsNote(agent) {
    if (agent === "claude") return "Claude Code enforces both lists.";
    if (agent === "omp") return "OMP enforces Tools; Never these tools is asked of the member in its brief.";
    return `${teamAgentLabel(agent)} cannot enforce either list: the member is asked to keep to them in its brief.`;
  }

  function teamEmptyRole(n = 1) {
    return {
      name: `role-${n}`,
      description: "",
      agent: "",
      model: "",
      effort: "",
      tools: [],
      disallowedTools: [],
      color: TEAM_COLORS[(n - 1) % TEAM_COLORS.length],
      owns: [],
      instructions: "",
    };
  }

  /// An editable copy of a preset or template; a template's copy is new, so
  /// its id is made unique among `taken`.
  function teamPresetDraft(source, { project = "", taken = [] } = {}) {
    const p = JSON.parse(JSON.stringify(source || {}));
    const draft = {
      id: p.id || "",
      name: p.name || "",
      about: p.about || "",
      agent: p.agent || "",
      model: p.model || "",
      scope: p.scope === "user" ? "user" : "project",
      project: p.project || project,
      roles: (p.roles || []).map((r, i) => ({ ...teamEmptyRole(i + 1), ...r })),
      prompts: (p.prompts || []).map((x) => ({ id: x.id || "", label: x.label || "", text: x.text || "" })),
      gate: { ...(p.gate || {}) },
      localOnly: !!p.localOnly,
    };
    if (!draft.id || taken.includes(draft.id)) {
      const base = teamSlug(draft.name) || "team";
      let id = base;
      for (let i = 2; taken.includes(id); i++) id = `${base}-${i}`.slice(0, 40);
      draft.id = id;
    }
    if (!draft.roles.length) draft.roles.push(teamEmptyRole(1));
    return draft;
  }

  /// "a, b" → ["a", "b"]; one entry per line for `owns` (`lines: true`).
  function teamList(text, { lines = false } = {}) {
    return String(text || "")
      .split(lines ? /\r?\n/ : /,/)
      .map((t) => t.trim())
      .filter(Boolean);
  }
  function teamListText(list, { lines = false } = {}) {
    return (list || []).join(lines ? "\n" : ", ");
  }

  /// What the editor refuses before saving, in plain words, keyed by field
  /// (`name`, `project`, `roles.0.name`, …). The backend checks again.
  function teamDraftProblems(d) {
    const out = {};
    if (!String(d.name || "").trim()) out.name = "Give the team a name.";
    if (!/^[a-z0-9][a-z0-9-]{0,39}$/.test(d.id || "")) out.id = "Use 1–40 lowercase letters, digits and dashes.";
    if (d.scope !== "user" && !String(d.project || "").startsWith("/")) out.project = "Choose the project's folder.";
    if (!(d.roles || []).length) out.roles = "Add at least one role.";
    if ((d.roles || []).length > MAX_ROLES) out.roles = `At most ${MAX_ROLES} roles.`;
    const seen = new Set();
    (d.roles || []).forEach((r, i) => {
      const name = r.name || "";
      if (!/^[a-z0-9][a-z0-9-]{0,29}$/.test(name) || name === LEAD_NAME) out[`roles.${i}.name`] = "Lowercase letters, digits and dashes.";
      else if (seen.has(name)) out[`roles.${i}.name`] = "Another role has this name.";
      seen.add(name);
      if (!String(r.description || "").trim()) out[`roles.${i}.description`] = "Say in one line what this role does.";
    });
    (d.prompts || []).forEach((p, i) => {
      if (!String(p.text || "").trim()) out[`prompts.${i}.text`] = "Write what the lead is asked.";
    });
    return out;
  }

  /// The draft as the backend stores it: lists trimmed, empty gates and
  /// prompt ids filled in.
  function teamDraftPreset(d) {
    const gate = {};
    for (const [role, cmd] of Object.entries(d.gate || {})) {
      if (String(cmd || "").trim() && (d.roles || []).some((r) => r.name === role)) gate[role] = String(cmd).trim();
    }
    const ids = new Set();
    return {
      id: d.id,
      name: String(d.name || "").trim(),
      about: String(d.about || "").trim(),
      agent: d.agent || "",
      model: String(d.model || "").trim(),
      scope: d.scope === "user" ? "user" : "project",
      project: d.scope === "user" ? "" : String(d.project || "").trim(),
      roles: (d.roles || []).map((r) => ({
        ...r,
        name: String(r.name || "").trim(),
        description: String(r.description || "").trim(),
        agent: r.agent || "",
        model: String(r.model || "").trim(),
        tools: (r.tools || []).map((t) => t.trim()).filter(Boolean),
        disallowedTools: (r.disallowedTools || []).map((t) => t.trim()).filter(Boolean),
        owns: (r.owns || []).map((t) => t.trim()).filter(Boolean),
      })),
      prompts: (d.prompts || []).map((p, i) => {
        let id = p.id || teamSlug(p.label) || `prompt-${i + 1}`;
        while (ids.has(id)) id = `${id}-${i + 1}`;
        ids.add(id);
        return { id, label: String(p.label || "").trim(), text: String(p.text || "").trim() };
      }),
      gate,
      localOnly: d.scope !== "user" && !!d.localOnly,
    };
  }

  // ── A running team ──────────────────────────────────────────────

  /// What a clash team member's `doing` says while it waits on you; mirrors
  /// `doing` in application/team_run.rs.
  const WAITS_ON_YOU = "waiting for your approval";

  /// A member's state, as words, an id for its colour, and whether it is the
  /// lead. `isActive` is the config's, else read from the teammate's own
  /// transcript by the backend; with neither it is "joined". A clash team's
  /// member has no session until its first message.
  function teammateState(m) {
    if (m.lead) return { id: "lead", label: "Lead" };
    if (m.backendType === "clash" && !m.sessionId) return { id: "idle", label: "Not started" };
    if (m.isActive === true) return { id: "working", label: "Working" };
    if (m.isActive === false) return { id: "idle", label: "Idle" };
    return { id: "joined", label: "Joined" };
  }

  const TASK_STATES = {
    in_progress: { id: "working", label: "In progress", order: 0 },
    pending: { id: "pending", label: "To do", order: 1 },
    completed: { id: "done", label: "Done", order: 2 },
  };
  function teamTaskState(t) {
    return TASK_STATES[t.status] || { id: "pending", label: t.status ? t.status.replace(/_/g, " ") : "To do", order: 1 };
  }

  /// Tasks grouped in progress → to do → done, each with whether an open
  /// task it waits on blocks it.
  function teamTaskGroups(tasks) {
    const open = new Set((tasks || []).filter((t) => t.status !== "completed").map((t) => String(t.id)));
    const groups = [
      { id: "working", label: "In progress", tasks: [] },
      { id: "pending", label: "To do", tasks: [] },
      { id: "done", label: "Done", tasks: [] },
    ];
    for (const t of tasks || []) {
      const st = teamTaskState(t);
      const blockedBy = (t.blockedBy || []).map(String).filter((id) => open.has(id));
      groups.find((g) => g.id === st.id).tasks.push({ ...t, state: st, blockedBy });
    }
    return groups.filter((g) => g.tasks.length);
  }

  /// The team at a glance: counts, and the line the card and the row say.
  function teamSummary(live) {
    const members = (live && live.members) || [];
    const mates = members.filter((m) => !m.lead);
    const working = mates.filter((m) => m.isActive === true).length;
    const tasks = (live && live.tasks) || [];
    const done = tasks.filter((t) => t.status === "completed").length;
    const parts = [`${mates.length} teammate${mates.length === 1 ? "" : "s"}`];
    if (mates.length) parts.push(working ? `${working} working` : "all idle");
    if (tasks.length) parts.push(`${done} of ${tasks.length} task${tasks.length === 1 ? "" : "s"} done`);
    return { teammates: mates.length, working, tasks: tasks.length, done, line: parts.join(" · ") };
  }

  const clipText = (text, max) => {
    const t = String(text || "").replace(/\s+/g, " ").trim();
    return t.length > max ? `${t.slice(0, max - 1)}…` : t;
  };

  /// What a teammate is on right now, in a line: `{ text, tone }`, tone one
  /// of warn (it waits for you) | working | done | dim; text "" when the
  /// files say nothing. The lead's line is what the team still has to do.
  function teammateNow(m, live) {
    const tasks = (live && live.tasks) || [];
    const name = (t) => `#${t.id} ${t.subject || "task"}`;
    if (m.lead) {
      const open = tasks.filter((t) => t.status !== "completed").length;
      return { text: tasks.length ? (open ? `${open} of ${tasks.length} task${tasks.length === 1 ? "" : "s"} still open` : "every task is done") : "", tone: "dim" };
    }
    const ask = ((live && live.needsYou) || []).filter((n) => n.from && n.from === m.name).pop();
    if (ask) {
      const text = ask.kind === "question" ? `wrote to you: ${clipText(ask.text, 100)}` : ask.kind === "plan" ? "waits for you to approve its plan" : "asks to shut down";
      return { text, tone: "warn" };
    }
    if (m.doing === WAITS_ON_YOU) return { text: "waits for your approval in its session", tone: "warn" };
    const mine = tasks.filter((t) => t.owner === m.name);
    const doing = mine.find((t) => t.status === "in_progress");
    if (doing) return { text: `${doing.activeForm || doing.subject || "working"} · #${doing.id}`, tone: "working" };
    // Its transcript's last step (`doing`, from the backend).
    if (m.isActive === true && m.doing) return { text: clipText(m.doing, 120), tone: "working" };
    const open = new Set(tasks.filter((t) => t.status !== "completed").map((t) => String(t.id)));
    const next = mine.find((t) => t.status === "pending");
    if (next) {
      const waits = (next.blockedBy || []).map(String).filter((id) => open.has(id));
      return { text: `next: ${name(next)}${waits.length ? ` (waits on #${waits.join(", #")})` : ""}`, tone: "dim" };
    }
    const done = mine.filter((t) => t.status === "completed");
    if (done.length) return { text: `finished ${name(done[done.length - 1])}${done.length > 1 ? ` and ${done.length - 1} more` : ""}`, tone: "done" };
    if (m.doing) return { text: `done: ${clipText(m.doing, 110)}`, tone: "done" };
    const said = ((live && live.messages) || []).filter((x) => x.from === m.name && !x.event).pop();
    if (said) return { text: `said: ${clipText(said.summary || said.text, 90)}`, tone: "dim" };
    return { text: "", tone: "dim" };
  }

  const EARLIER_PROMPT = "(an earlier prompt)";

  /// A teammate's card under its row, from its own transcript's latest run
  /// (`run`, the backend's last steps): how it stands, for how long, what it
  /// was asked, its latest steps (the current one marked) and its answer.
  /// Null for the lead, or when the transcript says nothing.
  function teammateCard(m, now = Date.now()) {
    const run = m && !m.lead ? m.run : null;
    if (!run) return null;
    const status = run.end === "working" ? (m.isActive === false ? "stopped" : "working") : run.end || "stopped";
    const working = status === "working";
    const dur = words().runDuration;
    const steps = run.steps || [];
    return {
      status,
      when: working ? (run.startedAt ? `for ${dur(now - run.startedAt)}` : "") : words().agoWords(run.endedAt, now),
      tools: m.steps || run.tools || 0,
      asked: run.prompt && run.prompt !== EARLIER_PROMPT ? run.prompt : "",
      steps: steps.map((st, i) => {
        const current = working && i === steps.length - 1;
        return {
          text: words().stepLine(st, current),
          aside: words().stepAside(st),
          current,
          failed: !!st.failed,
          offset: run.startedAt && st.at ? `+${dur(st.at - run.startedAt)}` : "",
        };
      }),
      earlier: run.skipped || 0,
      answer: status === "finished" ? run.answer || "" : "",
      error: status === "failed" ? run.error || "" : "",
    };
  }

  /// The running team in one sentence: what it waits on you for first,
  /// else whether it is working, finished or stalled.
  function teamHeadline(live, session) {
    if (!live || !(live.members || []).some((m) => !m.lead)) return { text: "", tone: "dim" };
    const needs = (live.needsYou || []).filter((n) => n.kind !== "idle");
    if (needs.length) return { text: needs.length === 1 ? "One teammate waits for you" : `${needs.length} teammates wait for you`, tone: "warn" };
    const sum = teamSummary(live);
    if (session && !session.is_running) return { text: `Stopped with ${sum.done} of ${sum.tasks} tasks done`, tone: "dim" };
    if (sum.tasks && sum.done === sum.tasks)
      return { text: sum.working ? "Every task is done; teammates are wrapping up" : "Finished: every task is done and every teammate is idle", tone: "done" };
    if (!sum.working && !sum.tasks && (live.members || []).some((m) => !m.lead && m.run && m.run.end === "finished"))
      return { text: "Every teammate has answered; the lead takes it from here", tone: "done" };
    if (!sum.working) return { text: sum.tasks ? "Stalled: tasks are open and nobody is working — ask the lead to move it on" : "Idle: no tasks yet", tone: sum.tasks ? "warn" : "dim" };
    return { text: `Working: ${sum.working} of ${sum.teammates} teammate${sum.teammates === 1 ? "" : "s"}${sum.tasks ? `, ${sum.done} of ${sum.tasks} tasks done` : ""}`, tone: "working" };
  }

  /// A protocol event's label and tone; a plain message has none.
  const EVENTS = {
    idle: { label: "Idle", tone: "dim" },
    task: { label: "Task", tone: "info" },
    done: { label: "Task done", tone: "ok" },
    "task-assigned": { label: "Task assigned", tone: "info" },
    "task-completed": { label: "Task done", tone: "ok" },
    terminated: { label: "Stopped", tone: "dim" },
    "shutdown-request": { label: "Shutdown asked", tone: "warn" },
    "shutdown-approved": { label: "Shutdown approved", tone: "dim" },
    "shutdown-rejected": { label: "Shutdown refused", tone: "warn" },
    "plan-approval-request": { label: "Plan to approve", tone: "warn" },
    "plan-approval-response": { label: "Plan answered", tone: "info" },
    permission: { label: "Permission asked", tone: "warn" },
    protocol: { label: "Event", tone: "dim" },
  };

  /// The message timeline, oldest first: each entry a message (from → to,
  /// its text) or an event (its label, tone and line).
  function teamTimeline(messages) {
    return (messages || []).map((m) => {
      const ev = m.event ? EVENTS[m.event] || EVENTS.protocol : null;
      return {
        kind: ev ? "event" : "message",
        from: m.from || "?",
        to: m.to || "",
        at: m.at || "",
        text: m.text || "",
        summary: m.summary || "",
        label: ev ? ev.label : "",
        tone: ev ? ev.tone : "",
        color: m.color || "",
      };
    });
  }

  /// A message's text in runs, `code` where it sat between backticks. An
  /// unclosed backtick stays text.
  function teamTextRuns(text) {
    const out = [];
    const re = /`([^`\n]+)`/g;
    let at = 0;
    for (let m; (m = re.exec(String(text || ""))); at = re.lastIndex) {
      if (m.index > at) out.push({ code: false, text: text.slice(at, m.index) });
      out.push({ code: true, text: m[1] });
    }
    if (at < String(text || "").length) out.push({ code: false, text: String(text).slice(at) });
    return out;
  }

  /// Whether `live` is a clash team (its members are clash sessions) rather
  /// than Claude Code's own, read-only.
  const teamIsClash = (live) => ((live && live.members) || []).some((m) => m.backendType === "clash");

  /// The message dialog's recipients: everyone, then each member.
  function teamSendChoices(live) {
    const out = [{ value: "all", label: "Every member" }];
    for (const m of (live && live.members) || []) out.push({ value: m.name, label: m.lead ? `${m.name} (the lead)` : m.name });
    return out;
  }

  /// "2 min ago" from an ISO stamp or epoch millis; "" when unknown.
  const teamAgo = (at, now = Date.now()) => words().agoWords(at, now);

  // ── Guards ──────────────────────────────────────────────────────

  const GUARD_VERBS = { reload: "Reload", stash: "Stash", kill: "Remove", takeover: "Take over" };

  /// The question before `action` ends a lead's `teammates`, or null when
  /// nothing would be lost; `resumes`: a clash team, which a stash or reload
  /// only pauses. Mirrors `guard_question` in teams.rs.
  function teamGuardQuestion(action, name, teammates, resumes = false) {
    const n = Number(teammates) || 0;
    if (n <= 0) return null;
    const back = resumes && action !== "kill" && action !== "takeover";
    const them = back
      ? n === 1
        ? "Its teammate stops with it and resumes when the team has work again."
        : `Its ${n} teammates stop with it and resume when the team has work again.`
      : n === 1
        ? "Its teammate stops and does not come back."
        : `Its ${n} teammates stop and do not come back.`;
    return { message: `${GUARD_VERBS[action] || "Stop"} “${name}”?`, detail: them, ok: GUARD_VERBS[action] || "Stop" };
  }

  /// The toast when a stopped lead is opened again: its earlier teammates do
  /// not come back with it. Empty for any other session.
  function teamResumeNotice(session) {
    if (!session || !session.team || session.is_running || session.team_resumes) return "";
    return "Its earlier teammates are gone — the lead starts the team again when you ask it to.";
  }

  /// What the views say about `gone`, the teammates a resume ended. Mirrors
  /// `gone_note` in teams.rs.
  function teamGoneNote(gone) {
    const n = Number(gone) || 0;
    if (n <= 0) return "";
    if (n === 1) return "A teammate from an earlier run is gone; ask the lead to spawn a new one.";
    return `${n} teammates from an earlier run are gone; ask the lead to spawn new ones.`;
  }

  /// The Team card's notes, most pressing first: what the team waits on you
  /// for, then why teammates are gone.
  function teamCardNotes(live, session) {
    const out = ((live && live.needsYou) || []).map((n) => ({
      tone: n.kind === "idle" ? "info" : "warn",
      text: n.kind === "question" ? `${n.from}: ${clipText(n.text, 200)}` : n.text,
      kind: n.kind,
      from: n.from || "",
    }));
    const gone = teamGoneNote(live && live.gone);
    if (gone) out.push({ tone: "dim", text: gone });
    if (live && live.orphaned) out.push({ tone: "dim", text: "The lead stopped before its team did, so these teammates are gone." });
    else if (session && session.team && !session.is_running)
      out.push({
        tone: "dim",
        text: teamIsClash(live)
          ? "Stopped. Its teammates are paused and resume when the team has work again."
          : "Stopped. Its teammates are gone; resuming the lead starts the team again.",
      });
    return out;
  }

  /// The line a batch reload, stash or removal (`removes`) adds when some
  /// of `sessions` lead teams; empty when none does. Only clash teams
  /// (`team_resumes`) that are not removed come back.
  function teamBatchNote(sessions, { removes = false } = {}) {
    const leads = (sessions || []).filter((s) => (Number(s.teammates) || 0) > 0);
    if (!leads.length) return "";
    const n = leads.reduce((sum, s) => sum + Number(s.teammates), 0);
    const who = leads.length === 1 ? "One of them leads a team" : `${leads.length} of them lead teams`;
    const stop = n === 1 ? "its teammate stops" : `${n} teammates stop`;
    if (!removes && leads.every((s) => s.team_resumes))
      return `${who}: ${stop} with ${leads.length === 1 ? "it" : "them"} and resume${n === 1 ? "s" : ""} when the team has work again.`;
    return `${who}: ${stop} and do${n === 1 ? "es" : ""} not come back.`;
  }

  /// What stopping `sessions` costs in teammates, for a dialog that already
  /// asks: the single lead's line, else the batch line; empty when none leads.
  function teamStopNote(sessions) {
    const list = (sessions || []).filter(Boolean);
    if (list.length !== 1) return teamBatchNote(list);
    const q = teamGuardQuestion("stash", "", list[0].teammates, !!list[0].team_resumes);
    return q ? q.detail : "";
  }

  /// The workflow item's "Implement rounds" choices: solo, or one per
  /// preset; a preset that is gone stays listed so the setting stays visible.
  function teamWorkflowChoices(presets, current = "") {
    const out = [{ value: "", label: "Solo — one agent (default)" }];
    for (const p of presets || []) {
      const n = (p.roles || []).length;
      out.push({ value: p.id, label: `As the ${p.name || p.id} team · ${n} role${n === 1 ? "" : "s"}` });
    }
    if (current && !out.some((c) => c.value === current)) out.push({ value: current, label: `${current} (no such preset)` });
    return out;
  }

  /// Tools that change files; mirrors `EDIT_TOOLS` in `application/teams.rs`.
  const EDIT_TOOLS = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

  /// Whether a role can change files: no `tools` list means every tool.
  function teamRoleEdits(role) {
    const r = role || {};
    const denied = new Set(r.disallowedTools || []);
    const tools = r.tools || [];
    const pool = tools.length ? tools.filter((t) => EDIT_TOOLS.includes(t)) : EDIT_TOOLS;
    return pool.some((t) => !denied.has(t));
  }

  /// The presets that may review: every role read-only, since a reviewer
  /// never edits what it reviews (the backend refuses the others).
  function reviewTeams(presets) {
    return (presets || []).filter((p) => (p.roles || []).length && !(p.roles || []).some(teamRoleEdits));
  }

  /// The code-review composer's "Who reviews?" group, or null when there is
  /// nothing to choose (teams off, no read-only preset).
  /// `defaultFor(depth)`: a deep round runs as the first review team (the
  /// review panel when there is one), a standard one alone.
  function reviewTeamGroup({ presets = [], enabled = false } = {}) {
    if (!enabled) return null;
    const teams = reviewTeams(presets);
    if (!teams.length) return null;
    const first = (teams.find((p) => p.id === "review-panel") || teams[0]).id;
    const choices = [
      {
        value: "",
        label: "One reviewer",
        detail: "The round's agent reviews, with subagents when the change is large.",
      },
      ...teams.map((p) => {
        const names = (p.roles || []).map((r) => r.name).join(", ");
        return {
          value: p.id,
          label: `The ${p.name || p.id} team`,
          detail: `${names} review in parallel and challenge each other; the agent leads, verifies every finding and writes the report. Several times the tokens of one reviewer.`,
        };
      }),
    ];
    return {
      legend: "Who reviews?",
      choices,
      defaultFor: (depth) => (depth === "deep" ? first : ""),
    };
  }

  /// Whether to offer running an implement round as a team, and how: only
  /// where one pays — two or more waves in this round (`picks`, which the
  /// schedule already holds to disjoint areas) or an item spanning two or
  /// more repositories — while teams are on and the item names none. Offers
  /// the presets with a role that can edit. Null: ask nothing.
  function teamOffer({ item = null, presets = [], enabled = false, picks = [] } = {}) {
    const meta = (item && item.meta) || {};
    if (!enabled || meta.team) return null;
    const crews = (presets || []).filter((p) => (p.roles || []).some(teamRoleEdits));
    if (!crews.length) return null;
    const waves = (item && item.waves && item.waves.waves) || [];
    const named = (id) => {
      const w = waves.find((x) => x.id === id);
      return w && w.title ? `${id} (${w.title})` : id;
    };
    const repos = ((item && item.repos) || []).length;
    let why = "";
    if ((picks || []).length >= 2) {
      const list = picks.map(named);
      why = `${list.slice(0, -1).join(", ")} and ${list[list.length - 1]} run in this round, in areas that do not overlap: teammates can build them side by side.`;
    } else if (repos >= 2) {
      why = `This item changes ${repos} repositories: a teammate per area can work them side by side.`;
    } else return null;
    return {
      message: "Implement this round as a team?",
      detail: `${why} The agent leads and verifies; a team round costs several times a solo one. Saved on the item (⚙ Settings › Implement rounds).`,
      choices: [
        ...crews.map((p, i) => {
          const n = (p.roles || []).length;
          return { label: `As the ${p.name || p.id} team · ${n} role${n === 1 ? "" : "s"}`, value: p.id, primary: i === 0 };
        }),
        { label: "One agent", value: "solo" },
      ],
    };
  }

  /// The sidebar's TEAMS section: each running lead (`leads`: `{ id, name,
  /// teammates }`) with its live line, what waits on you and its teammates
  /// (from `live[id]`, a `team_live` answer or nothing yet), then the presets
  /// a team starts from; the header badge counts what waits on you, else the
  /// running teams.
  function teamSidebarModel(leads, live, presets) {
    const running = (leads || []).map((l) => {
      const got = live && live[l.id];
      const n = Number(l.teammates) || 0;
      const members = (got && got.members) || [];
      return {
        id: l.id,
        name: l.name,
        line: got ? teamSummary(got).line : n ? `${n} teammate${n === 1 ? "" : "s"}` : "No teammates yet",
        needs: ((got && got.needsYou) || []).length,
        mates: members.filter((m) => !m.lead).map((m) => ({ name: m.name || "?", color: m.color || "", state: teammateState(m) })),
      };
    });
    const rows = (presets || []).map((entry) => {
      const r = teamPresetRow(entry);
      return {
        id: r.preset.id,
        name: r.preset.name || r.preset.id,
        sub: teamPresetSummary(r.preset),
        state: r.state,
        label: r.label,
        tone: r.tone,
        colors: (r.preset.roles || []).map((x) => x.color || ""),
      };
    });
    const needs = running.reduce((t, r) => t + r.needs, 0);
    const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
    return {
      running,
      presets: rows,
      empty: !running.length && !rows.length,
      needs,
      badge: needs || running.length,
      hot: needs > 0,
      title: needs ? `${plural(needs, "question")} from your teams wait for you` : running.length ? `${plural(running.length, "team")} running` : "",
    };
  }

  const api = {
    teamSidebarModel,
    TEAM_AGENTS,
    TEAM_MODELS,
    teamAgentLabel,
    teamLeadAgent,
    teamRoleAgent,
    teamAgentChoices,
    teamModelChoices,
    teamToolsNote,
    teamIsClash,
    teamSendChoices,
    TEAM_EFFORTS,
    TEAM_COLORS,
    TEAM_INSTALL_STATES,
    teamPresetRow,
    teamPresetSummary,
    teamSlug,
    teamEmptyRole,
    teamPresetDraft,
    teamList,
    teamListText,
    teamDraftProblems,
    teamDraftPreset,
    teammateState,
    teamTaskState,
    teamTaskGroups,
    teamSummary,
    teamTimeline,
    teamAgo,
    teamGuardQuestion,
    teamResumeNotice,
    teamCardNotes,
    teammateNow,
    teammateCard,
    teamHeadline,
    teamGoneNote,
    teamTextRuns,
    teamBatchNote,
    teamStopNote,
    teamWorkflowChoices,
    teamRoleEdits,
    reviewTeams,
    reviewTeamGroup,
    teamOffer,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
