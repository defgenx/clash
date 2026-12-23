// node --test gui/tests/*.test.js — the ◉ Keepers view's model
// (gui/dist/keepers.js), kept in step with `application::keeper`.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const k = require("../dist/keepers.js");

const view = (extra = {}, calls = []) => ({
  keeper: { id: "ci", name: "CI watcher", agent: "claude", cwd: "/w", wakes: [], ...extra },
  home: "/k/ci",
  calls,
  callsToday: 2,
  next: {},
  wakes: [],
});
const row = (status, running = true) => ({ id: "s1", keeper: "ci", status, is_running: running });

test("a keeper's state reads its session and its calls", () => {
  const pending = [{ id: "c", state: "pending" }];
  assert.equal(k.keeperState(view(), null, false).id, "off");
  assert.equal(k.keeperState(view({ paused: true }), null, true).id, "paused");
  assert.equal(k.keeperState(view(), null, true).id, "asleep");
  assert.equal(k.keeperState(view({}, pending), row("Idle", false), true).id, "waking");
  assert.equal(k.keeperState(view(), row("Waiting"), true).id, "idle");
  assert.equal(k.keeperState(view({}, pending), row("Waiting"), true).id, "due");
  assert.equal(k.keeperState(view(), row("Prompting"), true).id, "blocked");
  assert.equal(k.keeperState(view(), row("Thinking"), true).id, "working");
  // Holding its calls: held, unless its run is still going or asks for you.
  const held = view({ holding: true }, pending);
  assert.equal(k.keeperState(held, null, true).label, "holding calls");
  assert.equal(k.keeperState(held, row("Waiting"), true).id, "holding");
  assert.equal(k.keeperState(held, row("Thinking"), true).id, "working");
  assert.equal(k.keeperState(held, row("Prompting"), true).id, "blocked");
});

test("a keeper is paused fully, holds its calls, or runs, and offers the way out of each", () => {
  assert.equal(k.keeperPause({}), "off");
  assert.equal(k.keeperPause({ holding: true }), "hold");
  assert.equal(k.keeperPause({ paused: true }), "full");
  const acts = (keeper) => k.keeperPauseActions(keeper).map((p) => `${p.label}:${p.mode}`);
  assert.deepEqual(acts({}), ["Hold calls:hold", "Pause:full"]);
  assert.deepEqual(acts({ holding: true }), ["Resume:off", "Pause fully:full"]);
  assert.deepEqual(acts({ paused: true }), ["Resume:off"]);
  for (const p of k.keeperPauseActions({})) assert.ok(p.title && p.done, p.mode);
  assert.match(k.keeperPauseActions({})[1].title, /Nothing wakes it/);
  // The desktop and the phone set it through the same modes.
  const app = require("./app-src").appSource();
  const phone = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  assert.match(app, /invoke\("set_keeper_pause", \{ id, mode: p\.mode \}\)/);
  assert.match(phone, /"pause", \{ mode: p\.mode \}/);
  assert.doesNotMatch(app + phone, /set_keeper_paused|paused: !card\.paused/);
  const rs = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "keeper.rs"), "utf8");
  for (const m of ["off", "hold", "full"]) assert.match(rs, new RegExp(`Pause::\\w+ => "${m}"`), m);
});

test("a keeper says what it is for, on its card and its sidebar row", () => {
  const v = { ...view({ about: "" }), about: "Says why CI broke on my PRs" };
  assert.equal(k.keeperCard(v, [], { enabled: true }, 0).about, "Says why CI broke on my PRs");
  assert.equal(k.keeperSidebarLine(v, [], { enabled: true }, 0).about, "Says why CI broke on my PRs");
  assert.equal(k.keeperCard(view(), [], { enabled: true }, 0).about, "");
});

test("the running row wins over a stale one", () => {
  const rows = [{ id: "old", keeper: "ci", is_running: false }, { id: "new", keeper: "ci", is_running: true }, { id: "x" }];
  assert.equal(k.keeperRow(rows, "ci").id, "new");
  assert.equal(k.keeperRow(rows, "nope"), null);
});

test("a card carries the limit, the wakes and the calls", () => {
  const v = {
    ...view({ wakes: [{ id: "w1", on: { kind: "every", minutes: 60 } }, { id: "w2", enabled: false, on: { kind: "signal", signal: "handback" } }] }, [
      { id: "c2", state: "pending", source: "you", text: "check main\nplease", at: 1000 },
      { id: "c1", state: "skipped", source: "schedule", reason: "every hour", note: "paused", at: 10 },
    ]),
    wakes: ["every hour", "when an agent hands an item back"],
    next: { w1: "10:00" },
  };
  const card = k.keeperCard(v, [row("Waiting")], { enabled: true, dailyCalls: 24 }, 61_000);
  assert.equal(card.today, "2/24 calls today");
  assert.deepEqual(card.wakes.map((w) => [w.text, w.next, w.enabled]), [
    ["every hour", "10:00", true],
    ["when an agent hands an item back", "", false],
  ]);
  assert.equal(card.pending, 1);
  assert.equal(card.calls[0].text, "you · check main");
  assert.equal(card.calls[0].cancellable, true);
  assert.equal(card.calls[1].note, "paused");
  assert.equal(card.calls[1].when, "1 min ago");
  assert.equal(k.keeperCard(view({ dailyCalls: 5 }), [], { dailyCalls: 24 }, 0).today, "2/5 calls today");
  // No limit: on the keeper, or shared.
  assert.equal(k.keeperCard(view({ dailyCalls: k.NO_CALL_LIMIT }), [], { dailyCalls: 24 }, 0).today, "2 calls today · no limit");
  assert.equal(k.keeperCard(view({}), [], { dailyCalls: 0 }, 0).today, "2 calls today · no limit");
  const free = k.usage({ keeper: { dailyCalls: k.NO_CALL_LIMIT }, callsToday: 900 }, { dailyCalls: 24 });
  assert.deepEqual([free.limit, free.full, free.frac], [0, false, 0]);
  assert.deepEqual(
    k.DAILY_LIMITS.map((n) => k.dailyLimitWords(n, { dailyCalls: 0 })),
    ["the shared limit (none)", "5 a day", "10 a day", "24 a day", "50 a day", "100 a day", "200 a day", "500 a day", "no limit"]
  );
});

test("wake drafts round-trip and refuse what the backend refuses", () => {
  for (const w of [
    { id: "w1", on: { kind: "daily", at: "09:00", days: ["mon", "fri"] }, prompt: "brief", skill: "clash-pr-review", enabled: true },
    { id: "w2", on: { kind: "every", minutes: 90 }, prompt: "look", enabled: false },
    { id: "w3", on: { kind: "signal", signal: "ci-failing", project: "api" }, prompt: "", enabled: true },
  ])
    assert.deepEqual(k.wakeFromDraft(k.wakeDraft(w)).wake, { skill: "", ...w });
  // Every day is stored as none.
  const daily = k.wakeDraft({ on: { kind: "daily", at: "08:30", days: [] }, prompt: "x" });
  assert.equal(daily.days.length, 7);
  assert.deepEqual(k.wakeFromDraft(daily).wake.on.days, []);
  const bad = (d) => k.wakeFromDraft({ ...k.wakeDraft(null), prompt: "x", ...d }).error;
  assert.ok(bad({ kind: "every", minutes: 2 }));
  assert.ok(bad({ at: "25:00" }));
  assert.ok(bad({ days: [] }));
  assert.ok(bad({ prompt: " " }));
  assert.ok(bad({ kind: "signal", signal: "comet" }));
  assert.equal(bad({ kind: "signal", signal: "handback", prompt: "" }), undefined);
});

test("templates are valid wakes once their blanks are filled", () => {
  for (const t of k.KEEPER_TEMPLATES)
    for (const w of t.wakes) {
      const d = k.wakeDraft(w);
      // A GitHub wake names your repositories: the template cannot.
      if (d.kind === "github") d.repos = "o/r";
      assert.equal(k.wakeFromDraft(d).error, undefined, t.id);
    }
});

test("outside wakes round-trip and refuse what the backend refuses", () => {
  for (const w of [
    { id: "w1", on: { kind: "github", repos: ["o/r", "o/s"], from: ["ana"], every: 10 }, prompt: "", enabled: true },
    { id: "w2", on: { kind: "tracker", tracker: "jira", label: "keeper", every: 5 }, prompt: "triage", enabled: true },
    { id: "w3", on: { kind: "slack", channels: ["team-ci"], from: ["ana"], every: 30 }, prompt: "", enabled: true },
    { id: "w4", on: { kind: "webhook" }, prompt: "", enabled: false },
    { id: "w5", on: { kind: "signal", signal: "ci-failing", project: "", item: "api/auth" }, prompt: "", enabled: true },
  ])
    assert.deepEqual(k.wakeFromDraft(k.wakeDraft(w)).wake, { skill: "", ...w });
  // A polled wake that names no interval looks every 5 minutes, never past an hour.
  const polled = (on, poll) => k.wakeFromDraft({ ...k.wakeDraft({ on }), ...(poll ? { poll } : {}) }).wake.on.every;
  assert.equal(polled({ kind: "tracker", tracker: "linear", label: "x" }), 5);
  assert.equal(polled({ kind: "github-notifications", reasons: [], repos: [] }, 600), 60);
  const bad = (d) => k.wakeFromDraft({ ...k.wakeDraft(null), ...d }).error;
  assert.ok(bad({ kind: "github", repos: "" }));
  assert.ok(bad({ kind: "github", repos: "not-a-repo" }));
  assert.ok(bad({ kind: "tracker", label: 'a"b' }));
  assert.ok(bad({ kind: "slack", channels: "" }), "a Slack check names its channels or an app");
  assert.ok(bad({ kind: "slack", channels: "a b/c" }));
  assert.ok(bad({ kind: "slack", channels: "ops", every: 1 }));
  assert.equal(bad({ kind: "slack", channels: "#ops", from: "", every: 15 }), undefined);
  assert.ok(bad({ kind: "signal", signal: "handback", item: "noslash" }));
  assert.ok(bad({ kind: "signal", signal: "session-errored", item: "a/b" }));
  // Every kind the editor offers is one the backend knows.
  const rust = fs.readFileSync(path.join(__dirname, "../../src/domain/keeper.rs"), "utf8");
  for (const kind of k.KEEPER_KINDS) {
    const variant = kind.id
      .split("-")
      .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
      .join("");
    assert.ok(new RegExp(`^\\s+${variant}\\b`, "m").test(rust), kind.id);
  }
});

