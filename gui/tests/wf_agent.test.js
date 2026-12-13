// node --test gui/tests/ — the workflow launch's agent-choice model.
//
// A start asks which agent runs it only under the `ask` setting; then what is
// greyed and what is pre-selected is the whole behaviour worth pinning.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { withInstalled } = require("./agents-fixture.js");
const {
  wfAgentChoices,
  wfAgentDefault,
  wfAgentAsks,
  wfFixedAgent,
} = require("../dist/wf-agent.js");

const agents = (over) => ({ agents: withInstalled(over) });

test("an agent whose binary is missing is listed, greyed, with the reason", () => {
  const choices = wfAgentChoices(agents({ omp: { installed: false, bin: "/opt/omp" } }));
  assert.deepEqual(
    choices.map((c) => [c.value, c.available]),
    [
      ["claude", true],
      ["omp", false],
      ["hermes", true],
    ]
  );
  assert.match(choices[1].reason, /\/opt\/omp/);
  assert.match(choices[1].reason, /Settings › OMP/);
  assert.equal(choices[0].reason, "");
  assert.equal(choices[1].detail, "OMP (oh-my-pi)", "its full name, from the harness");
});

test("missing settings grey nothing — the backend refuses a bad binary", () => {
  assert.ok(wfAgentChoices({}).every((c) => c.available), "the registry's own list");
  assert.deepEqual(wfAgentChoices({}).map((c) => c.value), ["claude", "omp", "hermes"]);
});

test("the item's agent wins, then the global workflow agent, then the base one", () => {
  const both = { ...agents(), workflowAgent: "omp" };
  assert.equal(wfAgentDefault("claude", both), "claude");
  assert.equal(wfAgentDefault("", both), "omp");
  assert.equal(wfAgentDefault("", agents()), "claude");
});

test("an unavailable preference falls back to one that is available", () => {
  assert.equal(wfAgentDefault("omp", agents({ omp: { installed: false } })), "claude");
  assert.equal(wfAgentDefault("claude", agents({ claude: { installed: false } })), "omp");
  // Nothing available: keep the preference so the refusal names its binary.
  const none = agents({ claude: { installed: false }, omp: { installed: false }, hermes: { installed: false } });
  assert.equal(wfAgentDefault("omp", none), "omp");
});

test("a start asks only when the item's setting, else the global one, is ask", () => {
  assert.equal(wfAgentAsks("", { workflowAgent: "ask" }), true);
  assert.equal(wfAgentAsks("ask", { workflowAgent: "omp" }), true);
  assert.equal(wfAgentAsks("claude", { workflowAgent: "ask" }), false);
  assert.equal(wfAgentAsks("", { workflowAgent: "omp" }), false);
  // Settings that never arrived: the shipped default, which asks.
  assert.equal(wfAgentAsks("", {}), true);
});

test("an unasked start runs on the fixed setting", () => {
  assert.equal(wfFixedAgent("omp", { workflowAgent: "claude" }), "omp");
  assert.equal(wfFixedAgent("", { workflowAgent: "omp" }), "omp");
});

test("a global ask pre-selects the last agent, never the word ask", () => {
  const both = { ...agents(), workflowAgent: "ask" };
  assert.equal(wfAgentDefault("omp", both), "omp");
  assert.equal(wfAgentDefault("", both), "claude");
});

test("every harness is offered wherever an agent is picked, with nothing per agent here", () => {
  const { AGENTS } = require("./agents-fixture.js");
  for (const a of AGENTS) {
    const off = agents({ [a.id]: { installed: false, bin: `/x/${a.id}` } });
    const c = wfAgentChoices(off).find((x) => x.value === a.id);
    assert.equal(c.available, false, a.id);
    assert.ok(c.reason.includes(`/x/${a.id}`) && c.reason.includes(`Settings › ${a.label}`), a.id);
    assert.equal(wfAgentDefault(a.id, agents()), a.id);
    assert.equal(wfAgentDefault("", { ...agents(), workflowAgent: a.id }), a.id);
    assert.notEqual(wfAgentDefault(a.id, off), a.id, "an unavailable one falls back to one that is there");
  }
  const src = require("node:fs").readFileSync(require.resolve("../dist/wf-agent.js"), "utf8");
  for (const a of AGENTS) assert.ok(!src.includes(`"${a.id}"`), `wf-agent.js names ${a.id}`);
});
