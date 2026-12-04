// node --test gui/tests/ — the Insights page's pure model (gui/dist/insights.js).
const { test } = require("node:test");
const assert = require("node:assert/strict");

const {
  INSIGHT_KINDS,
  evidenceLine,
  signalLabel,
  agoWords,
  untilWords,
  insightsStatusLine,
  insightsRunSession,
  insightsSessionAction,
  draftProblem,
  insightCard,
  insightsView,
  insightsNews,
  featureIssue,
  featureIssueText,
  featureIssueUrl,
  dayName,
  insightsKeeperView,
  instructionTarget,
  insightsAgentChoices,
  everyChoices,
  cleanDays,
} = require("../dist/insights.js");

const DAY = 86400000;
const NOW = Date.UTC(2026, 11, 4, 9, 30);
const REPO = "clash-org/clash";

const sug = (kind, extra = {}) => ({
  identity: `${kind}:k-${kind}`,
  key: `k-${kind}`,
  kind,
  title: `A ${kind}`,
  why: "because",
  evidence: { signal: "repeated:3", count: 7, days: 2, examples: ["prompt-one", "prompt-two"] },
  saves: "about 15 minutes a week",
  confidence: "high",
  ...extra,
});

const DRAFTS = {
  keeper: { keeper: { name: "", about: "", autonomy: "look", wakes: [{ on: { kind: "daily", at: "09:00", days: [1] }, prompt: "bump" }] } },
  workflow: { workflow: { title: "Fix flaky test", description: "it flakes" } },
  skill: { skill: { name: "dep-bump", description: "bump deps", body: "---\nname: dep-bump\n---\n# Bump" } },
  instruction: { instruction: { text: "Always run cargo fmt.", scope: "user" } },
  "clash-feature": { feature: { title: "Batch stash", problem: "stashing one by one", proposal: "a stash-all button" } },
};

test("every kind has a label, an action and one sentence saying what it does", () => {
  assert.deepEqual(
    INSIGHT_KINDS.map((k) => k.id),
    ["keeper", "workflow", "skill", "instruction", "clash-feature"]
  );
  for (const k of INSIGHT_KINDS) {
    assert.ok(k.label && k.action.endsWith("…") && k.does.endsWith("."), k.id);
    const card = insightCard(sug(k.id, DRAFTS[k.id]), { featureRepo: REPO });
    assert.equal(card.kindLabel, k.label);
    assert.equal(card.action.label, k.action);
    assert.equal(card.action.problem, null, `${k.id} drafts are usable`);
  }
});

test("evidence reads as counts and days", () => {
  assert.equal(evidenceLine({ count: 7, days: 2 }), "7 times on 2 days");
  assert.equal(evidenceLine({ count: 1, days: 1 }), "once on 1 day");
  assert.equal(evidenceLine({ count: 4 }), "4 times");
  assert.equal(evidenceLine({}), "");
  assert.equal(evidenceLine(null), "");
  assert.equal(signalLabel("restated:2"), "a rule you keep restating");
  assert.equal(signalLabel("nonsense:1"), "");
  const card = insightCard(sug("workflow", DRAFTS.workflow));
  assert.equal(card.evidence.line, "7 times on 2 days");
  assert.equal(card.evidence.about, "a request you repeat");
  assert.deepEqual(card.evidence.examples, ["prompt-one", "prompt-two"]);
});

test("relative times read the way people say them", () => {
  assert.equal(agoWords(NOW - 20 * 1000, NOW), "just now");
  assert.equal(agoWords(NOW - 5 * 60000, NOW), "5 min ago");
  assert.equal(agoWords(NOW - 3 * 3600000, NOW), "3 h ago");
  assert.equal(agoWords(NOW - DAY - 1000, NOW), "yesterday");
  assert.equal(agoWords(NOW - 3 * DAY, NOW), "3 days ago");
  assert.equal(untilWords(NOW + 4 * DAY, NOW), "in 4 days");
  assert.equal(untilWords(NOW + DAY, NOW), "tomorrow");
  assert.equal(untilWords(NOW + 3 * 3600000, NOW), "in 3 h");
  assert.equal(untilWords(NOW + 90 * 1000, NOW), "in 2 min");
  assert.equal(untilWords(NOW - 1000, NOW), "due now");
});

