const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const C = require("../dist/conversation.js");

const T0 = new Date(2026, 11, 4, 14, 5).getTime();
const step = (o) => ({ at: T0 + 1000, kind: "tool", doing: "", done: "", what: "", detail: "", failed: false, ...o });
const read = (f) => step({ doing: "Reading", done: "Read", what: f });
const ran = (cmd, about = "") => step({ doing: "Running", done: "Ran", what: `\`${cmd}\``, detail: about });
const said = (text) => step({ kind: "say", doing: "Writing", done: "Said", what: text.split("\n")[0], detail: text });

const RUN = {
  startedAt: T0,
  endedAt: T0 + 125000,
  prompt: "Fix the flaky login test",
  steps: [
    read("src/login.rs"),
    read("tests/login.rs"),
    ran("cargo test", "Run the tests"),
    said("Found it: a race.\nI will fix the lock."),
    step({ doing: "Editing", done: "Edited", what: "src/login.rs", failed: true }),
    step({ doing: "Asking a subagent to", done: "Asked a subagent to", what: "Check other tests", id: "toolu_7" }),
    step({ doing: "Updating", done: "Updated", what: "its plan" }),
    said("Done. **All green.**"),
  ],
  end: "finished",
  answer: "Done. **All green.**",
  tools: 6,
  files: ["src/login.rs"],
  todos: [{ text: "Fix", state: "done" }],
};

test("a turn keeps its card's key when its number moves", () => {
  const a = C.turnView(RUN, 5, { now: T0 + 200000 });
  const b = C.turnView(RUN, 4, { now: T0 + 200000 });
  assert.equal(a.key, b.key, "older turns left the read window");
  assert.notEqual(C.turnView({ ...RUN, startedAt: 0 }, 1).key, C.turnView({ ...RUN, startedAt: 0 }, 2).key, "turns without a stamp go by number");
});

test("a message sent into a turn is a block of its own, between the tool calls", () => {
  const run = { ...RUN, steps: [read("a"), step({ kind: "you", done: "You said", what: "also the tests", detail: "also the tests\nplease" }), read("b"), said("ok")] };
  const v = C.turnView(run, 1, { now: T0 + 200000 });
  assert.deepEqual(v.blocks.map((b) => b.kind), ["tools", "you", "tools", "say"]);
  assert.equal(v.blocks[1].text, "also the tests\nplease");
});

test("a question the agent asked shows whole, not its short line", () => {
  const ask = step({ kind: "ask", doing: "Asking you", done: "Asked you", what: "Which one…", detail: "Which one of the two?" });
  assert.equal(C.turnView({ ...RUN, steps: [ask] }, 1).blocks[0].text, "Which one of the two?");
});

test("a page may ask the phone's route for every turn", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/remote.rs"), "utf8");
  assert.ok(rust.includes(`pub const MAX_TURNS: usize = ${C.CONV_ALL};`));
});

test("a turn reads as texts, questions and the tool calls between them", () => {
  const v = C.turnView(RUN, 3, { now: T0 + 200000 });
  assert.equal(v.status, "finished");
  assert.equal(v.number, 3);
  assert.equal(v.clock, "14:05");
  assert.equal(v.took, "2 min");
  assert.deepEqual(v.blocks.map((b) => b.kind), ["tools", "say", "tools", "agents", "tools", "say"], "a subagent call stands apart from the calls around it");
  assert.equal(v.blocks[0].summary, "Read 2 files · ran 1 command");
  assert.equal(v.blocks[0].steps[2].text, "Run the tests", "a command by what it is for");
  assert.equal(v.blocks[0].steps[2].aside, "cargo test", "shown as code, without its backticks");
  assert.equal(v.blocks[0].steps[1].aside, "", "a read has nothing beside it");
  assert.equal(v.blocks[1].text, "Found it: a race.\nI will fix the lock.", "a text is kept whole");
  assert.ok(!v.blocks[1].final);
  assert.equal(v.blocks[2].summary, "Changed 1 file");
  assert.equal(v.blocks[2].failed, 1);
  assert.equal(v.blocks[3].agents.length, 1);
  assert.ok(v.blocks[3].agents[0].agent && v.blocks[3].agents[0].id === "toolu_7");
  assert.equal(v.blocks[4].summary, "Updated its plan");
  assert.ok(v.blocks[5].final, "the last text of a finished turn is its answer");
  assert.ok(!v.blocks.some((b) => "raw" in b));
});

