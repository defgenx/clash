// node --test gui/tests/ — agent teams' pure model (teams.js), and the team
// rows of the attention inbox.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { AGENTS } = require("./agents-fixture.js");
const fs = require("node:fs");
const path = require("node:path");
const T = require("../dist/teams.js");
const { attentionRows, rowActions, BAND } = require("../dist/attention.js");

const RUST = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "teams.rs"), "utf8");
const harnessSrc = (f) => fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "harness", f), "utf8");
const HARNESS = harnessSrc("mod.rs");

const preset = (over = {}) => ({
  id: "feature-crew",
  name: "Feature crew",
  about: "Implementers and a reviewer.",
  scope: "project",
  project: "/src/clash",
  roles: [
    { name: "backend", description: "Server side.", color: "blue" },
    { name: "reviewer", description: "Reviews.", color: "purple" },
  ],
  prompts: [{ id: "build", label: "Build a feature", text: "Build it." }],
  gate: {},
  localOnly: false,
  ...over,
});

test("the model's lists are the ones teams.rs validates against", () => {
  for (const c of T.TEAM_COLORS) assert.ok(RUST.includes(`"${c}"`), c);
  for (const e of T.TEAM_EFFORTS.filter(Boolean)) assert.ok(HARNESS.includes(`"${e}"`), e);
  // InstallState is kebab-case on the wire.
  const variants = RUST.slice(RUST.indexOf("pub enum InstallState"), RUST.indexOf("}", RUST.indexOf("pub enum InstallState")));
  for (const s of Object.keys(T.TEAM_INSTALL_STATES)) {
    const pascal = s.replace(/(^|-)([a-z])/g, (_, __, c) => c.toUpperCase());
    assert.match(variants, new RegExp(`\\b${pascal}\\b`), s);
  }
});

test("a listing entry carries its install state as words and a tone", () => {
  const r = T.teamPresetRow({ ...preset(), install: "outdated" });
  assert.equal(r.preset.id, "feature-crew");
  assert.deepEqual([r.state, r.label, r.tone, r.action], ["outdated", "Export out of date", "warn", "Update export"]);
  assert.equal(T.teamPresetRow({ ...preset(), install: "installed" }).action, "", "nothing to do");
  const plain = T.teamPresetRow(preset());
  assert.deepEqual([plain.state, plain.label, plain.action], ["not-installed", "", ""], "a team needs no export");
  assert.equal(T.teamPresetRow({ ...preset(), install: "edited" }).action, "Update export…", "an edited file asks");
});

test("each role picks its agent and a model that agent takes", () => {
  const harness = [
    { agent: "claude", installed: true, models: [{ value: "", label: "Default" }, { value: "opus", label: "Opus" }] },
    { agent: "omp", installed: false, models: [{ value: "", label: "Default" }, { value: "gpt-5", label: "gpt-5" }] },
  ];
  assert.deepEqual(T.teamAgentChoices(harness).map((c) => c.label), ["Claude Code", "OMP (not installed)", "Hermes"]);
  const role = T.teamAgentChoices(harness, { role: true, lead: "omp" });
  assert.deepEqual(role[0], { value: "", label: "Same as the lead (OMP)" });
  assert.deepEqual(T.teamModelChoices(harness, "omp", "").map((m) => m.value), ["", "gpt-5"]);
  assert.deepEqual(T.teamModelChoices(harness, "omp", "", { role: true }).map((m) => m.value), ["", "inherit", "gpt-5"]);
  assert.deepEqual(T.teamModelChoices(harness, "omp", "kept").pop(), { value: "kept", label: "kept" }, "a saved model stays listed");
  assert.ok(!T.teamModelChoices([], "claude", "").some((m) => m.value === "inherit"), "the lead inherits from nobody");
  assert.deepEqual(T.teamModelChoices([], "claude", "").map((m) => m.value), [""], "unknown models: the agent's default");
  const d = T.teamPresetDraft(preset({ agent: "hermes", roles: [{ name: "a", agent: "" }, { name: "b", agent: "omp" }] }), {});
  assert.equal(T.teamRoleAgent(d, d.roles[0]), "hermes");
  assert.equal(T.teamRoleAgent(d, d.roles[1]), "omp");
  assert.equal(T.teamLeadAgent({}), "claude");
  const saved = T.teamDraftPreset({ ...d, model: " m ", roles: [{ ...d.roles[1], model: " x " }] });
  assert.deepEqual([saved.agent, saved.model, saved.roles[0].agent, saved.roles[0].model], ["hermes", "m", "omp", "x"]);
  assert.match(T.teamToolsNote("claude"), /enforces both/);
  assert.match(T.teamToolsNote("hermes"), /cannot enforce/);
  assert.match(harnessSrc("claude.rs"), /tools: true,\s*disallowed: true/, "the notes follow what each agent enforces");
  assert.match(harnessSrc("omp.rs"), /tools: true,\s*disallowed: false/);
  assert.doesNotMatch(harnessSrc("hermes.rs"), /fn enforces/, "Hermes keeps the default: nothing enforced");
});