test("a notifications wake keeps its reasons and repositories", () => {
  const d = k.wakeDraft({ on: { kind: "github-notifications", reasons: ["mention", "state_change"], repos: ["o/r"] } });
  assert.equal(d.repos, "o/r");
  assert.deepEqual(
    k.notificationReasonChoices(d.reasons).map((r) => r.id).filter((id) => !k.KEEPER_NOTIFICATION_REASONS.find((r) => r.id === id).common),
    ["state_change"]
  );
  assert.equal(k.draftWords(d), "on a GitHub notification (mentioned, state changed)");
  assert.equal(k.draftWords({ ...d, reasons: [] }), "on any GitHub notification");
  const out = k.wakeFromDraft({ ...d, reasons: ["state_change", "nope", "mention"], repos: "" });
  assert.deepEqual(out.wake.on, { kind: "github-notifications", reasons: ["mention", "state_change"], repos: [], every: 5 });
  assert.ok(k.wakeFromDraft({ ...d, repos: "not a repo" }).error);
  // A fresh draft of another kind starts on the common asks.
  assert.deepEqual(k.wakeDraft({ on: { kind: "every", minutes: 30 } }).reasons, ["review_requested", "mention"]);
});

test("notification reasons match the Rust side", () => {
  const src = fs.readFileSync(path.join(__dirname, "../../src/application/keeper_ingress.rs"), "utf8");
  const block = src.slice(src.indexOf("pub const NOTIFICATION_REASONS"), src.indexOf("];", src.indexOf("pub const NOTIFICATION_REASONS")));
  const rust = [...block.matchAll(/"([a-z_]+)"/g)].map((m) => m[1]).sort();
  assert.deepEqual(k.KEEPER_NOTIFICATION_REASONS.map((r) => r.id).sort(), rust);
});