test("a working turn marks its current step, and stops when its agent is gone", () => {
  const working = { ...RUN, end: "working", steps: RUN.steps.slice(0, 3) };
  const live = C.turnView(working, 1, { live: true, now: T0 + 60000 });
  assert.equal(live.status, "working");
  assert.equal(live.when, "for 1 min");
  assert.ok(live.blocks[0].current && live.blocks[0].steps[2].current);
  assert.equal(live.blocks[0].steps[2].text, "Run the tests");
  assert.equal(C.turnView(working, 1, { live: false }).status, "stopped");
  const failed = C.turnView({ ...RUN, end: "failed", error: "" }, 1);
  assert.equal(failed.error, "It could not go on");
});

test("an answer outliving its kept steps is still shown, and long prompts fold", () => {
  const v = C.turnView({ startedAt: T0, endedAt: T0, prompt: "x\n".repeat(20), steps: [], end: "finished", answer: "Here." }, 1);
  assert.deepEqual(v.blocks, [{ kind: "say", text: "Here.", at: T0, final: true }]);
  assert.ok(v.foldPrompt);
  assert.ok(C.turnView({ ...RUN, prompt: "/clash-insights go" }, 1).command);
  assert.ok(C.turnView({ ...RUN, prompt: C.EARLIER_PROMPT }, 1).earlier);
});

test("the header counts tools, files and failures over the turns read", () => {
  const s = C.convStats({ turns: [RUN, { ...RUN, startedAt: T0 + 300000, endedAt: T0 + 360000, files: ["a", "src/login.rs"] }], total: 40 }, false);
  assert.deepEqual(
    { total: s.total, shown: s.shown, earlier: s.earlier, tools: s.tools, files: s.files, failed: s.failed, span: s.span, working: s.working },
    { total: 40, shown: 2, earlier: 38, tools: 12, files: 2, failed: 2, span: "6 min", working: false }
  );
  assert.equal(C.convStats({ turns: [] }).total, 0);
});

test("the outline names each turn by its prompt's first line", () => {
  const views = [C.turnView(RUN, 1), C.turnView({ ...RUN, prompt: "" }, 2)];
  const o = C.convOutline(views);
  assert.deepEqual(o.map((r) => [r.number, r.label, r.status]), [
    [1, "Fix the flaky login test", "finished"],
    [2, "(empty prompt)", "finished"],
  ]);
});

test("a turn's share of the outline strip grows with its work, and the shares fill it", () => {
  const o = C.convOutline([C.turnView({ ...RUN, tools: 0 }, 1), C.turnView({ ...RUN, tools: 31 }, 2), C.turnView({ ...RUN, tools: 1 }, 3)]);
  assert.deepEqual(o.map((r) => r.weight), [1, 6, 2], "by the log of its tool calls: 31 calls is six times a bare turn, not thirty-two");
  assert.deepEqual(o.map((r) => r.at), [0.5 / 9, 4 / 9, 8 / 9], "each segment's middle along the strip");
  assert.match(o[0].work, /^no tool call/);
  assert.match(o[1].work, /^31 tool calls/);
  assert.match(o[2].work, /^1 tool call\b/);
});

test("search finds every word in a prompt, a text or a step", () => {
  assert.ok(C.turnMatches(RUN, "flaky"));
  assert.ok(C.turnMatches(RUN, "race lock"));
  assert.ok(C.turnMatches(RUN, "CARGO"));
  assert.ok(!C.turnMatches(RUN, "race nowhere"));
  assert.ok(C.turnMatches(RUN, "  "));
});