test("a preset's line says its roles and where they go", () => {
  assert.equal(T.teamPresetSummary(preset()), "2 roles · in clash");
  assert.equal(T.teamPresetSummary(preset({ scope: "user", roles: [{}] })), "1 role · every project");
  assert.equal(T.teamPresetSummary(preset({ project: "" })), "2 roles · no project yet");
});

test("a template's draft is new: a unique id, the project, a role to start from", () => {
  const d = T.teamPresetDraft(preset({ project: "" }), { project: "/work", taken: ["feature-crew", "feature-crew-2"] });
  assert.equal(d.id, "feature-crew-3");
  assert.equal(d.project, "/work");
  assert.equal(d.roles[0].effort, "", "missing role fields are filled");
  const blank = T.teamPresetDraft({ name: "" }, {});
  assert.equal(blank.id, "team");
  assert.equal(blank.roles.length, 1);
  assert.equal(T.teamPresetDraft(preset(), { taken: [] }).id, "feature-crew", "an existing preset keeps its id");
});

test("lists are commas, or one per line for the files a role owns", () => {
  assert.deepEqual(T.teamList(" Read, Grep ,, Bash"), ["Read", "Grep", "Bash"]);
  assert.deepEqual(T.teamList("src/a/**\n\n  docs/, notes", { lines: true }), ["src/a/**", "docs/, notes"]);
  assert.equal(T.teamListText(["a", "b"]), "a, b");
  assert.equal(T.teamListText(["a", "b"], { lines: true }), "a\nb");
});

test("the editor names every problem by its field", () => {
  const d = T.teamPresetDraft(preset(), {});
  assert.deepEqual(T.teamDraftProblems(d), {});
  d.name = " ";
  d.project = "relative";
  d.roles.push({ ...d.roles[0] });
  d.roles.push({ name: "team-lead", description: "" });
  d.prompts.push({ label: "x", text: "" });
  const p = T.teamDraftProblems(d);
  assert.ok(p.name && p.project);
  assert.equal(p["roles.2.name"], "Another role has this name.");
  assert.ok(p["roles.3.name"], "the lead's name is taken");
  assert.ok(p["roles.3.description"]);
  assert.ok(p["prompts.1.text"]);
  assert.equal(T.teamDraftProblems({ ...d, scope: "user", project: "" }).project, undefined, "every project needs no folder");
  const many = { ...T.teamPresetDraft(preset(), {}), roles: Array.from({ length: 11 }, (_, i) => T.teamEmptyRole(i + 1)) };
  assert.equal(T.teamDraftProblems(many).roles, "At most 10 roles.");
});

test("a saved draft is trimmed, its gates only for roles that exist, its prompts named", () => {
  const d = T.teamPresetDraft(preset(), {});
  d.roles[0].tools = [" Read ", ""];
  d.gate = { backend: " cargo test ", ghost: "rm -rf", reviewer: " " };
  d.prompts = [{ label: "Fix a bug", text: " Fix it " }, { label: "Fix a bug", text: "Again" }];
  d.localOnly = true;
  const out = T.teamDraftPreset(d);
  assert.deepEqual(out.roles[0].tools, ["Read"]);
  assert.deepEqual(out.gate, { backend: "cargo test" });
  assert.deepEqual(out.prompts.map((p) => p.id), ["fix-a-bug", "fix-a-bug-2"], "a repeated label gets its own id");
  assert.equal(out.prompts[0].text, "Fix it");
  assert.equal(out.localOnly, true);
  assert.equal(T.teamDraftPreset({ ...d, scope: "user" }).project, "", "every project has no folder");
  assert.equal(T.teamDraftPreset({ ...d, scope: "user" }).localOnly, false);
});