test("a result card is drawn once for both pages", () => {
  const { stubEl, descendants } = require("./extract-fn.js");
  const el = (tag, cls, text) => {
    const e = stubEl(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  };
  const r = k.resultView({
    kind: "pr",
    ref: "api#4",
    url: "https://github.com/o/api/pull/4",
    did: "opened",
    outcome: "attention",
    session: "Fix CI",
    sessionId: "s9",
    sessionLine: "waiting on you",
    links: [{ label: "run", url: "https://ci/1" }, { label: "bad", url: "javascript:x" }],
  });
  const opened = [];
  const full = k.keeperResultNode(el, r, { ring: "waiting", openUrl: (u) => opened.push(u), openSession: null, sessionTitle: "not here" });
  const all = descendants(full);
  const chip = all.find((x) => x.className === "keeper-run-chip");
  assert.equal(chip.disabled, true);
  assert.equal(chip.title, "not here");
  const refs = all.filter((x) => x.className === "keeper-ref");
  assert.deepEqual(refs.map((x) => x.textContent), [`${r.kindGlyph} api#4`, "run"]);
  for (const x of refs) x.onclick({ stopPropagation() {} });
  assert.deepEqual(opened, ["https://github.com/o/api/pull/4", "https://ci/1"]);
  // The feed's one-line form: the session line, and an Open button when it can be opened.
  let went = 0;
  const compact = k.keeperResultNode(el, r, { compact: true, openUrl() {}, openSession: () => went++ });
  assert.ok(compact.className.includes("compact"));
  const open = compact.children[compact.children.length - 1];
  assert.equal(open.textContent, "Open");
  open.onclick({ stopPropagation() {} });
  assert.equal(went, 1);
  assert.ok(descendants(compact).some((x) => x.textContent === "waiting on you"));
});

test("a result that needs you can be answered or marked handled", () => {
  const { stubEl, descendants } = require("./extract-fn.js");
  const el = (tag, cls, text) => {
    const e = stubEl(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  };
  const raw = { kind: "note", ref: "review backlog", did: "queued", outcome: "attention", summary: "Say if you want a faster pace." };
  const r = k.resultView(raw, "c1");
  assert.deepEqual([r.callId, r.thing], ["c1", "review backlog"]);
  const done = [];
  const o = { openUrl() {}, openSession: null, answer: () => done.push("answer"), settle: () => done.push("settle") };
  for (const compact of [false, true]) {
    const labels = descendants(k.keeperResultNode(el, r, { ...o, compact })).filter((x) => x.tagName === "BUTTON" || x.tagName === "button");
    assert.deepEqual(labels.map((x) => x.textContent), ["Answer…", "Done"]);
    for (const b of labels) b.onclick({ stopPropagation() {} });
  }
  assert.deepEqual(done, ["answer", "settle", "answer", "settle"]);
  assert.equal(k.keeperAnswerText(r, " skip bots \n"), "About what you reported (queued review backlog: Say if you want a faster pace.), my answer: skip bots");
  // Handled, or fine all along: nothing to answer.
  const handled = k.resultView({ ...raw, outcome: "ok", settled: true }, "c1");
  assert.equal(handled.badge, "handled");
  for (const x of [handled, k.resultView({ ...raw, outcome: "ok" }, "c1")])
    assert.ok(!descendants(k.keeperResultNode(el, x, o)).some((b) => b.textContent === "Done"));
  // The inbox stops listing it.
  const view = (settled) => ({ keeper: { id: "k", name: "K" }, outcomes: [{ callId: "c1", at: 1000, results: [settled ? { ...raw, outcome: "ok", settled: true } : raw] }] });
  assert.equal(k.keeperInboxRows([view(false)], 2000).length, 1);
  assert.equal(k.keeperInboxRows([view(true)], 2000).length, 0);
});

test("a call line says where its reply went", () => {
  const sent = { id: "c", state: "sent", source: "github", from: "ana", reason: "/keeper on o/r#4", replyTo: "o/r#4", at: 1 };
  assert.equal(k.callLine(sent, 2).text, "GitHub from ana · /keeper on o/r#4");
  assert.equal(k.callLine(sent, 2).reply, "↩ reply goes to o/r#4");
  assert.equal(k.callLine({ ...sent, replied: "posted" }, 2).reply, "↩ replied to o/r#4");
  const failed = k.callLine({ ...sent, replied: "not posted: 403" }, 2);
  assert.equal(failed.reply, "↩ not posted: 403");
  assert.ok(failed.replyFailed);
  assert.equal(k.callLine({ id: "x", state: "sent", source: "you" }, 2).reply, "");
});

test("an item's keepers say what they watch it for", () => {
  const lines = k.itemKeeperLines([
    { id: "ci", name: "CI", watching: ["ci-failing", "handback"] },
    { id: "b", name: "Brief", watching: [] },
  ]);
  assert.equal(lines[0].text, "watches it: when a PR's checks fail, when an agent hands an item back");
  assert.equal(lines[1].watching, false);
  assert.ok(!k.ITEM_SIGNALS.some((s) => s.id === "session-errored"));
});

test("signals and autonomy levels match the Rust side", () => {
  const src = fs.readFileSync(path.join(__dirname, "../../src/domain/keeper.rs"), "utf8");
  const rust = [...src.matchAll(/SignalKind::\w+ => "([a-z-]+)",/g)].map((m) => m[1]).filter((s) => s !== "unknown");
  assert.deepEqual(k.KEEPER_SIGNALS.map((s) => s.id), rust);
  const rules = fs.readFileSync(path.join(__dirname, "../../src/application/keeper.rs"), "utf8");
  for (const s of k.KEEPER_SIGNALS) assert.ok(rules.includes(`=> "${s.label}",`), s.id);
  const autonomy = fs.readFileSync(path.join(__dirname, "../../src/application/autonomy.rs"), "utf8");
  const levels = [...autonomy.matchAll(/Self::\w+ => "([a-z]+)",/g)].map((m) => m[1]);
  assert.deepEqual(k.KEEPER_AUTONOMY.map((a) => a.id), [...new Set(levels)].slice(0, 5));
  for (const a of k.KEEPER_AUTONOMY) assert.ok(autonomy.includes(`=> "${a.label}",`), a.label);
});

test("the old permission values read as autonomy levels", () => {
  assert.equal(k.autonomyOf({ permission: "plan" }), "look");
  assert.equal(k.autonomyOf({ autonomy: "auto" }), "auto");
  assert.equal(k.autonomyOf({}), "ask");
  assert.equal(k.autonomyOf({ autonomy: "yolo" }), "ask");
});

test("the timeline repeats an interval and keeps one lane per wake", () => {
  const now = 1_000_000_000;
  const v = view({
    wakes: [
      { id: "a", on: { kind: "every", minutes: 360 } },
      { id: "b", on: { kind: "daily", at: "09:00" } },
      { id: "c", on: { kind: "every", minutes: 60 }, enabled: false },
      { id: "d", on: { kind: "slack", channels: ["x"], every: 600 } },
    ],
  });
  v.nextAt = { a: now + 60_000, b: now + 3 * 3600_000, c: now + 1, d: now - 5 };
  const marks = k.timelineMarks(v, now, 24);
  assert.equal(marks.filter((m) => m.wake === "a").length, 4, "every 6 h over 24 h");
  assert.equal(marks.filter((m) => m.wake === "b").length, 1);
  assert.ok(!marks.some((m) => m.wake === "c"), "an off wake never fires");
  assert.equal(marks.filter((m) => m.wake === "d")[0].at, now, "a late one is due now");
  assert.ok(marks.every((m, i) => i === 0 || marks[i - 1].at <= m.at), "soonest first");
  assert.ok(marks.every((m) => m.pos >= 0 && m.pos <= 1));
  assert.deepEqual(k.timelineLanes(v, now, 24).map((l) => l.wake), ["a", "b", "d"], "the keeper's wake order");
  assert.deepEqual(k.timelineMarks({ ...v, keeper: { ...v.keeper, paused: true } }, now), [], "paused: nothing on its own");
  assert.equal(k.nextWake(v, now), "now");
});

test("the wiring lists every wake, you, and where the work goes", () => {
  const v = view({ wakes: [{ id: "w", on: { kind: "signal" }, enabled: false }], report: "slack:ops", propose: true });
  v.wakes = ["when a PR's checks fail"];
  const w = k.keeperWiring(v, {}, [{ slug: "a" }]);
  assert.deepEqual(w.triggers.map((t) => [t.text, t.on]), [["when a PR's checks fail", false], ["you, when you call it", true]]);
  assert.equal(w.outputs.find((o) => o.id === "report").text, "replies in Slack ops");
  assert.equal(w.outputs.find((o) => o.id === "propose").text, "suggests work · 1 draft");
  const items = [
    { slug: "a", meta: { proposedBy: "keeper:ci", createdAt: 1 } },
    { slug: "b", meta: { proposedBy: "keeper:other" } },
    { slug: "c", meta: { proposedBy: "keeper:ci", createdAt: 5 } },
  ];
  assert.deepEqual(k.keeperProposals(items, "ci").map((i) => i.slug), ["c", "a"]);
});

test("hook events and callers match the bus rules on the Rust side", () => {
  const bus = fs.readFileSync(path.join(__dirname, "../../src/application/keeper_bus.rs"), "utf8");
  const events = [...bus.slice(bus.indexOf("pub const HOOK_EVENTS")).matchAll(/\("([a-z-]+)", "[A-Za-z]+", "[^"]+"\)/g)].map((m) => m[1]);
  assert.deepEqual(k.KEEPER_HOOK_EVENTS.map((e) => e.id), events);
  const accepts = /pub const ACCEPTS: \[&str; \d\] = \[([^\]]+)\]/.exec(bus)[1].match(/"([a-z]+)"/g).map((x) => x.slice(1, -1));
  assert.deepEqual(k.KEEPER_ACCEPTS.map((a) => a.id), accepts);
  assert.deepEqual(k.KEEPER_TELL.map((t) => t.id), ["", "callers", "any"]);
  assert.ok(Math.max(...k.STARTS_PRESETS.filter((n) => n !== k.NO_START_LIMIT)) <= Number(/MAX_PARALLEL_STARTS: u32 = (\d+)/.exec(bus)[1]));
  const domain = fs.readFileSync(path.join(__dirname, "../../src/domain/keeper.rs"), "utf8");
  assert.ok(/NO_START_LIMIT: u32 = u32::MAX/.test(domain) && k.NO_START_LIMIT === 2 ** 32 - 1);
  assert.equal(k.startsLimitWords(k.NO_START_LIMIT), "any number at once");
  assert.equal(k.startsLimitWords(5), "at most 5 at once");
  assert.equal(k.startsLimitWords(0), "at most 3 at once", "0 is the default");
  assert.equal(k.startsLimitWords(1), "one at a time");
});

test("a hook wake round-trips and refuses what the backend refuses", () => {
  const hook = (on) => k.wakeFromDraft(k.wakeDraft({ on: { kind: "hook", ...on }, prompt: "" }));
  assert.deepEqual(hook({ event: "tool-failed", cwd: "/w/app/", tool: "Bash" }).wake.on, { kind: "hook", event: "tool-failed", cwd: "/w/app", tool: "Bash" });
  assert.deepEqual(hook({ event: "stop", tool: "Bash" }).wake.on, { kind: "hook", event: "stop", cwd: "", tool: "" });
  assert.ok(hook({ event: "nope" }).error);
  assert.ok(hook({ event: "stop", cwd: "relative" }).error);
  assert.ok(hook({ event: "tool-failed", tool: "rm -rf" }).error);
});

test("the wiring shows who may call it and what it may do to sessions", () => {
  const v = view({ accepts: ["sessions", "keepers"], tell: "callers", mayStart: true, parallelStarts: 5 });
  v.tellsToday = 2;
  v.startsRunning = 1;
  v.startsWaiting = 2;
  const w = k.keeperWiring(v, {}, []);
  const callers = w.triggers.find((t) => t.kind === "callers");
  assert.equal(callers.text, "calls from any session, other keepers");
  assert.ok(callers.bus && callers.fixed);
  assert.equal(w.outputs.find((o) => o.id === "tell").text, "tells its callers · 2 today");
  assert.equal(w.outputs.find((o) => o.id === "start").text, "starts sessions · 1 working, 2 waiting · at most 5 at once");
  const team = k.keeperWiring(view({ mayStart: true, parallelStarts: 2, startTeam: "review-panel" }), {}, []);
  assert.match(team.outputs.find((o) => o.id === "start").text, /^starts sessions as the review-panel team · /);
  const auto = k.keeperWiring(view({ mayStart: true, startTeam: k.AUTO_TEAM }), {}, []);
  assert.match(auto.outputs.find((o) => o.id === "start").text, /^starts sessions, alone or as a team it picks per job · /);
  // The frontend's word for "the keeper decides" is the backend's.
  const teamsRs = fs.readFileSync(path.join(__dirname, "../../src/application/teams.rs"), "utf8");
  assert.ok(teamsRs.includes(`pub const AUTO_TEAM: &str = "${k.AUTO_TEAM}";`));
  const quiet = k.keeperWiring(view({}), {}, []);
  assert.equal(quiet.triggers.find((t) => t.kind === "callers"), undefined);
  assert.deepEqual(quiet.outputs.filter((o) => o.id === "tell" || o.id === "start").map((o) => o.on), [false, false]);
});

test("sessions a keeper started sit under it, and only while it exists", () => {
  const sessions = [
    { id: "a", name: "zeta", started_by: "keeper:ci", is_running: false },
    { id: "b", name: "alpha", started_by: "keeper:ci", is_running: true },
    { id: "c", name: "mine" },
    { id: "d", name: "orphan", started_by: "keeper:gone" },
  ];
  assert.deepEqual(k.keeperStartedRows(sessions, "ci").map((s) => s.id), ["b", "a"]);
  const views = [view()];
  assert.equal(k.startedByKeeper(sessions[0], views), "ci");
  assert.equal(k.startedByKeeper(sessions[2], views), "");
  assert.equal(k.startedByKeeper(sessions[3], views), "", "a removed keeper's sessions go back to the list");
  assert.equal(k.callLine({ source: "session", from: "api", state: "sent", text: "watch CI" }, 0).text, "session from api · watch CI");
});

test("reply destinations are only the ones that would work", () => {
  const ids = (s) => k.keeperReportChoices(s, "").filter((c) => !c.disabled).map((c) => c.id);
  assert.deepEqual(ids({ slackBy: "keeper" }), ["", "slack:", "slack:@me", "slack:@owner"], "no chat webhook set");
  assert.deepEqual(ids({ slackBy: "webhook", chatWebhookSet: true }), ["", "chat"], "no Slack webhook set");
  assert.deepEqual(ids({ slackBy: "webhook", chatWebhookSet: true, slackWebhookSet: true }), ["", "chat", "slack:webhook"]);
  assert.ok(k.keeperReportChoices({ slackBy: "keeper" }, "slack:ops").some((c) => c.id === "slack:ops"), "the current channel stays");
  // The PR's author is a person, not a channel: offered once, never as "(now)".
  assert.equal(k.keeperReportChoices({ slackBy: "keeper" }, "slack:@owner").filter((c) => c.id === "slack:@owner").length, 1);
  assert.equal(k.isSlackChannelReport("slack:@owner"), false);
  assert.equal(k.isSlackChannelReport("slack:webhook"), false);
  assert.equal(k.isSlackChannelReport("slack:ops"), true);
  // A webhook posts to its own channel and cannot send a direct message.
  assert.ok(!ids({ slackBy: "webhook", slackWebhookSet: true }).includes("slack:@owner"));
  const owner = k.keeperWiring(view({ report: "slack:@owner" })).outputs.find((o) => o.id === "report");
  assert.equal(owner.text, "DMs the person it is about on Slack");
  assert.equal(k.keeperWiring(view({ report: "slack:@me" })).outputs.find((o) => o.id === "report").text, "DMs you on Slack");
  assert.equal(k.isSlackChannelReport("slack:@me"), false);
});

test("the template picker has a card per template, glyph from its first wake", () => {
  const cards = k.keeperTemplateCards();
  assert.equal(cards.length, k.KEEPER_TEMPLATES.length - 1, "Blank is the picker's Manual, not a card");
  const by = Object.fromEntries(cards.map((c) => [c.id, c]));
  assert.equal(by.blank, undefined);
  // Every preset sits in exactly one section of the picker.
  const groups = k.keeperTemplatePicker("");
  assert.deepEqual(groups.map((g) => g.id), k.TEMPLATE_GROUPS.map((g) => g.id));
  assert.equal(groups.reduce((n, g) => n + g.cards.length, 0), cards.length);
  assert.deepEqual(k.keeperTemplatePicker("disk docker").map((g) => g.cards.map((c) => c.id)), [["disk"]]);
  assert.deepEqual(k.keeperTemplatePicker("no such preset"), []);
  assert.ok(k.assistedKeeperPrompt(" watch CI ").endsWith("What I want it to do: watch CI"));
  assert.ok(k.assistedKeeperPrompt("").includes("asking me what it should do"));
  assert.equal(by.morning.glyph, "⏰");
  assert.equal(by.morning.autonomy, "Auto");
  assert.equal(by.unsticker.glyph, "⚡");
  for (const c of cards) assert.ok(c.label && c.detail, c.id);
});

test("the sidebar line says what needs you before what is next", () => {
  const now = 0;
  const v = { ...view({ wakes: [{ id: "a", on: { kind: "every", minutes: 60 } }] }), nextAt: { a: 30 * 60_000 } };
  assert.equal(k.keeperSidebarLine(v, [], { enabled: true }, now).sub, "next in 30 min");
  assert.equal(k.keeperSidebarLine(v, [row("Prompting")], { enabled: true }, now).sub, "needs you");
  assert.equal(k.keepersNeedingYouCount([v], [row("Prompting")]), 1);
  assert.equal(k.keepersNeedingYouCount([v], [row("Waiting")]), 0);
  assert.equal(k.keeperOrb({ id: "blocked" }), "orb-blocked");
});

test("the browser build publishes what app.js reads", () => {
  const code = fs.readFileSync(path.join(__dirname, "../dist/keepers.js"), "utf8");
  const window = {};
  vm.runInNewContext(code, { window });
  const app = require("./app-src").appSource();
  // A rename here fails at click time, not at boot: pin every name app.js reads.
  for (const name of ["keeperCard", "wakeDraft", "wakeFromDraft", "KEEPER_TEMPLATES", "KEEPER_SIGNALS", "KEEPER_AUTONOMY", "KEEPER_DAYS", "KEEPER_KINDS", "ITEM_SIGNALS", "EVERY_PRESETS", "SLACK_PRESETS", "DAILY_LIMITS", "SLEEP_PRESETS", "minutesLabel", "autonomyOf", "keeperOrb", "timelineLanes", "nextWake", "keeperWiring", "keeperProposals", "usage", "keeperSidebarLine", "keepersNeedingYouCount", "keeperReportChoices", "itemKeeperLines", "KEEPER_HOOK_EVENTS", "HOOK_TOOLS", "KEEPER_ACCEPTS", "KEEPER_TELL", "STARTS_PRESETS", "keeperStartedRows", "startedByKeeper", "keeperTemplatePicker", "assistedKeeperPrompt", "KEEP_PRESETS", "POLL_PRESETS", "modelGroups", "keeperModelChoices", "DAY_PRESETS", "dayPresetOf", "timeGrid", "withTime"]) {
    assert.ok(app.includes(name), `${name} is read by app.js`);
    assert.notEqual(window[name], undefined, `${name} is published`);
  }
});

test("the phone page shows keepers through the desktop's own model", () => {
  const dist = path.join(__dirname, "..", "dist");
  const page = fs.readFileSync(path.join(dist, "remote", "index.html"), "utf8");
  const js = fs.readFileSync(path.join(dist, "remote", "remote.js"), "utf8");
  const rs = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "remote.rs"), "utf8");
  assert.match(page, /<script src="keepers\.js"><\/script>/);
  assert.match(rs, /"\/remote\/keepers\.js"/);
  assert.match(js, /keeperCard\(v, data\.sessions/);
  // Call and pause are actions: offered only when the desktop allows them.
  assert.match(js, /const may = actionsOn\(\);/);
  // Every action the machine takes on a keeper has its button here, and all go
  // through the one helper that says how it went.
  const ops = [...rs.matchAll(/"\/api\/keepers\/\{id\}\/(\w+)",/g)].map((m) => m[1]).filter((op) => op !== "hook");
  assert.deepEqual(ops, ["call", "pause", "clear", "recall", "cancel", "settle", "rule", "continue"]);
  for (const op of ops) assert.match(js, new RegExp(`keeperAct\\([^\\n]*"${op}",`), op);
  assert.equal(js.split("/api/keepers/").length, 2, "one place builds the route");
});

test("the model picker groups by provider, presets first, and the search keeps the current model", () => {
  const models = [
    { value: "", label: "Default", group: "" },
    { value: "opus", label: "opus", group: "" },
    { value: "openrouter:anthropic/claude-fable-5.2", label: "anthropic/claude-fable-5.2", group: "openrouter" },
    { value: "openrouter:meta/llama-4", label: "meta/llama-4", group: "openrouter" },
    { value: "amazon-bedrock/anthropic.claude-haiku", label: "Claude Haiku", group: "amazon-bedrock" },
  ];
  const all = k.modelGroups(models, "", "");
  assert.deepEqual(all.groups.map((g) => [g.label, g.models.length]), [["", 2], ["OpenRouter", 2], ["Amazon Bedrock", 1]]);
  assert.equal(all.catalog, true);
  assert.equal(all.total, 5);

  const fable = k.modelGroups(models, "opus", "router fable");
  assert.deepEqual(fable.groups.flatMap((g) => g.models.map((m) => m.value)), ["opus", "openrouter:anthropic/claude-fable-5.2"]);

  const gone = k.modelGroups(models, "old-model", "bedrock");
  assert.equal(gone.groups[0].group, "", "the current model's group stays first");
  assert.equal(gone.groups[0].models[0].label, "old-model (now)");
  assert.equal(k.modelGroups([{ value: "", label: "Default" }], "", "").catalog, false);
  const old = k.modelGroups([{ value: "o5", label: "O5", group: "older" }, { value: "o6", label: "O6" }], "", "").groups;
  assert.deepEqual(old.map((g) => [g.label, g.models[0].value]), [["", "o6"], ["Older models", "o5"]]);
  assert.equal(k.providerLabel("claude-subscription-directsdk"), "Claude Subscription Directsdk");
});

test("the time picker offers every hour and the minutes in fives, keeping an odd minute", () => {
  const g = k.timeGrid("14:30");
  assert.equal(g.label, "14:30");
  assert.equal(g.hours.length, 24);
  assert.deepEqual(g.hours.filter((c) => c.on).map((c) => c.label), ["14"]);
  assert.equal(g.minutes.length, 12);
  assert.deepEqual(g.minutes.filter((c) => c.on).map((c) => c.label), [":30"]);
  const odd = k.timeGrid("07:37");
  assert.equal(odd.minutes.length, 13);
  assert.deepEqual(odd.minutes.slice(7, 9).map((c) => c.v), [35, 37]);
  assert.equal(k.timeGrid("nonsense").label, "09:00");
  assert.equal(k.withTime("14:30", "h", 7), "07:30");
  assert.equal(k.withTime("14:30", "m", 5), "14:05");
});

test("a day set reads as its named preset, or none when picked by hand", () => {
  assert.equal(k.dayPresetOf(["mon", "tue", "wed", "thu", "fri"]), "weekdays");
  assert.equal(k.dayPresetOf(["sun", "sat"]), "weekend");
  assert.equal(k.dayPresetOf(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]), "every");
  assert.equal(k.dayPresetOf(["mon", "tue", "wed", "thu"]), "");
});

test("the review-requests template may start its review sessions, and its prompt sizes the depth", () => {
  const t = k.KEEPER_TEMPLATES.find((x) => x.id === "review-requests");
  assert.equal(t.mayStart, true);
  assert.ok(k.STARTS_PRESETS.includes(t.parallelStarts));
  // It listens without anything installed: GitHub's notifications, the apps on Slack, and a sweep.
  assert.deepEqual(t.wakes.map((w) => w.on.kind), ["github-notifications", "slack", "every", "webhook"]);
  assert.deepEqual(t.wakes[0].on.reasons, ["review_requested"]);
  assert.deepEqual(t.wakes[1].on.apps, ["github", "linear"]);
  assert.ok(k.EVERY_PRESETS.includes(t.wakes[2].on.minutes));
  assert.equal(t.wakes[3].enabled, false, "the webhook ships off: it needs one set up on the repository");
  assert.ok(t.wakes[2].prompt.includes("--review-requested=@me"));
  // Nothing older than a week is reviewed unasked: the sweep does not search further back, and the charter skips it.
  assert.ok(t.wakes[2].prompt.includes("--created='>=<date 7 days ago>"));
  assert.ok(t.job.includes("opened more than 7 days ago, unless my call names it"));
  // A colleague's Slack DM naming a PR is a review request even when GitHub does not list me; it is never answered in Slack.
  assert.ok(t.job.includes("Slack direct message naming that pull request") && t.job.includes("where GitHub does not list me as a reviewer"));
  assert.ok(t.wakes[1].prompt.includes("direct messages people sent me") && t.job.includes("Never answer that message in Slack"));
  // The steps live once, in its charter; every wake runs them.
  for (const part of ["running the `clash-pr-review` skill", "Depth: <depth>. Interactive: no.", "**Deep**", "you cannot tell", "Mark the pull request", "names that same commit", "Re-review:"]) assert.ok(t.job.includes(part), part);
  // A skill named inside the session's prompt may not run: the start request's own field carries it.
  assert.ok(!/Use the clash-pr-review skill/.test(t.job));
});

test("the editor's summary says when it wakes, what it runs and where answers go", () => {
  const t = (id) => k.KEEPER_TEMPLATES.find((x) => x.id === id);
  const rr = t("review-requests");
  assert.equal(
    k.keeperSentence({ name: rr.name, autonomy: "auto", report: "slack:@me", mayStart: true }, rr.wakes.map(k.wakeDraft), "Claude Code"),
    "Review requests wakes on a GitHub notification (review requested), when GitHub or Linear pings you on Slack, every 2 hours and when you call it, runs on Claude Code (Auto), and sends you its answers as a Slack DM; it may start sessions."
  );
  const rv = t("reviewer");
  assert.equal(
    k.keeperSentence({ name: rv.name, autonomy: "look", accepts: rv.accepts, skill: rv.skill }, [], "Claude Code"),
    "Reviewer on call wakes when you or a session call it (runs clash-pr-review), runs on Claude Code (Look only), and leaves its answers in its own session."
  );
  const off = { ...k.wakeDraft({ on: { kind: "every", minutes: 60 }, prompt: "x" }), enabled: false };
  assert.ok(!k.keeperSentence({ name: "X" }, [off], "OMP").includes("every hour"), "a wake that is off does not count");
});

test("templates run clash's skills where one does the job, and suggest the rest", () => {
  const t = (id) => k.KEEPER_TEMPLATES.find((x) => x.id === id);
  assert.equal(t("reviewer").skill, "clash-pr-review");
  for (const id of ["review-requests", "answer-threads"]) {
    assert.ok(t(id).job.includes("running the `clash-pr-review` skill"), id);
    assert.ok(t(id).mayStart, `${id} starts the sessions that run it`);
  }
  assert.ok(t("answer-threads").job.includes("Publish: respond-pr-comments"));
  const catalog = [
    { name: "clash-pr-review", source: "clash" },
    { name: "acme:jira-triage-bug", source: "plugin" },
    { name: "decision-log", source: "yours" },
  ];
  assert.deepEqual(k.skillChoices(catalog, "", t("triage").skillHints).suggested, ["acme:jira-triage-bug"]);
  // `\bci\b` is a word, not two letters: "decision" is no CI skill.
  assert.deepEqual(k.skillChoices(catalog, "", t("ci").skillHints).suggested, []);
  const view = k.skillChoices(catalog, "gone:skill", []);
  assert.ok(view.missing && view.groups.at(-1).skills[0].name === "gone:skill", "a skill the agent lacks stays, marked");
  assert.deepEqual(view.groups.map((g) => g.id), ["clash", "yours", "plugin", "missing"]);
  for (const tpl of k.KEEPER_TEMPLATES) for (const h of tpl.skillHints || []) assert.doesNotThrow(() => new RegExp(h), `${tpl.id}: ${h}`);
});

test("a wake's skill is stored bare and validated like the backend's", () => {
  assert.deepEqual(k.cleanSkill(" /acme:triage "), { skill: "acme:triage" });
  assert.deepEqual(k.cleanSkill(""), { skill: "" });
  assert.ok(k.cleanSkill("rm -rf /").error);
  const d = { ...k.wakeDraft({ on: { kind: "every", minutes: 30 }, prompt: "" }), skill: "clash-pr-review" };
  assert.equal(k.wakeFromDraft(d).wake.skill, "clash-pr-review", "a skill alone is enough for a scheduled wake");
  assert.ok(k.wakeFromDraft({ ...d, skill: "" }).error, "neither a prompt nor a skill is not");
});

// ── Runs: what a keeper is doing, and how its last run went ──
const NOW = Date.parse("2026-12-04T20:00:00Z");
const step = (at, doing, done, what, extra = {}) => ({ at, kind: "tool", doing, done, what, detail: "", failed: false, ...extra });
const finished = {
  callId: "c2",
  startedAt: NOW - 300000,
  endedAt: NOW - 279000,
  prompt: "[clash keeper call · schedule · Fri 20:55] You are Review requests…",
  steps: [step(NOW - 297000, "Reading", "Read", "charter.md"), step(NOW - 290000, "Running", "Ran", "`gh search prs`", { failed: true })],
  skipped: 0,
  end: "finished",
  error: "",
  answer: "First sweep: 83 open PRs.\nNothing started.",
  todos: [],
  files: ["notebook.md"],
  started: [],
  tools: 2,
};
const failed = { ...finished, callId: "c1", startedAt: NOW - 2100000, endedAt: NOW - 2100000, steps: [], end: "failed", error: "You've hit your 5-hour limit · resets 9pm", answer: "" };
const working = {
  ...finished,
  callId: "c3",
  startedAt: NOW - 125000,
  endedAt: NOW - 1000,
  end: "working",
  answer: "",
  steps: [step(NOW - 120000, "Reading", "Read", "charter.md"), step(NOW - 2000, "Running", "Ran", "`cargo test`")],
  todos: [{ text: "Sweep", state: "done" }, { text: "Start reviews", state: "in-progress" }],
};
const calls = [
  { id: "c3", state: "sent", source: "you", reason: "", text: "Review api#12" },
  { id: "c2", state: "sent", source: "schedule", reason: "every 30 min", text: "Run the sweep in your charter." },
  { id: "c1", state: "sent", source: "schedule", reason: "every 30 min", text: "Run the sweep in your charter." },
];
const withRuns = (runs) => ({ ...view({}, calls), runs });

test("an awake keeper whose run ended says finished, failed or stopped — never just idle", () => {
  assert.equal(k.keeperState(withRuns([failed, finished]), row("Waiting"), true).id, "finished");
  assert.equal(k.keeperState(withRuns([finished, failed]), row("Waiting"), true).id, "failed");
  assert.equal(k.keeperState(withRuns([{ ...finished, end: "stopped" }]), row("Waiting"), true).id, "stopped");
  assert.equal(k.keeperState(withRuns([working]), row("Waiting"), true).id, "working", "a silent turn is still working");
  assert.equal(k.keeperState(withRuns([]), row("Waiting"), true).id, "idle", "no run yet: idle");
  assert.equal(k.keeperState(withRuns([working]), row("Prompting"), true).id, "blocked", "a prompt waiting on you wins");
  assert.equal(k.keeperOrb({ id: "failed" }), "orb-failed");
  assert.equal(k.keeperOrb({ id: "finished" }), "orb-idle");
});

test("a run reads as what woke it, what it does now or how it ended", () => {
  const w = k.keeperRunView(working, row("Thinking"), calls, NOW);
  assert.equal(w.status, "working");
  assert.equal(w.line, "Running `cargo test`");
  assert.equal(w.when, "for 2 min");
  assert.equal(w.woke, "you");
  assert.equal(w.asked, "Review api#12");
  assert.equal(w.plan, "1 of 2 done");
  assert.deepEqual(w.steps.map((s) => [s.text, s.current, s.offset]), [["Read charter.md", false, "+5 s"], ["Running `cargo test`", true, "+2 min"]]);
  assert.equal(k.keeperRunView(working, row("Thinking", false), calls, NOW).status, "stopped", "its session is gone");
  const f = k.keeperRunView(finished, row("Waiting"), calls, NOW);
  assert.equal(f.line, "First sweep: 83 open PRs.");
  assert.equal(f.when, "4 min ago · took 21 s");
  assert.equal(f.woke, "every 30 min");
  assert.equal(f.answer, finished.answer);
  assert.ok(f.steps[1].failed);
  const x = k.keeperRunView(failed, row("Waiting"), calls, NOW);
  assert.equal(x.line, failed.error);
  assert.match(x.hint, /limit resets/);
  assert.equal(x.answer, "");
  assert.equal(k.keeperRunView({ ...finished, answer: "## Triaged **3** issues\n- a" }, row("Waiting"), calls, NOW).line, "Triaged 3 issues");
  const typed = k.keeperRunView({ ...finished, callId: "", prompt: "status?\nmore" }, row("Waiting"), calls, NOW);
  assert.deepEqual([typed.woke, typed.asked], ["you, in its terminal", "status?"]);
  const { runDuration } = require("../dist/status-info.js");
  assert.deepEqual([runDuration(59000), runDuration(125000), runDuration(7500000)], ["59 s", "2 min", "2 h 5 min"]);
});

test("a run's line ending in a colon carries what it introduces — plain_line in activity.rs", () => {
  const line = (answer) => k.keeperRunView({ ...finished, answer }, row("Waiting"), calls, NOW).line;
  assert.equal(line("Triaged **3** new issues:\n- a"), "Triaged 3 new issues: a");
  assert.equal(line("Found:\n\n- a\n- **b**\n1. c\n- d"), "Found: a; b; c");
  assert.equal(line("Nothing new:"), "Nothing new:");
  const rs = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "activity.rs"), "utf8");
  assert.ok(rs.includes('("Found:\\n\\n- a\\n- **b**\\n1. c\\n- d", "Found: a; b; c")'), "the Rust test pins the same case");
});