test("subagents: working first, then newest, each linked to the call that started it", () => {
  const cards = [
    { id: "a", description: "Old one", state: "finished", startedAt: T0, endedAt: T0 + 30000, toolUseId: "toolu_1" },
    { id: "b", description: "", task: "Look at the API\nmore", agentType: "Explore", state: "working", startedAt: T0 + 1000, endedAt: T0 + 1000 },
    { id: "c", description: "Check other tests", state: "finished", startedAt: T0 + 5000, endedAt: T0 + 9000, toolUseId: "toolu_7" },
    { id: "d", state: "weird", startedAt: 0 },
  ];
  const list = C.subagentList(cards, T0 + 61000);
  assert.deepEqual(list.map((c) => c.id), ["b", "c", "a", "d"]);
  assert.equal(list[0].title, "Look at the API");
  assert.equal(list[0].when, "for 1 min");
  assert.equal(list[3].state, "finished");
  assert.equal(list[3].title, "d");
  const v = C.turnView(RUN, 1);
  const agentStep = v.blocks[3].agents[0];
  assert.equal(C.subagentFor(list, agentStep).id, "c");
  assert.equal(C.subagentFor(list, { ...agentStep, id: "" }).id, "c", "by description when the id is unknown");
  assert.equal(C.subagentFor(list, v.blocks[0].steps[0]), null);
  assert.equal(C.subagentCounts(list).line, "4 subagents · 1 working");
  assert.equal(C.subagentCounts([]).line, "0 subagents");
});

test("the subagents a turn started stand in one block, each row saying how it stands", () => {
  const agent = (what, id) => step({ doing: "Asking a subagent to", done: "Asked a subagent to", what, id });
  const run = { ...RUN, end: "working", steps: [read("a.rs"), agent("Map the API", "toolu_a"), agent("Check the tests", "toolu_b"), agent("Read the docs", "toolu_c")] };
  const v = C.turnView(run, 1, { live: true, now: T0 + 61000 });
  assert.deepEqual(v.blocks.map((b) => b.kind), ["tools", "agents"], "calls in a row are one block");
  assert.ok(v.blocks[1].current, "the last call is the step under way");
  const cards = C.subagentList(
    [
      { id: "x", description: "Map the API", toolUseId: "toolu_a", agentType: "Explore", model: "haiku", state: "working", startedAt: T0 + 1000, line: "Reading api.rs", tools: 3 },
      { id: "y", description: "Check the tests", toolUseId: "toolu_b", state: "finished", startedAt: T0 + 1000, endedAt: T0 + 31000, tools: 1 },
    ],
    T0 + 61000,
  );
  const crew = C.agentRows(v.blocks[1], cards, v.status);
  assert.deepEqual(crew.rows.map((r) => [r.sub, r.state, r.title]), [
    ["x", "working", "Map the API"],
    ["y", "finished", "Check the tests"],
    ["", "starting", "Read the docs"],
  ]);
  assert.equal(crew.rows[0].kind, "Explore · haiku");
  assert.equal(crew.rows[0].line, "Reading api.rs");
  assert.equal(crew.rows[0].facts, "3 tool calls · for 1 min");
  assert.equal(crew.rows[1].facts, "1 tool call · took 30 s");
  assert.equal(crew.rows[2].line, "Starting…", "a call no card answers yet is starting");
  assert.equal(crew.working, 2);
  assert.equal(crew.line, "Started 3 subagents · 2 working");
  const ended = C.agentRows(C.turnView({ ...run, end: "finished" }, 1).blocks[1], [], "finished");
  assert.deepEqual(ended.rows.map((r) => r.state), ["finished", "finished", "finished"], "a finished turn's unanswered calls are not starting");
  assert.equal(ended.line, "Started 3 subagents");
  const one = C.agentRows({ agents: [v.blocks[1].agents[0]] }, cards, "working");
  assert.equal(one.line, "Started a subagent · working");
});

test("the subagent cards are read again only while one may still move", () => {
  const agent = step({ doing: "Asking a subagent to", done: "Asked a subagent to", what: "Map the API", id: "toolu_a" });
  const working = [{ ...RUN, end: "working", steps: [agent] }];
  const card = (state) => C.subagentList([{ id: "x", toolUseId: "toolu_a", description: "Map the API", state, startedAt: T0 }], T0);
  assert.ok(C.cardsDue([RUN], card("working"), false), "a working subagent, whatever its turn");
  assert.ok(C.cardsDue(working, [], true), "a live turn's call no card answers yet");
  assert.ok(!C.cardsDue(working, card("finished"), true), "every call answered, none working");
  assert.ok(!C.cardsDue(working, [], false), "the session is gone: nothing will start");
  assert.ok(!C.cardsDue([RUN], [], true), "a finished turn starts nothing new");
  assert.ok(!C.cardsDue([], [], true));
  assert.ok(C.isAgentStep(agent) && !C.isAgentStep(read("a.rs")) && !C.isAgentStep(null));
});