const live = (over = {}) => ({
  team: { name: "session-1", leadSessionId: "s1", createdAt: 0, preset: "feature-crew" },
  members: [
    { name: "team-lead", lead: true },
    { name: "backend", isActive: true, color: "blue" },
    { name: "reviewer", isActive: false },
    { name: "web" },
  ],
  tasks: [
    { id: "1", subject: "API", status: "completed" },
    { id: "2", subject: "UI", status: "in_progress", blockedBy: ["1"] },
    { id: "3", subject: "Review", status: "pending", blockedBy: ["2", 9] },
  ],
  messages: [],
  needsYou: [],
  orphaned: false,
  ...over,
});

test("a teammate's state is a label as well as a colour", () => {
  const states = live().members.map((m) => T.teammateState(m).label);
  assert.deepEqual(states, ["Lead", "Working", "Idle", "Joined"]);
});

test("tasks group in progress → to do → done, waiting only on open tasks", () => {
  const g = T.teamTaskGroups(live().tasks);
  assert.deepEqual(g.map((x) => x.label), ["In progress", "To do", "Done"]);
  assert.deepEqual(g[0].tasks[0].blockedBy, [], "a done task blocks nothing");
  assert.deepEqual(g[1].tasks[0].blockedBy, ["2"]);
  assert.deepEqual(T.teamTaskGroups([]), []);
  assert.equal(T.teamTaskState({ status: "blocked_on_review" }).label, "blocked on review");
});

test("the summary line counts teammates, who works and the tasks done", () => {
  const s = T.teamSummary(live());
  assert.deepEqual([s.teammates, s.working, s.tasks, s.done], [3, 1, 3, 1]);
  assert.equal(s.line, "3 teammates · 1 working · 1 of 3 tasks done");
  assert.equal(T.teamSummary(live({ members: [{ name: "team-lead", lead: true }], tasks: [] })).line, "0 teammates");
  assert.equal(T.teamSummary(live({ members: [{ name: "a", isActive: false }] })).line, "1 teammate · all idle · 1 of 3 tasks done");
});

test("protocol messages are events with a label; the rest are messages", () => {
  const tl = T.teamTimeline([
    { from: "backend", to: "team-lead", text: "done", at: "2026-12-04T10:00:00Z" },
    { from: "reviewer", event: "plan-approval-request", summary: "wants its plan approved" },
    { from: "x", event: "something-new" },
  ]);
  assert.deepEqual(tl.map((e) => [e.kind, e.label, e.tone]), [
    ["message", "", ""],
    ["event", "Plan to approve", "warn"],
    ["event", "Event", "dim"],
  ]);
});

test("times are said the way people say them", () => {
  const now = Date.parse("2026-12-04T12:00:00Z");
  assert.equal(T.teamAgo("2026-12-04T11:59:40Z", now), "just now");
  assert.equal(T.teamAgo("2026-12-04T11:55:00Z", now), "5 min ago");
  assert.equal(T.teamAgo(now - 3 * 3600e3, now), "3 h ago");
  assert.equal(T.teamAgo(now - 86400e3, now), "1 d ago");
  assert.equal(T.teamAgo("", now), "");
  assert.equal(T.teamAgo(0, now), "");
});

test("the guard asks only when teammates would be lost, and says how many", () => {
  assert.equal(T.teamGuardQuestion("kill", "crew", 0), null);
  assert.deepEqual(T.teamGuardQuestion("stash", "crew", 1), {
    message: "Stash “crew”?",
    detail: "Its teammate stops and does not come back.",
    ok: "Stash",
  });
  assert.equal(T.teamGuardQuestion("takeover", "crew", 3).detail, "Its 3 teammates stop and do not come back.");
  assert.ok(RUST.includes("teammates stop and do not come back"), "the same words as guard_question");
});