test("the overview puts keepers waiting for you first and counts them", () => {
  const settings = { enabled: true, dailyCalls: 24 };
  const mk = (id, name, runs, extra = {}) => ({ ...view({ id, name, ...extra }, calls), runs, callsToday: 1 });
  const rows = [row("Waiting"), { ...row("Thinking"), id: "s2", keeper: "b" }, { ...row("Waiting"), id: "s3", keeper: "c" }];
  const views = [mk("ci", "Zed", [finished]), mk("b", "Beta", [working]), mk("c", "Alpha", [failed])];
  const o = k.keepersOverview(views, rows, settings, NOW);
  assert.deepEqual(o.tiles.map((t) => t.card.name), ["Alpha", "Beta", "Zed"], "failed first, then working, then finished");
  const fig = Object.fromEntries(o.stats.map((s) => [s.id, [s.value, s.label]]));
  assert.deepEqual(fig.keepers, ["3", "keepers"]);
  assert.deepEqual(fig.working, ["1", "working now"]);
  assert.deepEqual(fig.needs, ["1", "needs you"]);
  assert.deepEqual(fig.next, ["—", "no wake scheduled"]);
  assert.deepEqual(fig.calls, ["3", "calls today"]);
  const timed = { ...mk("t", "Timed", [], { wakes: [{ id: "w1", on: { kind: "daily", at: "09:00" } }] }), nextAt: { w1: NOW + 30 * 60000 } };
  assert.deepEqual(k.keepersOverview([timed], [], settings, NOW).stats.find((s) => s.id === "next").label, "next wake · Timed");
});