test("the status line covers off, running, failed, never run and the usual case", () => {
  const base = { enabled: true, running: null, lastRunAt: NOW - 3 * DAY, nextRunAt: NOW + 4 * DAY, lastError: null, runs: [] };
  assert.deepEqual(insightsStatusLine(base, NOW), { tone: "idle", text: "Last analysis 3 days ago · next in 4 days" });
  assert.deepEqual(insightsStatusLine({ ...base, nextRunAt: null }, NOW).text, "Last analysis 3 days ago · runs only when you ask");
  assert.equal(insightsStatusLine({ ...base, enabled: false }, NOW).tone, "off");
  assert.deepEqual(insightsStatusLine({ ...base, running: { runId: "r", sessionId: "s", startedAt: NOW - 120000 } }, NOW), {
    tone: "running",
    text: "Analyzing — started 2 min ago",
  });
  const failed = insightsStatusLine({ ...base, lastError: "the analyst wrote no suggestions.json" }, NOW);
  assert.equal(failed.tone, "failed");
  assert.equal(failed.text, "The last analysis failed (3 days ago): the analyst wrote no suggestions.json");
  assert.equal(insightsStatusLine({ ...base, lastRunAt: null, nextRunAt: null }, NOW).text, "No analysis yet · runs only when you ask");
  assert.equal(insightsStatusLine({ ...base, lastRunAt: null, nextRunAt: NOW + DAY }, NOW).text, "No analysis yet · the first runs tomorrow");
  assert.equal(insightsStatusLine(null, NOW).tone, "loading");
});

test("Open session names the run in flight, else the latest run's session", () => {
  assert.equal(insightsRunSession({ running: { sessionId: "live" }, runs: [{ sessionId: "old", startedAt: 1 }] }), "live");
  assert.equal(
    insightsRunSession({ running: null, runs: [{ sessionId: "a", startedAt: 1 }, { sessionId: "b", startedAt: 5 }, { startedAt: 9 }] }),
    "b"
  );
  assert.equal(insightsRunSession({ running: null, runs: [] }), null);
  assert.equal(insightsRunSession(null), null);
});

test("Open session attaches or reopens, and never starts a second analyst", () => {
  const run = { running: { sessionId: "a" }, runs: [] };
  const done = { running: null, runs: [{ sessionId: "a", startedAt: 1 }] };
  const row = (is_running, source) => [{ id: "a", is_running, source }];
  assert.equal(insightsSessionAction(run, row(true, "Daemon")).kind, "attach", "this window runs it");
  assert.equal(insightsSessionAction(run, row(true, "Wild")).kind, "elsewhere", "a terminal runs it");
  assert.equal(insightsSessionAction(run, row(false, "Unknown")).kind, "elsewhere", "in flight, not running here");
  assert.equal(insightsSessionAction(run, []).kind, "elsewhere", "in flight, not listed yet, another process");
  const here = { running: { sessionId: "a", here: true }, runs: [] };
  assert.equal(insightsSessionAction(here, []).kind, "attach", "this process runs it, not listed yet (an automatic run too)");
  assert.equal(insightsSessionAction(done, row(false, "Unknown")).kind, "resume", "a finished run is discussed");
  assert.equal(insightsSessionAction(done, row(true, "Wild")).kind, "elsewhere");
  assert.equal(insightsSessionAction(done, []).kind, "none", "gone: nothing to open");
  assert.equal(insightsSessionAction(null, []).kind, "none");
});