test("a batch names how many teammates it ends", () => {
  assert.equal(T.teamBatchNote([{ teammates: 0 }, {}]), "");
  assert.equal(T.teamBatchNote([{ teammates: 1 }]), "One of them leads a team: its teammate stops and does not come back.");
  assert.equal(T.teamBatchNote([{ teammates: 2 }, { teammates: 3 }]), "2 of them lead teams: 5 teammates stop and do not come back.");
});

test("a dialog that stops agents names the teammates they take with them", () => {
  assert.equal(T.teamStopNote([{ teammates: 3 }]), "Its 3 teammates stop and do not come back.", "one lead: its own line");
  // A clash team's members pause, unless its lead is removed.
  assert.equal(T.teamStopNote([{ teammates: 2, team_resumes: true }]), "Its 2 teammates stop with it and resume when the team has work again.");
  assert.equal(T.teamBatchNote([{ teammates: 1, team_resumes: true }]), "One of them leads a team: its teammate stops with it and resumes when the team has work again.");
  assert.equal(T.teamBatchNote([{ teammates: 1, team_resumes: true }], { removes: true }), "One of them leads a team: its teammate stops and does not come back.");
  assert.equal(T.teamBatchNote([{ teammates: 1, team_resumes: true }, { teammates: 1 }]), "2 of them lead teams: 2 teammates stop and do not come back.", "a mix says the worse");
  assert.equal(T.teamGuardQuestion("kill", "x", 2, true).detail, "Its 2 teammates stop and do not come back.");
  assert.equal(T.teamResumeNotice({ team: "crew", is_running: false, team_resumes: true }), "", "nothing is lost");
  assert.equal(T.teamStopNote([undefined, { teammates: 0 }]), "", "nobody leads a team");
  assert.equal(T.teamStopNote([{ teammates: 1 }, { teammates: 0 }]), "One of them leads a team: its teammate stops and does not come back.");
  const APP = require("./app-src").appSource();
  const body = (name) => APP.slice(APP.indexOf(`function ${name}(`), APP.indexOf("\n}\n", APP.indexOf(`function ${name}(`)));
  for (const name of ["wfStopAgents", "wfMoveBack"]) assert.ok(body(name).includes("teamStopNote("), `${name} says what a lead's stop costs`);
  const stashAll = APP.slice(APP.indexOf('$("stash-all-btn").onclick'), APP.indexOf("};", APP.indexOf('$("stash-all-btn").onclick')));
  assert.ok(stashAll.includes("teamBatchNote("), "Stash all says it too");
});

test("a resumed lead and an orphaned team say their teammates are gone", () => {
  assert.equal(T.teamResumeNotice({ team: "crew", is_running: false }).startsWith("Its earlier teammates are gone"), true);
  assert.equal(T.teamResumeNotice({ team: "crew", is_running: true }), "");
  assert.equal(T.teamResumeNotice({ is_running: false }), "", "only a lead started from a preset");
  const notes = T.teamCardNotes(live({ needsYou: [{ kind: "plan", text: "reviewer waits" }, { kind: "idle", text: "all idle" }], orphaned: true }), {});
  assert.deepEqual(notes.map((n) => n.tone), ["warn", "info", "dim"]);
  assert.deepEqual(T.teamCardNotes(null, { team: "crew", is_running: false }).map((n) => n.tone), ["dim"]);
  assert.deepEqual(T.teamCardNotes(null, { team: "crew", is_running: true }), []);
});

test("teammates a resume ended are a note, in gone_note's words", () => {
  assert.equal(T.teamGoneNote(0), "");
  assert.equal(T.teamGoneNote(undefined), "");
  assert.ok(RUST.includes(`"${T.teamGoneNote(1)}"`), "the one-teammate sentence of gone_note");
  assert.equal(T.teamGoneNote(2), "2 teammates from an earlier run are gone; ask the lead to spawn new ones.");
  assert.ok(RUST.includes('"{n} teammates from an earlier run are gone; ask the lead to spawn new ones."'));
  const notes = T.teamCardNotes(live({ gone: 2 }), { team: "crew", is_running: true });
  assert.deepEqual(notes.map((n) => n.text), [T.teamGoneNote(2)]);
});