test("the overview groups keepers by whose move it is and weighs the two sides", () => {
  const settings = { enabled: true, dailyCalls: 24 };
  const mk = (id, name, runs) => ({ ...view({ id, name }, calls), runs, callsToday: 1 });
  const rows = [row("Waiting"), { ...row("Thinking"), id: "s2", keeper: "b" }, { ...row("Waiting"), id: "s3", keeper: "c" }];
  const o = k.keepersOverview([mk("ci", "Zed", [finished]), mk("b", "Beta", [working]), mk("c", "Alpha", [failed])], rows, settings, NOW);
  assert.deepEqual(
    o.sections.map((s) => [s.move, s.label, s.tiles.map((t) => t.card.name)]),
    [
      ["you", "YOUR MOVE", ["Alpha"]],
      ["them", "THEIR MOVE", ["Beta"]],
      ["rest", "AT REST", ["Zed"]],
    ]
  );
  assert.equal(o.balance.you, 1);
  assert.equal(o.balance.them, 1);
  assert.equal(o.balance.oldest, failed.endedAt, "a failed run waits since it ended");
  const blocked = { state: { id: "blocked" }, needs: [], rowId: "s9", run: null };
  assert.equal(k.keeperMoveOf(blocked), "you");
  assert.equal(k.keeperWaitSince(blocked, [{ id: "s9", last_modified: "2026-09-01 10:00" }]), new Date(2026, 8, 1, 10, 0).getTime());
  assert.equal(k.keeperMoveOf({ state: { id: "finished" }, needs: [{}] }), "you", "results that need you are yours");
  assert.equal(k.keeperMoveOf({ state: { id: "due" }, needs: [] }), "them");
  assert.equal(k.keeperMoveOf({ state: { id: "asleep" }, needs: [] }), "rest");
});