test("a draft is checked before its action is offered", () => {
  assert.match(draftProblem({ kind: "poem" }), /does not know/);
  assert.match(draftProblem(sug("keeper")), /missing/);
  assert.match(draftProblem(sug("keeper", { keeper: { wakes: "daily" } })), /wakes/);
  assert.match(draftProblem(sug("workflow", { title: "", workflow: { title: " " } })), /no title/);
  assert.equal(draftProblem(sug("workflow", { workflow: { title: "" } })), null, "the suggestion's title stands in");
  assert.match(draftProblem(sug("skill", { skill: { name: "Bad Name", body: "x" } })), /usable name/);
  assert.match(draftProblem(sug("skill", { skill: { name: "ok", body: "" } })), /SKILL\.md/);
  assert.match(draftProblem(sug("instruction", { instruction: { text: "x", scope: "project" } })), /project/);
  assert.match(draftProblem(sug("instruction", { instruction: { text: "" } })), /empty/);
  assert.match(draftProblem(sug("clash-feature", { feature: { title: "t" } }), { featureRepo: REPO }), /empty/);
  assert.match(draftProblem(sug("clash-feature", DRAFTS["clash-feature"]), { featureRepo: "" }), /repository/);
  assert.match(draftProblem(sug("clash-feature", DRAFTS["clash-feature"]), { featureRepo: "a b/c" }), /repository/);
  const card = insightCard(sug("skill", { skill: { name: "", body: "" } }));
  assert.ok(card.action.problem, "the card carries the reason");
  assert.equal(card.copy, false);
});

test("cards are grouped by confidence, then ordered by kind and title", () => {
  const list = {
    suggestions: [
      sug("clash-feature", { ...DRAFTS["clash-feature"], confidence: "high", title: "Zed" }),
      sug("keeper", { ...DRAFTS.keeper, confidence: "low" }),
      sug("workflow", { ...DRAFTS.workflow, confidence: "high", title: "Beta" }),
      sug("workflow", { ...DRAFTS.workflow, confidence: "high", title: "Alpha", identity: "workflow:a" }),
      sug("skill", { ...DRAFTS.skill, confidence: "medium" }),
      sug("instruction", { ...DRAFTS.instruction, confidence: "unsure" }),
    ],
  };
  const v = insightsView(list, { featureRepo: REPO });
  assert.equal(v.total, 6);
  assert.deepEqual(
    v.groups.map((g) => [g.id, g.cards.map((c) => c.card.title)]),
    [
      ["high", ["Alpha", "Beta", "Zed"]],
      ["medium", ["A skill"]],
      ["low", ["A keeper", "A instruction"]],
    ]
  );
  assert.equal(v.groups[2].cards[1].card.confidence.id, "low", "an unknown confidence reads as low");
  assert.deepEqual(insightsView(null), { total: 0, groups: [] });
});

test("the inbox hears about a run's suggestions until its page is seen", () => {
  const list = { runId: "20261204-0930", finishedAt: NOW, suggestions: [sug("workflow"), sug("skill")] };
  const on = { enabled: true };
  assert.deepEqual(insightsNews(list, "", on), { runId: "20261204-0930", count: 2, finishedAt: NOW });
  assert.equal(insightsNews(list, "20261204-0930", on), null, "seen");
  assert.equal(insightsNews({ ...list, suggestions: [] }, "", on), null, "nothing to say");
  assert.equal(insightsNews(list, "", { enabled: false }), null, "off");
  assert.equal(insightsNews(null, "", on), null);
});