test("a workflow item runs solo or as one of the presets, and a lost preset stays visible", () => {
  const c = T.teamWorkflowChoices([preset()], "gone");
  assert.deepEqual(c.map((x) => x.value), ["", "feature-crew", "gone"]);
  assert.equal(c[1].label, "As the Feature crew team · 2 roles");
  assert.match(c[2].label, /no such preset/);
  assert.equal(T.teamWorkflowChoices([], "").length, 1);
});

test("only read-only presets review, and a deep round defaults to the review panel", () => {
  const ro = (name) => ({ name, tools: ["Read", "Grep", "Glob", "Bash"] });
  const panel = preset({ id: "review-panel", name: "Review panel", roles: [ro("correctness"), ro("tests")] });
  const squad = preset({ id: "debug-squad", name: "Debug squad", roles: [ro("h1")] });
  // feature-crew's roles have no tools list, which is every tool.
  assert.deepEqual(T.reviewTeams([preset(), squad, panel]).map((p) => p.id), ["debug-squad", "review-panel"]);
  assert.ok(T.teamRoleEdits({ tools: ["Read", "Edit"] }));
  assert.ok(!T.teamRoleEdits({ disallowedTools: ["Edit", "Write", "MultiEdit", "NotebookEdit"] }));
  // A pattern is launched as the whole tool; only a bare deny removes it.
  assert.ok(T.teamRoleEdits({ tools: ["Read", "Edit(docs/**)"] }));
  assert.ok(T.teamRoleEdits({ tools: ["Edit(docs/**)"], disallowedTools: ["Edit(docs/**)"] }));
  assert.ok(!T.teamRoleEdits({ tools: ["Edit(docs/**)"], disallowedTools: ["Edit"] }));
  // A list the agent does not enforce limits nothing.
  assert.ok(T.teamRoleEdits({ tools: ["Read"] }, { tools: false, disallowed: false }));
  const lax = AGENTS.find((x) => !x.enforces.tools);
  if (lax) {
    const asked = preset({ id: "asked", roles: [{ name: "r", agent: lax.id, tools: ["Read"] }] });
    assert.deepEqual(T.reviewTeams([asked]), [], "a read-only list only asked of the member is not read-only");
  }
  for (const t of ["Edit", "Write", "MultiEdit", "NotebookEdit"]) assert.ok(RUST.includes(`"${t}"`), t);

  const g = T.reviewTeamGroup({ presets: [preset(), squad, panel], enabled: true });
  assert.deepEqual(g.choices.map((c) => c.value), ["", "debug-squad", "review-panel"]);
  assert.equal(g.defaultFor("deep"), "review-panel");
  assert.equal(g.defaultFor("standard"), "");
  assert.equal(T.reviewTeamGroup({ presets: [squad], enabled: true }).defaultFor("deep"), "debug-squad");
  assert.equal(T.reviewTeamGroup({ presets: [panel], enabled: false }), null);
  assert.equal(T.reviewTeamGroup({ presets: [preset()], enabled: true }), null);
});

test("a team is offered only where it pays, with the presets that can edit", () => {
  const ro = preset({ id: "review-panel", name: "Review panel", roles: [{ name: "tests", tools: ["Read"] }] });
  const item = (over = {}) => ({
    meta: { team: "" },
    waves: { waves: [{ id: "w2", title: "API" }, { id: "w3", title: "" }] },
    repos: [],
    ...over,
  });
  const offer = T.teamOffer({ item: item(), presets: [ro, preset()], enabled: true, picks: ["w2", "w3"] });
  assert.match(offer.detail, /^w2 \(API\) and w3 run in this round/);
  assert.deepEqual(offer.choices.map((c) => c.value), ["feature-crew", "solo"]);
  assert.equal(offer.choices[0].primary, true);
  const multi = T.teamOffer({ item: item({ repos: [{}, {}, {}] }), presets: [preset()], enabled: true });
  assert.match(multi.detail, /changes 3 repositories/);
  // Nothing to gain, already decided, teams off or no preset that edits: no question.
  for (const args of [
    { item: item(), picks: ["w2"] },
    { item: item({ meta: { team: "x" } }), picks: ["w2", "w3"] },
    { item: item(), picks: ["w2", "w3"], enabled: false },
    { item: item(), picks: ["w2", "w3"], presets: [ro] },
  ])
    assert.equal(T.teamOffer({ presets: [preset()], enabled: true, ...args }), null);
});