test("a keeper's page says whose move it is and since when", () => {
  const settings = { enabled: true, dailyCalls: 24 };
  const v = { ...view({ id: "c", name: "C" }, calls), runs: [failed] };
  const card = k.keeperCard(v, [{ ...row("Waiting"), keeper: "c" }], settings, NOW);
  const you = k.keeperMoveLine(v, card, [], NOW);
  assert.equal(you.move, "you");
  assert.equal(you.label, "Your move");
  assert.match(you.detail, /^waits /);
  const asleep = k.keeperCard({ ...view({ id: "z", name: "Z" }, []), runs: [] }, [], settings, NOW);
  assert.deepEqual(k.keeperMoveLine({ ...view({ id: "z", name: "Z" }, []), runs: [] }, asleep, [], NOW), {
    move: "rest",
    label: "At rest",
    detail: asleep.wakes.some((w) => w.enabled) ? "waits for a signal" : "only when called",
  });
});

test("a tile shows three wakes and counts the rest; disabled ones are left out", () => {
  const card = { wakes: ["a", "b", "c", "d", "e"].map((text, i) => ({ text, kind: i ? "every" : "daily", enabled: i !== 1 })) };
  const w = k.keeperTileWakes(card);
  assert.deepEqual(w.chips.map((c) => c.text), ["a", "c", "d"]);
  assert.equal(w.chips[0].glyph, "⏰");
  assert.equal(w.more, 1);
});

test("recent calls run across keepers, newest first, with how each run went", () => {
  const at = (c, t) => ({ ...c, sentAt: t });
  const a = { ...view({ id: "a", name: "A" }, [at(calls[1], NOW - 300000)]), runs: [finished] };
  const b = { ...view({ id: "b", name: "B" }, [at(calls[2], NOW - 2100000), at({ id: "c9", state: "pending", source: "you", text: "later" }, NOW - 1000)]), runs: [failed] };
  const r = k.keepersRecent([a, b], [], NOW);
  assert.deepEqual(r.map((x) => [x.name, x.state]), [["B", "pending"], ["A", "finished"], ["B", "failed"]]);
  assert.equal(r[1].line, "First sweep: 83 open PRs.");
  assert.equal(r[2].line, failed.error);
  assert.equal(k.keepersRecent([a, b], [], NOW, 1).length, 1);
});

test("the sidebar says what a keeper is doing, or how its last run went", () => {
  const settings = { enabled: true, dailyCalls: 24 };
  const line = (runs, r) => k.keeperSidebarLine(withRuns(runs), [r], settings, NOW).sub;
  assert.equal(line([working], row("Thinking")), "Running `cargo test`");
  assert.equal(line([finished], row("Waiting")), "finished 4 min ago");
  assert.equal(line([failed], row("Waiting")), `failed: ${failed.error}`);
  assert.equal(line([finished], row("Waiting", false)), "last run finished 4 min ago");
});

// ── What a run did ──────────────────────────────────────────────────
const NOW_R = 1_800_000_000_000;
const result = (over) => ({ kind: "pr", ref: "o/r#1", url: "https://github.com/o/r/pull/1", title: "T", did: "reviewed", outcome: "ok", summary: "", session: "", sessionId: "", sessionLine: "", links: [], ...over });
const outcome = (over) => ({ callId: "c1", startedAt: NOW_R - 60000, at: NOW_R - 30000, status: "finished", woke: "you", summary: "", results: [], reported: true, line: "", attention: 0, failed: 0, working: 0, ...over });
const resultsView = (outcomes, extra = {}) => ({ keeper: { id: "rr", name: "Review requests", wakes: [] }, calls: [], runs: [], started: [], ...extra, outcomes });

test("a result is shown as text: an unknown outcome reads ok, and only http(s) addresses are links", () => {
  const r = k.resultView(result({ outcome: "<b>", url: "javascript:alert(1)", links: [{ label: "x", url: "file:///etc/passwd" }, { label: "CI", url: "https://ci/1" }] }));
  assert.equal(r.outcome, "ok");
  assert.equal(r.url, "");
  assert.deepEqual(r.links.map((l) => l.label), ["CI"]);
  assert.equal(k.resultView(result({ outcome: "failed" })).badge, "failed");
});

test("what needs you is each thing's newest word, for a day", () => {
  const v = resultsView([
    outcome({ at: NOW_R - 1000, results: [result({ ref: "o/r#1", outcome: "ok" }), result({ ref: "o/r#2", outcome: "attention" })] }),
    outcome({ callId: "c0", at: NOW_R - 5000, results: [result({ ref: "o/r#1", outcome: "failed" }), result({ ref: "o/r#3", outcome: "failed" })] }),
    outcome({ callId: "old", at: NOW_R - 25 * 3600000, results: [result({ ref: "o/r#4", outcome: "failed" })] }),
  ]);
  assert.deepEqual(k.keeperNeeds(v, NOW_R).map((r) => r.ref), ["o/r#2", "o/r#3"], "#1 was reviewed since; #4 is a day old");
  assert.deepEqual(k.keeperNeeds(resultsView(undefined), NOW_R), [], "a view from an older clash has no outcomes");
  assert.equal(k.withoutNeeds("reviewed 3 PRs · 1 needs you · 1 in progress"), "reviewed 3 PRs · 1 in progress");
});

test("the calls feed pairs each call with its results; Needs you keeps only those", () => {
  const call = (id) => ({ id, state: "sent", source: "you", text: "go", at: NOW_R - 61000, sentAt: NOW_R - 60000 });
  const run = (callId) => ({ callId, startedAt: NOW_R - 60000, endedAt: NOW_R - 30000, prompt: "[clash keeper call · you] go", steps: [], skipped: 0, end: "finished", error: "", answer: "", todos: [], files: [], started: [], tools: 0 });
  const v = resultsView(
    [
      outcome({ callId: "c1", line: "reviewed 2 PRs · 1 needs you", results: [result({}), result({ ref: "o/r#2", outcome: "attention" })] }),
      outcome({ callId: "gone", startedAt: 0, line: "Nothing new.", results: [] }),
    ],
    { calls: [call("c1"), call("gone"), call("bare")], runs: [run("c1")] }
  );
  const all = k.keeperFeedView(v, null, NOW_R, "all");
  assert.deepEqual(all.counts, { all: 3, needs: 1 });
  assert.equal(all.rows[0].run.line, "reviewed 2 PRs · 1 needs you", "a finished run reads as what it did");
  assert.equal(all.rows[0].results.length, 2);
  assert.equal(all.rows[1].run, null);
  assert.equal(all.rows[1].line, "Nothing new.", "a report outlives its transcript");
  assert.equal(all.rows[2].line, "");
  const needs = k.keeperFeedView(v, null, NOW_R, "needs");
  assert.deepEqual(needs.rows.map((r) => [r.id, r.results.map((x) => x.ref)]), [["c1", ["o/r#2"]]]);
  assert.equal(k.keeperFeedView(resultsView([], { calls: [call("a")] }), null, NOW_R, "needs").filter, "all", "nothing needs you: the filter falls back");
});

test("a started session says what it was started for; the inbox gets one row per keeper", () => {
  const v = resultsView([
    outcome({ results: [result({ ref: "o/r#2", did: "started a review of", outcome: "attention", session: "Review r#2", sessionId: "s2", sessionLine: "waiting for your answer" }), result({ ref: "o/r#3", did: "tried", outcome: "failed", summary: "no checkout" })] }),
  ]);
  assert.equal(k.keeperStartedFor(v).s2.ref, "o/r#2");
  const rows = k.keeperInboxRows([v, resultsView([outcome({ results: [result({})] })])], NOW_R);
  assert.equal(rows.length, 1, "a keeper whose results are all fine has no row");
  assert.deepEqual(rows[0].items.map((i) => [i.text, i.failed, i.sessionId, i.about]), [
    ["started a review of o/r#2 — waiting for your answer", false, "s2", "o/r#2"],
    ["tried o/r#3 — no checkout", true, "", "o/r#3"],
  ]);
});

test("the sidebar line and the tile say what the last run did and how many need you", () => {
  const run = { callId: "c1", startedAt: NOW_R - 60000, endedAt: NOW_R - 30000, prompt: "[clash keeper call · you] go", steps: [], skipped: 0, end: "finished", error: "", answer: "", todos: [], files: [], started: [], tools: 0 };
  const v = resultsView([outcome({ line: "reviewed 2 PRs · 1 needs you", results: [result({}), result({ ref: "o/r#2", outcome: "attention" })] })], {
    keeper: { id: "rr", name: "Review requests", wakes: [], sessionId: "s" },
    calls: [{ id: "c1", state: "sent", source: "you", text: "go", at: NOW_R - 61000, sentAt: NOW_R - 60000 }],
    runs: [run],
  });
  const sessions = [{ id: "s", keeper: "rr", status: "Waiting", is_running: true }];
  const settings = { enabled: true, dailyCalls: 24 };
  assert.equal(k.keeperCard(v, sessions, settings, NOW_R).needs.length, 1);
  const line = k.keeperSidebarLine(v, sessions, settings, NOW_R);
  assert.ok(line.sub.startsWith("reviewed 2 PRs · 1 needs you"), line.sub);
  assert.equal(line.needs, 1);
});

test("keepers whose job is to post on a PR post it themselves", () => {
  const t = (id) => k.KEEPER_TEMPLATES.find((x) => x.id === id);
  for (const id of ["review-requests", "answer-threads"]) {
    assert.equal(t(id).mayReview, true, `${id} posts without waiting for you`);
    assert.equal(t(id).autonomy, "auto", `${id} never stops at a tool`);
    assert.ok(t(id).job.includes("Interactive: no"), id);
  }
  const answer = t("answer-threads").job;
  assert.ok(!/until I confirm/.test(answer), "answers go on the PR, not into a draft");
  assert.ok(/answers every thread in place/.test(answer));
  // Depth: judged from what the change does, deep when it cannot tell.
  assert.ok(/you cannot tell/.test(t("review-requests").job));
  // Every other template posts no review.
  for (const x of k.KEEPER_TEMPLATES.filter((x) => !["review-requests", "answer-threads"].includes(x.id))) assert.ok(!x.mayReview, x.id);
  const rr = t("review-requests");
  assert.ok(
    k.keeperSentence({ name: rr.name, autonomy: "auto", mayStart: true, mayReview: true }, rr.wakes.map(k.wakeDraft), "Claude Code").endsWith(
      "it may start sessions and posts pull-request reviews itself."
    )
  );
  assert.ok(
    k.keeperSentence({ name: rr.name, autonomy: "auto", mayStart: true, startTeam: "review-panel" }, [], "Claude Code").endsWith(
      "it may start sessions as the review-panel team."
    )
  );
  assert.ok(
    k.keeperSentence({ name: rr.name, autonomy: "auto", mayStart: true, startTeam: "auto" }, [], "Claude Code").endsWith(
      "it may start sessions, alone or as a team it picks per job."
    )
  );
  const out = k.keeperWiring({ keeper: { mayReview: true } }).outputs.find((o) => o.id === "review");
  assert.equal(out.on, true);
  assert.equal(k.keeperWiring({ keeper: {} }).outputs.find((o) => o.id === "review").on, false);
});