test("a clash feature becomes a filled-in GitHub issue, examples left out", () => {
  const s = sug("clash-feature", DRAFTS["clash-feature"]);
  const { title, body } = featureIssue(s);
  assert.equal(title, "Batch stash");
  assert.match(body, /## Problem\n\nstashing one by one/);
  assert.match(body, /## Proposal\n\na stash-all button/);
  assert.match(body, /## Why\n\nbecause Seen 7 times on 2 days\./);
  assert.doesNotMatch(body, /prompt-one|prompt-two/, "evidence examples are the user's prompts and stay private");
  const url = featureIssueUrl(REPO, s);
  assert.ok(url.startsWith(`https://github.com/${REPO}/issues/new?title=Batch%20stash&body=`));
  assert.equal(decodeURIComponent(new URL(url).searchParams.get("body")), body);
  assert.equal(featureIssueUrl("", s), null);
  assert.equal(featureIssueText(s), `# Batch stash\n\n${body}`);
});

test("an issue URL stays under 8 KB, cut cleanly even through emoji", () => {
  const long = "🦀 ünïcödé & spaces ".repeat(800);
  const s = sug("clash-feature", { feature: { title: "Big", problem: long, proposal: long } });
  const url = featureIssueUrl(REPO, s);
  assert.ok(url.length < 8000, `${url.length}`);
  const body = new URL(url).searchParams.get("body");
  assert.match(body, /Cut to fit the link/);
  assert.ok(url.length > 7000, "the cut keeps as much as fits");
  assert.ok(featureIssueText(s).length > 20000, "Copy keeps the whole text");
});

test("days read as names or numbers", () => {
  assert.equal(dayName(1), "mon");
  assert.equal(dayName(7), "sun");
  assert.equal(dayName(0), "sun");
  assert.equal(dayName("Friday"), "fri");
  assert.equal(dayName("tue"), "tue");
  assert.equal(dayName(8), null);
  assert.equal(dayName("someday"), null);
  assert.equal(dayName(1.5), null);
});

test("a keeper draft becomes the keeper editor's input", () => {
  const s = sug("keeper", {
    title: "A keeper that bumps dependencies on Mondays",
    why: "You asked for dependency updates 7 times.",
    keeper: {
      name: "",
      about: "",
      autonomy: "full",
      skill: "/dep-bump",
      accepts: ["sessions", "everyone"],
      tell: "nobody",
      wakes: [
        { on: { kind: "daily", at: "9am", days: [1, "wed", 9] }, prompt: " bump the deps ", skill: "x y" },
        { on: { kind: "every", minutes: 1 }, prompt: "look" },
        { on: { kind: "telepathy" }, prompt: "?" },
      ],
    },
  });
  const { keeper } = insightsKeeperView(s);
  assert.equal(keeper.id, "", "a new keeper");
  assert.equal(keeper.name, "A keeper that bumps dependencies on Mondays", "the title names it");
  assert.equal(keeper.about, "You asked for dependency updates 7 times.");
  assert.equal(keeper.autonomy, "auto", "an analyst never drafts a keeper with no checks");
  assert.equal(keeper.skill, "dep-bump");
  assert.deepEqual(keeper.accepts, ["sessions"]);
  assert.equal(keeper.tell, "");
  assert.equal(keeper.agent, "", "the editor picks the first installed agent");
  assert.deepEqual(keeper.wakes, [
    { id: "", on: { kind: "daily", at: "09:00", days: ["mon", "wed"] }, prompt: "bump the deps", skill: "", enabled: true },
    { id: "", on: { kind: "every", minutes: 5 }, prompt: "look", skill: "", enabled: true },
  ]);
  assert.equal(insightsKeeperView(sug("keeper", { keeper: { autonomy: "?" } })).keeper.autonomy, "look");
  assert.equal(insightsKeeperView(sug("keeper", { keeper: { name: "x".repeat(90) } })).keeper.name.length, 60);
});

test("an instruction names the file it is appended to", () => {
  assert.equal(instructionTarget("user"), "~/.claude/CLAUDE.md");
  assert.equal(instructionTarget("project", "/w/clash/"), "/w/clash/CLAUDE.md");
  assert.equal(instructionTarget("project", ""), null);
});

test("a skill installs for an installed agent, the preferred one first", () => {
  const harness = [
    { agent: "claude", label: "Claude Code", installed: true },
    { agent: "omp", label: "OMP", installed: true },
    { agent: "hermes", label: "Hermes", installed: false },
  ];
  const v = insightsAgentChoices(harness, "omp");
  assert.equal(v.value, "omp");
  assert.deepEqual(v.items.map((i) => [i.id, i.disabled]), [["claude", false], ["omp", false], ["hermes", true]]);
  assert.match(v.items[2].title, /not installed/);
  assert.equal(insightsAgentChoices(harness, "hermes").value, "claude", "an uninstalled preference falls back");
  assert.equal(insightsAgentChoices(null, "hermes").value, "hermes", "unknown harness: every agent offered");
});

test("the automatic cadence and the days of history are checked", () => {
  assert.deepEqual(everyChoices(7).map((c) => c.value), [0, 1, 3, 7, 14, 30]);
  assert.deepEqual(everyChoices(10).map((c) => c.label).slice(-3), ["Every 10 days", "Every 2 weeks", "Every 30 days"]);
  assert.equal(cleanDays("14"), 14);
  assert.equal(cleanDays(2), null);
  assert.equal(cleanDays(61), null);
  assert.equal(cleanDays("7.5"), null);
});