test("a clash team: members not started yet, questions to you, and who a message can go to", () => {
  const live = {
    members: [
      { name: "team-lead", lead: true, backendType: "clash", sessionId: "l" },
      { name: "dev", backendType: "clash", sessionId: "" },
      { name: "qa", backendType: "clash", sessionId: "q", isActive: true, doing: "waiting for your approval" },
    ],
    needsYou: [{ kind: "question", from: "dev", text: "Which API version?" }],
  };
  assert.ok(T.teamIsClash(live));
  assert.ok(!T.teamIsClash({ members: [{ name: "x", backendType: "in-process" }] }));
  assert.equal(T.teammateState(live.members[1]).label, "Not started");
  assert.deepEqual(T.teammateNow(live.members[1], live), { text: "wrote to you: Which API version?", tone: "warn" });
  assert.equal(T.teammateNow(live.members[2], live).tone, "warn", "an approval in its session waits on you");
  const [note] = T.teamCardNotes(live, { team: "crew", is_running: true });
  assert.deepEqual([note.kind, note.from, note.text], ["question", "dev", "dev: Which API version?"]);
  assert.deepEqual(T.teamSendChoices(live).map((c) => c.value), ["all", "team-lead", "dev", "qa"]);
  const TEAM_RUN = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "team_run.rs"), "utf8");
  assert.ok(TEAM_RUN.includes('S::Prompting => ("waiting for your approval"'), "the words teams.js waits on");
  assert.ok(TEAM_RUN.includes('pub const ALL: &str = "all"'));
  assert.deepEqual(T.teamTimeline([{ from: "dev", to: "team-lead", event: "done", text: "x" }])[0].label, "Task done");
});

test("a lead's team that waits on you is a reason on the lead's own row", () => {
  const lead = { id: "s1", name: "crew", status: "Thinking", is_running: true, last_modified: "2026-12-04 10:00" };
  const rows = attentionRows({
    sessions: [lead],
    teams: { s1: [{ kind: "plan", text: "reviewer waits for its plan to be approved" }] },
  });
  assert.equal(rows.length, 1, "one row for the lead");
  assert.equal(rows[0].band, BAND.prompting);
  assert.deepEqual(rows[0].reasons, ["team: reviewer waits for its plan to be approved"]);
  assert.ok(rows[0].team);
  assert.ok(rowActions(rows[0], { running: true }).includes("open-team"));
  const idle = attentionRows({ sessions: [lead], teams: { s1: [{ kind: "idle", text: "every teammate is idle" }] } })[0];
  assert.equal(idle.band, BAND.waiting);
  assert.deepEqual(attentionRows({ sessions: [{ ...lead, is_running: false }], teams: { s1: [{ kind: "plan", text: "x" }] } }), [], "a stopped lead's team waits on nobody");
  assert.deepEqual(attentionRows({ sessions: [lead], teams: {} }), []);
});

test("a message's backticks become code runs; an unclosed one stays text", () => {
  assert.equal(JSON.stringify(T.teamTextRuns("A cursor: `?after=<id>`, 50 a page.")), JSON.stringify([
    { code: false, text: "A cursor: " },
    { code: true, text: "?after=<id>" },
    { code: false, text: ", 50 a page." },
  ]));
  assert.equal(JSON.stringify(T.teamTextRuns("half `open")), JSON.stringify([{ code: false, text: "half `open" }]));
  assert.equal(JSON.stringify(T.teamTextRuns("")), "[]");
});