test("the earlier-prompt marker matches the Rust parser's", () => {
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "activity.rs"), "utf8");
  assert.ok(rust.includes(`const EARLIER_PROMPT: &str = "${C.EARLIER_PROMPT}";`));
});

test("a session is a terminal unless it was switched to the conversation", () => {
  const none = C.normalizeFaces(null);
  assert.deepEqual(none, { fresh: "term", by: {} });
  assert.equal(C.faceOf(none, "s1"), "term");
  const conv = C.withFace(none, "s1", "conv");
  assert.equal(C.faceOf(conv, "s1"), "conv");
  assert.equal(C.faceOf(conv, "s2"), "term");
  assert.deepEqual(C.withFace(conv, "s1", "term").by, {}, "a terminal is not stored");
  assert.deepEqual(none.by, {}, "the input is left alone");
});

test("the saved faces keep only what a face can be", () => {
  const read = C.normalizeFaces({ fresh: "tabs", by: { a: "conv", b: "term", c: 3 }, extra: 1 });
  assert.deepEqual(read, { fresh: "term", by: { a: "conv" } });
  assert.equal(C.normalizeFaces({ by: "conv" }).fresh, "term");
  const many = {};
  for (let i = 0; i < 600; i++) many[`s${i}`] = "conv";
  const kept = Object.keys(C.normalizeFaces({ by: many }).by);
  assert.equal(kept.length, 500);
  assert.equal(kept[kept.length - 1], "s599", "the newest are the ones kept");
});

test("the new-session pick is remembered apart from each session's face", () => {
  const f = C.withFreshFace(C.withFace(C.normalizeFaces(null), "s1", "conv"), "conv");
  assert.equal(f.fresh, "conv");
  assert.equal(C.withFace(f, "s1", "term").fresh, "conv");
  assert.deepEqual(C.FACES.map((x) => x.id), ["term", "conv"]);
});

test("a turn carries its pictures: the prompt's on the turn, a tool's on its group", () => {
  const pic = (id) => ({ id, mime: "image/png" });
  const run = {
    ...RUN,
    prompt: "[image]",
    images: [pic("u-1:0")],
    steps: [
      { at: 1, kind: "tool", doing: "Reading", done: "Read", what: "a.png", images: [pic("u-2:0")] },
      { at: 2, kind: "tool", doing: "Reading", done: "Read", what: "b.png", images: [pic("u-3:0")] },
    ],
  };
  const v = C.turnView(run, 1);
  assert.equal(v.pictureOnly, true);
  assert.deepEqual(v.images.map((p) => p.id), ["u-1:0"]);
  const tools = v.blocks.find((b) => b.kind === "tools");
  assert.deepEqual(tools.images.map((p) => p.id), ["u-2:0", "u-3:0"]);
  assert.equal(C.convOutline([v])[0].label, "A picture");
  // Words beside the picture stay.
  assert.equal(C.turnView({ ...run, prompt: "[Image #1] like this" }, 1).pictureOnly, false);
  assert.deepEqual(C.turnView(RUN, 1).images, [], "a turn with none");
});

test("the plan folds its done tasks once it is long, and goes when nothing is left", () => {
  const task = (state, i) => ({ text: `t${i}`, state });
  const short = ["done", "in-progress"].map(task);
  assert.deepEqual(C.planView(short), { count: "1 of 2 done", folds: false, open: false, rows: short });
  const long = [..."ddddddd"].map(() => "done").concat("in-progress", "pending").map(task);
  assert.deepEqual(C.planView(long).rows.map((t) => t.text), ["t7", "t8"]);
  assert.equal(C.planView(long, true).rows.length, 9);
  assert.equal(C.planView(long).count, "7 of 9 done");
  assert.equal(C.planView([task("done", 0)]), null);
  assert.equal(C.planView(undefined), null);
});
