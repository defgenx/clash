// node --test gui/tests/ — the agent registry (agents.js): every agent fact the
// frontend uses comes from the backend's descriptors, so no script names one.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { AGENTS } = require("./agents-fixture.js");
const A = require("../dist/agents.js");

const DIST = path.join(__dirname, "..", "dist");

test("an empty or failed list keeps the registry, and an entry that is no agent is dropped", () => {
  A.setAgents(AGENTS);
  assert.equal(A.setAgents([]).length, AGENTS.length);
  assert.equal(A.setAgents(null).length, AGENTS.length);
  assert.equal(A.setAgents([{ id: "<img src=x>" }, { label: "no id" }]).length, AGENTS.length, "nothing usable: the last list stays");
  const peer = A.setAgents([{ id: "x", label: "X".repeat(200), mark: "XYZ", newline: "\n\n\n\n\n" }, { id: "Bad Id" }]);
  assert.deepEqual(peer.map((a) => a.id), ["x"]);
  assert.equal(peer[0].label.length, 40);
  assert.equal(peer[0].mark, "XY");
  assert.equal(peer[0].newline.length, 4);
  A.setAgents(AGENTS);
});

test("the base agent is what an empty or unknown id means", () => {
  assert.equal(A.baseAgent(), "claude");
  assert.equal(A.agentLabel(""), "Claude Code");
  assert.equal(A.agentLabel("future"), "Claude Code");
  assert.deepEqual(A.agentBadge("omp"), { short: "OMP", name: "OMP", title: "Runs on OMP (oh-my-pi)" });
  assert.equal(A.showsAgent("claude"), false, "the base agent is not badged");
  assert.equal(A.showsAgent(""), false);
  assert.equal(A.showsAgent("hermes"), true);
});

test("each agent's console facts come from its descriptor", () => {
  for (const a of AGENTS) {
    assert.equal(A.agentNewline(a.id), a.newline, a.id);
    assert.equal(A.agentKeepsTranscript(a.id), a.keepsTranscript, a.id);
  }
  assert.match(A.agentToolsNote("claude"), /enforces both/);
  assert.match(A.agentToolsNote("omp"), /enforces Tools;/);
  assert.match(A.agentToolsNote("hermes"), /cannot enforce either/);
});

test("the modes a session can start in are the backend's, the agent's default first", () => {
  assert.deepEqual(A.agentStartModes("claude").map((m) => m.label), ["Default", "Manual", "Accept edits", "Plan", "Auto"]);
  assert.deepEqual(A.agentStartModes("hermes").map((m) => m.name), ["", "YOLO"]);
  assert.deepEqual(A.agentStartModes("omp"), [], "no flag sets one");
  A.setAgents([{ id: "x", startModes: "nope" }]);
  assert.deepEqual(A.agentStartModes("x"), []);
  A.setAgents(AGENTS);
});

test("availability, its reason and the setting keys are the backend's", () => {
  A.setAgents(AGENTS.map((a) => ({ ...a, installed: a.id !== "omp", bin: `/bin/${a.id}`, binKey: `general.${a.id}_bin`, leadKey: `workflows.${a.id}_lead`, subagentKey: "" })));
  assert.equal(A.agentInstalled("omp"), false);
  assert.equal(A.agentInstalled("unknown"), true, "unknown is not refused here: the backend decides");
  assert.equal(A.agentMissing("claude"), "");
  assert.equal(A.agentMissing("omp"), "/bin/omp not found — set the OMP binary in Settings › OMP");
  assert.equal(A.agentOfKey("workflows.hermes_lead"), "hermes");
  assert.equal(A.agentOfKey("general.omp_bin"), "omp");
  assert.equal(A.agentOfKey(""), "", "an empty key belongs to no agent");
  assert.deepEqual(A.agentChoices([{ value: "ask", label: "Ask" }]).map((c) => c.value), ["ask", ...AGENTS.map((a) => a.id)]);
  A.setAgents(AGENTS);
});

test("no frontend script names an agent: a new harness needs nothing there", () => {
  const ids = AGENTS.map((a) => a.id).join("|");
  const literal = new RegExp(`["'](${ids})["']`);
  const files = [];
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      if (e.name === "vendor") continue;
      const p = path.join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.name.endsWith(".js")) files.push(p);
    }
  };
  walk(DIST);
  const named = [];
  for (const f of files)
    fs.readFileSync(f, "utf8")
      .split("\n")
      .forEach((line, i) => {
        if (literal.test(line)) named.push(`${path.relative(DIST, f)}:${i + 1}: ${line.trim()}`);
      });
  assert.deepEqual(named, [], "read the agent from agents.js (agentList, baseAgent, agentInfo…) instead");
});