test("the sidebar lists running teams, then the presets, badged by what waits on you", () => {
  const live = {
    lead: {
      members: [
        { name: "team-lead", lead: true },
        { name: "backend", color: "blue", isActive: true },
        { name: "reviewer", color: "purple", isActive: false },
      ],
      tasks: [{ status: "completed" }, { status: "pending" }],
      needsYou: [{ kind: "permission" }],
    },
  };
  const m = T.teamSidebarModel(
    [{ id: "lead", name: "Auth crew", teammates: 2 }, { id: "fresh", name: "Debug", teammates: 0 }, { id: "known", name: "Review", teammates: 3 }],
    live,
    [{ ...preset(), install: "outdated" }, { id: "solo", roles: [] }]
  );
  assert.deepEqual(m.running.map((r) => [r.id, r.line, r.needs]), [
    ["lead", "2 teammates · 1 working · 1 of 2 tasks done", 1],
    ["fresh", "No teammates yet", 0],
    ["known", "3 teammates", 0],
  ]);
  assert.deepEqual(m.running[0].mates.map((x) => [x.name, x.color, x.state.id]), [["backend", "blue", "working"], ["reviewer", "purple", "idle"]]);
  assert.deepEqual(m.presets.map((p) => [p.id, p.name, p.label, p.tone, p.colors]), [
    ["feature-crew", "Feature crew", "Export out of date", "warn", ["blue", "purple"]],
    ["solo", "solo", "", "dim", []],
  ]);
  assert.equal(m.badge, 1);
  assert.equal(m.hot, true);
  assert.match(m.title, /1 question from your teams/);
  const quiet = T.teamSidebarModel([{ id: "a", name: "A", teammates: 1 }], {}, []);
  assert.equal(quiet.badge, 1);
  assert.equal(quiet.hot, false);
  assert.equal(quiet.title, "1 team running");
  assert.equal(T.teamSidebarModel([], {}, []).empty, true);
  assert.equal(T.teamSidebarModel(null, null, null).badge, 0);
});

test("each teammate says what it is on, and the team says where it stands", () => {
  const m = (name, over = {}) => ({ name, lead: false, isActive: false, ...over });
  const task = (id, owner, status, over = {}) => ({ id, subject: `T${id}`, owner, status, activeForm: "", blockedBy: [], ...over });
  const live = {
    members: [m("team-lead", { lead: true }), m("a", { isActive: true }), m("b"), m("c"), m("d"), m("e")],
    tasks: [task("1", "a", "in_progress", { activeForm: "Writing T1" }), task("2", "b", "pending", { blockedBy: ["1", "9"] }), task("3", "c", "completed"), task("4", "c", "completed")],
    messages: [{ from: "d", event: "idle", text: "x" }, { from: "d", event: "", text: "the   cursor is ?after", summary: "" }],
    needsYou: [],
  };
  const now = (name) => T.teammateNow(live.members.find((x) => x.name === name), live);
  assert.deepEqual(now("a"), { text: "Writing T1 · #1", tone: "working" });
  assert.deepEqual(now("b"), { text: "next: #2 T2 (waits on #1)", tone: "dim" }, "only an open blocker is named");
  assert.deepEqual(now("c"), { text: "finished #4 T4 and 1 more", tone: "done" });
  assert.deepEqual(now("d"), { text: "said: the cursor is ?after", tone: "dim" });
  assert.deepEqual(now("e"), { text: "", tone: "dim" });
  assert.deepEqual(now("team-lead"), { text: "2 of 4 tasks still open", tone: "dim" });
  // No task of its own: its transcript says what it is on, or how it ended.
  assert.deepEqual(T.teammateNow(m("f", { isActive: true, doing: "Searching EVALSHA" }), live), { text: "Searching EVALSHA", tone: "working" });
  assert.deepEqual(T.teammateNow(m("f", { doing: "Verdict: fixed" }), live), { text: "done: Verdict: fixed", tone: "done" });
  assert.deepEqual(now("a"), { text: "Writing T1 · #1", tone: "working" }, "a task in progress outranks the transcript");
  const asks = { ...live, needsYou: [{ kind: "plan", text: "a waits", from: "a" }, { kind: "idle", text: "all idle", from: "" }] };
  assert.deepEqual(T.teammateNow(asks.members[1], asks), { text: "waits for you to approve its plan", tone: "warn" });

  const run = { is_running: true };
  assert.deepEqual(T.teamHeadline(live, run), { text: "Working: 1 of 5 teammates, 2 of 4 tasks done", tone: "working" });
  assert.equal(T.teamHeadline(asks, run).text, "One teammate waits for you");
  const idle = { ...live, members: live.members.map((x) => ({ ...x, isActive: false })) };
  assert.equal(T.teamHeadline(idle, run).tone, "warn", "open tasks and nobody working is a stall");
  const done = { ...idle, tasks: idle.tasks.map((t) => ({ ...t, status: "completed" })) };
  assert.deepEqual(T.teamHeadline(done, run), { text: "Finished: every task is done and every teammate is idle", tone: "done" });
  assert.equal(T.teamHeadline(live, { is_running: false }).text, "Stopped with 2 of 4 tasks done");
  assert.equal(T.teamHeadline(null, run).text, "");
  assert.match(RUST, /pub from: String,/, "NeedsYou names who asks: teammateNow reads it");
});