test("a Slack wake can read what the GitHub, Linear and Jira apps send you", () => {
  const d = k.wakeDraft({ on: { kind: "slack", channels: [], from: [], apps: ["linear", "github"], every: 30 } });
  assert.deepEqual(d.apps, ["linear", "github"]);
  assert.equal(k.draftWords(d), "when GitHub or Linear pings you on Slack");
  assert.equal(k.draftWords({ ...d, channels: "ops" }), "when GitHub or Linear pings you on Slack or when asked on Slack");
  const out = k.wakeFromDraft({ ...d, apps: ["linear", "nope", "github"] });
  assert.deepEqual(out.wake.on, { kind: "slack", channels: [], from: [], every: 30, apps: ["github", "linear"] });
  assert.deepEqual(k.wakeFromDraft({ ...d, apps: [], channels: "ops" }).wake.on, { kind: "slack", channels: ["ops"], from: [], every: 30 }, "no apps, no field");
  assert.ok(k.wakeFromDraft({ ...d, apps: [] }).error, "neither an app nor a channel");
  assert.deepEqual(k.wakeDraft({ on: { kind: "every", minutes: 30 } }).apps, []);
});

test("Slack apps match the Rust side", () => {
  const src = fs.readFileSync(path.join(__dirname, "../../src/application/keeper.rs"), "utf8");
  const at = src.indexOf("pub const SLACK_APPS");
  const block = src.slice(at, src.indexOf("];", at));
  const rust = [...block.matchAll(/\("([a-z]+)", "([^"]+)"\)/g)].map((m) => [m[1], m[2]]);
  assert.deepEqual(k.KEEPER_SLACK_APPS.map((a) => [a.id, a.label]), rust);
});

test("presets listen on their own: GitHub notifications and the apps on Slack, never an installed webhook", () => {
  const t = (id) => k.KEEPER_TEMPLATES.find((x) => x.id === id);
  const kinds = (id) => t(id).wakes.filter((w) => w.enabled !== false).map((w) => w.on.kind);
  for (const id of ["review-requests", "answer-threads", "asked-of-me"]) {
    assert.ok(kinds(id).includes("github-notifications"), id);
    assert.ok(kinds(id).includes("slack"), id);
  }
  assert.ok(kinds("triage").includes("slack"));
  assert.ok(kinds("ci").includes("github-notifications"));
  for (const tpl of k.KEEPER_TEMPLATES)
    for (const w of tpl.wakes) {
      if (w.on.kind === "webhook") assert.equal(w.enabled, false, `${tpl.id}'s webhook ships off`);
      if (w.on.kind === "github") continue; // its repositories are yours to name
      const out = k.wakeFromDraft(k.wakeDraft(w));
      assert.ok(out.wake, `${tpl.id}: ${out.error}`);
      assert.equal(out.wake.enabled, w.enabled !== false);
    }
  // Nobody watches a wake: below Auto a preset would stop at its first command. Its charter is the limit.
  for (const x of k.KEEPER_TEMPLATES.filter((x) => x.id !== "blank")) assert.equal(x.autonomy, "auto", x.id);
  assert.ok(t("asked-of-me").job.includes("Post nothing anywhere"));
});

test("presets stay easy to read: steps once in the charter, one short line per wake", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/keeper.rs"), "utf8");
  const max = Number(/pub const MAX_JOB_CHARS: usize = (\d+);/.exec(rust)[1]);
  const ids = new Set();
  for (const t of k.KEEPER_TEMPLATES) {
    assert.ok(!ids.has(t.id), `${t.id} once`);
    ids.add(t.id);
    assert.ok(t.detail.length <= 260, `${t.id}'s card is short`);
    if (!t.job) continue;
    assert.ok(t.job.length <= max, `${t.id}'s steps fit`);
    assert.ok(/^1\. /m.test(t.job), `${t.id}'s steps are numbered`);
    assert.ok(!/outbox\/start|\{"cwd"/.test(t.job), `${t.id} leaves the start file's shape to the call`);
    for (const w of t.wakes) assert.ok(w.prompt.length <= 120, `${t.id}: a wake says what happened, in one line: ${w.prompt}`);
  }
  // Two presets doing one job were folded together.
  for (const gone of ["flaky", "stale-threads"]) assert.ok(!ids.has(gone), gone);
});

test("every preset says what it is for, how it works, what it remembers and what it reports", () => {
  for (const t of k.KEEPER_TEMPLATES.filter((x) => x.id !== "blank")) {
    assert.ok(t.about && t.about.length <= 140, `${t.id} says what it is for in one line`);
    // One shape for every preset: when it acts, its steps, what it reports.
    assert.deepEqual((t.job.match(/^### .+$/gm) || []).filter((h) => h !== "### Skip when"), ["### When", "### Steps", "### Report"], `${t.id} has the fixed shape`);
    assert.ok(/^1\. /m.test(t.job), `${t.id} has steps`);
    // What it handled is a mark, never a list in the notebook; the exempt ones answer one thing, or keep only knowledge.
    assert.ok(/\b[Mm]ark/.test(t.job) || ["handback", "pr-helper", "disk", "unsticker"].includes(t.id), `${t.id} remembers what it did`);
    assert.ok(!/notebook/.test(t.job) || ["ci", "unsticker"].includes(t.id), `${t.id} keeps no list in its notebook`);
    for (const w of t.wakes) assert.ok(!/^\d+\./m.test(w.prompt), `${t.id}: steps live in the charter, not in a wake`);
  }
  const t = (id) => k.KEEPER_TEMPLATES.find((x) => x.id === id);
  // Look-only presets say what they leave alone.
  for (const [id, words] of [["my-prs", "no merge"], ["deps", "Merge nothing"], ["shipped", "no release"], ["weekly", "posted nowhere"], ["handback", "The decision is mine"], ["pr-helper", "change nothing"], ["ci", "Push nothing"]])
    assert.ok(t(id).job.includes(words), `${id}: ${words}`);
  // The on-call reviewer posts nothing: its findings go back to the caller.
  assert.ok(t("reviewer").job.includes("Publish: local. Interactive: no."));
  // The unsticker speaks only when it knows, and learns.
  for (const part of ["stay quiet", "Known fixes", "It needs me"]) assert.ok(t("unsticker").job.includes(part), part);
});

test("a preset has the rights its steps use, and no other", () => {
  const t = (id) => k.KEEPER_TEMPLATES.find((x) => x.id === id);
  const having = (f) => k.KEEPER_TEMPLATES.filter(f).map((x) => x.id).sort();
  assert.deepEqual(having((x) => x.mayStart), ["answer-threads", "ci", "review-requests"]);
  assert.deepEqual(having((x) => (x.accepts || []).length), ["ci", "disk", "reviewer", "triage", "unsticker"]);
  assert.deepEqual(having((x) => x.tell), ["unsticker"]);
  assert.deepEqual(having((x) => x.propose), ["triage"]);
  assert.deepEqual(having((x) => x.mayClean), ["disk"]);
  for (const x of k.KEEPER_TEMPLATES) {
    if (x.mayStart) assert.ok(k.STARTS_PRESETS.includes(x.parallelStarts), x.id);
    // A preset others may call says what a call gets.
    if ((x.accepts || []).length) assert.ok(/caller|call me/.test(x.job), `${x.id} says what a caller gets`);
    // A team is started only where the steps ask for one, and only by a preset that may start sessions.
    if (/team preset/.test(x.job || "")) assert.ok(x.mayStart && /when my calls list a team preset/.test(x.job), x.id);
  }
  assert.ok(t("review-requests").job.includes("`team`: its id, no `skill`"));
  assert.ok(t("ci").job.includes("push nothing"), "the debugging team reports, it does not push");
  // Review threads are read where they live; `gh pr view --comments` does not list them.
  for (const id of ["my-prs", "answer-threads"]) assert.ok(t(id).job.includes("pulls/<number>/comments --paginate"), id);
  // Every command the steps name runs unasked: the allow rules in keeper.rs cover it.
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/keeper.rs"), "utf8");
  for (const cmd of ["git log", "git diff", "git show", "git fetch", "git tag --contains", "gh release list", "gh search", "compare/* --jq .status", "pulls/*/comments --paginate", "clean -fdX -- node_modules"])
    assert.ok(rust.includes(`"${cmd}`) || rust.includes(cmd + ')"'), cmd);
  assert.ok(!/\brm -/.test(t("disk").job) && t("disk").job.includes("Never `rm`"));
});

test("standing rules: the editor's lines, what it proposed, and the notebook's size", () => {
  const K = require("../dist/keepers.js");
  assert.deepEqual(K.rulesFromText(" - Never review a draft. \n\n* Skip   bots\nNever review a draft."), ["Never review a draft.", "Skip bots"]);
  assert.deepEqual(K.rulesFromText(""), []);
  // A peer's list is read as untrusted: only whole proposals are kept.
  const v = { keeper: { id: "rr", name: "Review requests" }, ruleProposals: [{ id: "r1", text: "Skip bots", why: "asked", at: 1000 }, { id: 3, text: "x" }, { id: "r2", text: " " }, null] };
  const list = K.ruleProposals(v, 61000);
  assert.equal(list.length, 1);
  assert.equal(list[0].why, "asked");
  // It waits in the inbox as a row of its own kind.
  const rows = K.keeperInboxRows([v], 61000);
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0].items.map((i) => [i.text, i.rule]), [["proposes a rule: Skip bots", true]]);
  const A = require("../dist/attention.js");
  const row = A.attentionRows({ keepers: rows }).find((r) => r.kind === "keeper");
  assert.equal(row.rules, true);
  assert.equal(row.status, "proposal");
  assert.equal(K.notebookFacts({}).size, "empty");
  assert.deepEqual([K.notebookFacts({ notebookBytes: 500, marks: 1 }).size, K.notebookFacts({ marks: 1 }).marks], ["under 1 KB of 16", "1 mark"]);
  const big = K.notebookFacts({ notebookBytes: 176 * 1024, marks: 310 });
  assert.deepEqual([big.size, big.over, big.marks], ["176 KB of 16", true, "310 marks"]);
  assert.equal(K.notebookFacts({ notebookBytes: 16 * 1024 }).over, false);
  // The budget is the backend's.
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/keeper.rs"), "utf8");
  assert.ok(rust.includes("pub const NOTEBOOK_BUDGET: u64 = 16 * 1024;"));
});

test("a list is shown a page at a time, and says what to fetch", () => {
  const K = require("../dist/keepers.js");
  assert.deepEqual(K.pageWindow(132, 40, 0, 20), { page: 0, pages: 7, size: 20, from: 0, to: 20, total: 132, need: 0, label: "1–20 of 132" });
  const third = K.pageWindow(132, 40, 2, 20);
  assert.equal(third.label, "41–60 of 132");
  assert.equal(third.need, 20);
  // Past the end is the last page; one page has no label to page with.
  assert.equal(K.pageWindow(132, 132, 99, 20).label, "121–132 of 132");
  assert.equal(K.pageWindow(0, 0, 3, 20).page, 0);
  assert.equal(K.pageWindow(7, 7, 0, 20).pages, 1);
});

test("older calls paged in stay behind the latest ones, with no hole", () => {
  const K = require("../dist/keepers.js");
  const call = (n) => ({ id: `c${n}`, state: "sent" });
  const view = { calls: [call(5), call(4)], runs: [{ startedAt: 50, callId: "c5" }, { startedAt: 30, callId: "" }], outcomes: [] };
  const page = { calls: [call(3), call(2)], runs: [{ startedAt: 30, callId: "c3" }, { startedAt: 50, callId: "" }], outcomes: [{ callId: "c3", startedAt: 30, line: "did it" }] };
  const hist = K.addHistory(null, view, page);
  assert.deepEqual(hist.calls.map((c) => c.id), ["c5", "c4", "c3", "c2"]);
  // A newer call arrives and c4 leaves the latest window: it is still listed.
  const later = { calls: [call(6), call(5)], runs: view.runs, outcomes: [] };
  const merged = K.withHistory(later, hist);
  assert.deepEqual(merged.calls.map((c) => c.id), ["c6", "c5", "c4", "c3", "c2"]);
  assert.equal(merged.runs.find((r) => r.startedAt === 30).callId, "c3", "the paged run knows its call");
  assert.equal(merged.runs.length, 2);
  assert.equal(merged.outcomes[0].line, "did it");
  assert.equal(K.withHistory(later, null), later);
});

test("a started session is linked to the call whose run started it", () => {
  const K = require("../dist/keepers.js");
  const view = {
    keeper: { id: "k" },
    calls: [{ id: "c2", state: "sent", source: "schedule", reason: "sweep" }, { id: "c1", state: "sent", source: "manual", text: "review 7" }],
    runs: [{ callId: "c1", startedAt: 10, started: ["Review r#7"], steps: [] }],
    outcomes: [],
    started: [{ sid: "s1", name: "Review r#7", at: 11 }, { sid: "s2", name: "Other", at: 12, call: "c2" }, { sid: "s3", name: "Lost", at: 13, call: "gone" }],
  };
  assert.equal(K.startedCall(view, view.started[0], 0).id, "c1", "matched by the run's started names");
  assert.equal(K.startedCall(view, view.started[0], 0).hasRun, true);
  const recorded = K.startedCall(view, view.started[1], 0);
  assert.equal(recorded.id, "c2");
  assert.equal(recorded.hasRun, false);
  assert.equal(K.startedCall(view, view.started[2], 0), null);
  const feed = K.keeperFeedView(view, null, 0, "all");
  assert.deepEqual(JSON.parse(JSON.stringify(feed.rows.map((r) => r.started.map((s) => s.sid)))), [["s2"], ["s1"]]);
});

test("the overview says when an idle keeper is stashed", () => {
  const K = require("../dist/keepers.js");
  assert.equal(K.keeperSleepWords({ sleepAfter: 20, stashWhenDone: true }), "stashed when its run is over");
  assert.equal(K.keeperSleepWords({ sleepAfter: 20, stashWhenDone: false }), "stashed after 20 min idle");
  assert.equal(K.keeperSleepWords({ sleepAfter: 0, stashWhenDone: true }), "never stashed");
});

test("a keeper's Default model names the model clash's settings give its agent", () => {
  const models = [{ value: "", label: "Default", detail: "the agent's own default model" }, { value: "opus", label: "opus" }];
  const set = k.keeperModelChoices({ models, defaultModel: " claude-opus-5-5 " });
  assert.equal(set[0].label, "Default (claude-opus-5-5)");
  assert.match(set[0].detail, /clash's model for this agent/);
  assert.deepEqual(set[1], models[1]);
  // Nothing configured: the agent's own default, as listed.
  assert.deepEqual(k.keeperModelChoices({ models, defaultModel: "" }), models);
  assert.deepEqual(k.keeperModelChoices(null), []);
});

test("clearing offers every waiting call, paused or not, and a run in progress", () => {
  const pending = [{ id: "c2", state: "pending" }, { id: "c1", state: "sent" }, { id: "c0", state: "pending" }];
  const paused = view({ paused: true }, pending);
  const asleep = k.keeperClearPlan(paused, null);
  assert.equal(asleep.waiting, 2);
  assert.equal(asleep.running, false);
  assert.deepEqual(asleep.choices.map((c) => c.value), ["waiting"]);
  assert.equal(asleep.message, "Clear CI watcher's 2 waiting calls?");
  const working = k.keeperClearPlan(paused, row("Thinking"));
  assert.deepEqual(working.choices.map((c) => [c.value, c.label]), [
    ["waiting", "Clear 2 waiting calls"],
    ["stop", "Clear them and stop its run"],
  ]);
  assert.match(working.detail, /stop key/);
  // A silent turn is still a run; at its prompt with nothing going, there is none.
  const silent = { ...view({}, []), runs: [{ end: "working" }] };
  assert.deepEqual(k.keeperClearPlan(silent, row("Waiting")).choices.map((c) => c.label), ["Stop its run"]);
  const done = { ...view({}, []), runs: [{ end: "finished" }] };
  assert.equal(k.keeperClearPlan(done, row("Waiting")).choices.length, 0);
  assert.equal(k.keeperClearPlan(done, row("Thinking", false)).choices.length, 0);
  // Calls older than the ones the view carries, and start requests waiting
  // for a slot, are waiting too.
  const deep = { ...done, callsWaiting: 57, startsWaiting: 3 };
  const plan = k.keeperClearPlan(deep, null);
  assert.deepEqual([plan.waiting, plan.starts], [60, 3]);
  assert.equal(plan.choices[0].label, "Clear 57 waiting calls and 3 start requests");
  assert.equal(k.keeperClearPlan({ ...done, startsWaiting: 1 }, null).message, "Clear CI watcher's 1 waiting start request?");
  // Results of earlier runs that still ask for you are waiting as well.
  const asking = { ...done, outcomes: [{ attention: 2, failed: 1 }, { attention: 0, failed: 0 }, { attention: 1 }] };
  const piled = k.keeperClearPlan(asking, null);
  assert.deepEqual([piled.waiting, piled.results, piled.calls], [4, 4, 0]);
  assert.equal(piled.choices[0].label, "Clear 4 results that need you");
  assert.match(piled.detail, /marked done/);
  assert.equal(k.keeperClearPlan({ ...asking, callsWaiting: 2, startsWaiting: 1 }, null).message, "Clear CI watcher's 2 waiting calls, 1 start request and 4 results that need you?");
  assert.equal(k.keeperWaitingWords(0, 0, 1), "1 result that needs you");
  assert.equal(k.keeperWaitingWords(1, 0, 1), "1 waiting call and 1 result that needs you");
  // Skipped calls nothing will deliver leave the feed with a clear.
  const skipped = k.keeperClearPlan({ ...done, callsSkipped: 50 }, null);
  assert.deepEqual([skipped.waiting, skipped.skipped], [50, 50]);
  assert.equal(skipped.choices[0].label, "Clear 50 skipped calls");
  assert.match(skipped.detail, /leave its feed/);
  assert.equal(k.keeperWaitingWords(2, 1, 4, 50), "2 waiting calls, 1 start request, 4 results that need you and 50 skipped calls");
});

test("the toast after clearing says what went", () => {
  assert.equal(k.keeperClearedLine({ cleared: 1, stopped: false }), "Cleared 1 waiting call");
  assert.equal(k.keeperClearedLine({ cleared: 3, stopped: true }), "Cleared 3 waiting calls and stopped its run");
  assert.equal(k.keeperClearedLine({ cleared: 0, stopped: true }), "Stopped its run");
  assert.equal(k.keeperClearedLine({ cleared: 0, stopped: false }), "Nothing was waiting");
  assert.equal(k.keeperClearedLine({ cleared: 2, starts: 1, stopped: false }), "Cleared 2 waiting calls and 1 start request");
  assert.equal(k.keeperClearedLine({ cleared: 0, starts: 4, stopped: true }), "Cleared 4 waiting start requests and stopped its run");
  assert.equal(k.keeperClearedLine({ cleared: 0, starts: 0, results: 5, stopped: false }), "Cleared 5 results that need you");
  assert.equal(k.keeperClearedLine({ cleared: 1, skipped: 50, stopped: false }), "Cleared 1 waiting call and 50 skipped calls");
});