test("the editor's slug is the backend's (application::ids::slugify)", () => {
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "ids.rs"), "utf8");
  const cases = [...rust.matchAll(/assert_eq!\(slugify\("([^"]*)", (\d+)\), "([^"]*)"\);/g)];
  assert.ok(cases.length >= 4, "the Rust cases were found");
  for (const [, text, max, want] of cases) assert.equal(T.teamSlug(text, Number(max)), want, text);
});

test("a teammate's card: its standing, its latest steps, what it was asked and its answer", () => {
  const now = Date.parse("2026-12-08T15:00:00Z");
  const run = {
    startedAt: now - 240000,
    endedAt: now - 60000,
    prompt: "Review PR 1",
    steps: [
      { at: now - 230000, doing: "Running", done: "Ran", what: "`git grep x`", detail: "Find x" },
      { at: now - 200000, doing: "Reading", done: "Read", what: "a.rb", detail: "", failed: true },
    ],
    skipped: 3,
    end: "working",
    answer: "",
    tools: 5,
  };
  const working = T.teammateCard({ name: "c", isActive: true, steps: 84, run }, now);
  assert.equal(working.status, "working");
  assert.equal(working.when, "for 4 min");
  assert.equal(working.tools, 84, "every run's steps, not only the latest's");
  assert.equal(working.asked, "Review PR 1");
  assert.equal(working.earlier, 3);
  assert.deepEqual(
    working.steps.map((s) => [s.text, s.aside, s.current, s.failed, s.offset]),
    [
      ["Find x", "`git grep x`", false, false, "+10 s"],
      ["Reading a.rb", "", true, true, "+40 s"],
    ]
  );
  const done = T.teammateCard({ name: "c", isActive: false, run: { ...run, end: "finished", answer: "All good", prompt: "(an earlier prompt)" } }, now);
  assert.equal(done.status, "finished");
  assert.equal(done.when, "1 min ago");
  assert.equal(done.answer, "All good");
  assert.equal(done.asked, "", "a prompt before the lines read is not shown");
  assert.equal(done.steps[1].current, false);
  assert.equal(T.teammateCard({ name: "c", isActive: false, run }, now).status, "stopped", "a working run nobody works on stopped");
  assert.equal(T.teammateCard({ name: "team-lead", lead: true, run }, now), null);
  assert.equal(T.teammateCard({ name: "c" }, now), null);
});

test("an in-process team with no task list reads as answered once every teammate is", () => {
  const mate = (end) => ({ name: "a", lead: false, isActive: false, run: { end } });
  const live = { team: {}, members: [{ name: "team-lead", lead: true }, mate("finished")], tasks: [], messages: [], needsYou: [] };
  assert.deepEqual(T.teamHeadline(live, { is_running: true }), { text: "Every teammate has answered; the lead takes it from here", tone: "done" });
  const fresh = { ...live, members: [live.members[0], { name: "a", lead: false, isActive: false }] };
  assert.equal(T.teamHeadline(fresh, { is_running: true }).text, "Idle: no tasks yet");
});
