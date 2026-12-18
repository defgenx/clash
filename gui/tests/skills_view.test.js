// node --test gui/tests/ — the Skills page's model (skills-view.js).
//
// One row per skill, one chip per installed agent CLI, and the harness the
// viewer opens on: those are the behaviours worth pinning.
const { test } = require("node:test");
const assert = require("node:assert/strict");
require("./agents-fixture.js");
const {
  skillChips,
  skillNeedsAttention,
  skillViewerChoice,
  skillGroups,
  skillFilterCounts,
  visibleSkillGroups,
  skillActions,
  newSkillProblem,
} = require("../dist/skills-view.js");

const workflow = {
  name: "clash-workflow",
  managed: true,
  copies: [
    { agent: "hermes", state: "outdated", path: "/h" },
    { agent: "claude", state: "current", path: "/c" },
    { agent: "omp", state: "edited", path: "/o" },
  ],
};

test("chips follow harness order whatever order the copies arrive in", () => {
  assert.deepEqual(
    skillChips(workflow).map((c) => [c.short, c.glyph]),
    [
      ["CC", "✓"],
      ["OMP", "✎"],
      ["HM", "⚠"],
    ]
  );
  assert.match(skillChips(workflow)[2].title, /^Hermes: outdated/);
});

test("a harness that is not installed has no chip; a missing skill shows a dash", () => {
  const s = { managed: true, copies: [{ agent: "claude", state: "missing", path: "" }] };
  assert.deepEqual(
    skillChips(s).map((c) => [c.short, c.glyph]),
    [["CC", "—"]]
  );
});

test("attention is a managed copy that differs from what clash ships", () => {
  assert.equal(skillNeedsAttention(workflow), true);
  assert.equal(skillNeedsAttention({ managed: true, copies: [{ agent: "claude", state: "current" }] }), false);
  assert.equal(skillNeedsAttention({ managed: true, copies: [{ agent: "claude", state: "missing" }] }), false);
  assert.equal(skillNeedsAttention({ managed: false, copies: [{ agent: "claude", state: "present" }] }), false);
});

test("the viewer opens the remembered harness, else the one needing attention", () => {
  assert.deepEqual(skillViewerChoice(workflow, "hermes"), { agents: ["claude", "omp", "hermes"], pick: "hermes" });
  assert.equal(skillViewerChoice(workflow, "").pick, "omp");
  const clean = { managed: true, copies: [{ agent: "claude", state: "current" }, { agent: "omp", state: "current" }] };
  assert.equal(skillViewerChoice(clean, "").pick, "claude");
  // A remembered harness without a copy on disk is not offered.
  const partial = { managed: true, copies: [{ agent: "claude", state: "current" }, { agent: "hermes", state: "missing" }] };
  assert.deepEqual(skillViewerChoice(partial, "hermes"), { agents: ["claude"], pick: "claude" });
  assert.deepEqual(skillViewerChoice({ copies: [] }, "claude"), { agents: [], pick: "" });
});

const yours = (name, copies, description = "") => ({ key: name, name, description, source: "yours", plugin: "", managed: false, copies });
const plugin = (p, name) => ({ key: `${p}:${name}`, name, description: "", source: "plugin", plugin: p, managed: false, copies: [{ agent: "claude", state: "plugin" }] });
const mine = yours("deploy-check", [{ agent: "claude", state: "present" }], "Checks a deploy before it goes out");
const parked = yours("db-console", [{ agent: "claude", state: "off" }]);
const SKILLS = [plugin("dataviz", "palette"), mine, workflow, parked, plugin("acme", "triage"), plugin("dataviz", "charts")];

test("groups: clash's, yours, turned off, then one per plugin; empty ones dropped", () => {
  assert.deepEqual(
    skillGroups(SKILLS).map((g) => [g.title, g.skills.map((s) => s.name)]),
    [
      ["clash's own", ["clash-workflow"]],
      ["Yours", ["deploy-check"]],
      ["Turned off", ["db-console"]],
      ["Plugin · dataviz", ["palette", "charts"]],
      ["Plugin · acme", ["triage"]],
    ]
  );
  assert.deepEqual(skillGroups([mine]).map((g) => g.title), ["Yours"]);
});

test("filters count what they keep, and empty ones are left out but All", () => {
  assert.deepEqual(
    skillFilterCounts(SKILLS).map((f) => [f.id, f.count]),
    [
      ["all", 6],
      ["clash", 1],
      ["yours", 1],
      ["plugin", 3],
      ["off", 1],
      ["attention", 1],
    ]
  );
  assert.deepEqual(skillFilterCounts([]).map((f) => f.id), ["all"]);
});

test("the search keeps skills with every word in their name, plugin or description", () => {
  const names = (filter, q) => visibleSkillGroups(SKILLS, filter, q).flatMap((g) => g.skills.map((s) => s.name));
  assert.deepEqual(names("all", "deploy goes"), ["deploy-check"]);
  assert.deepEqual(names("all", "DATAVIZ"), ["palette", "charts"]);
  assert.deepEqual(names("plugin", "triage"), ["triage"]);
  assert.deepEqual(names("yours", "triage"), []);
  assert.deepEqual(names("off", ""), ["db-console"]);
});

test("clash's skills are only compared and restored, a plugin's only copied", () => {
  const ids = (skill, agent, installed = ["claude", "omp"]) => skillActions(skill, agent, installed).map((a) => a.id + (a.to ? `:${a.to}` : ""));
  assert.deepEqual(ids(workflow, "omp"), ["edit", "reveal", "compare", "restore"]);
  assert.deepEqual(ids(workflow, "claude"), ["edit", "reveal"]);
  assert.deepEqual(ids(mine, "claude"), ["edit", "reveal", "copy:omp", "off"]);
  assert.deepEqual(ids(mine, "claude", ["claude"]), ["edit", "reveal", "off"], "nowhere to copy it");
  assert.deepEqual(ids(parked, "claude"), ["edit", "reveal", "on"], "an off skill is turned on, not copied");
  assert.deepEqual(ids(plugin("acme", "triage"), "claude"), ["reveal", "copy:omp"]);
  assert.deepEqual(ids(mine, "hermes"), [], "no copy there");
});

test("the new-skill dialog asks for a folder name and a description", () => {
  assert.match(newSkillProblem("", "d"), /name/);
  assert.match(newSkillProblem("Deploy Check", "d"), /lowercase/);
  assert.match(newSkillProblem("clash-mine", "d"), /clash's own/);
  assert.match(newSkillProblem("deploy-check", "d", ["deploy-check"]), /already exists/);
  assert.match(newSkillProblem("deploy-check", "  "), /when an agent should use it/);
  assert.equal(newSkillProblem("deploy-check", "Checks a deploy."), "");
});

test("every command the Skills page calls is registered and answered by the harness", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "app", "skills.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "main.rs"), "utf8");
  const fake = fs.readFileSync(path.join(__dirname, "..", "harness", "fake-tauri.js"), "utf8");
  const cmds = [...new Set([...page.matchAll(/invoke\("(\w+)"/g)].map((m) => m[1]))];
  assert.ok(cmds.length >= 7, cmds.join(","));
  for (const c of cmds) {
    assert.match(main, new RegExp(`[:\\s]${c},?\\n`), `${c} is not registered`);
    if (c.startsWith("skill_") || ["explorer_reveal"].includes(c)) continue; // actions: the harness shoots no click
    assert.match(fake, new RegExp(`\\b${c}:`), `${c} has no answer in fake-tauri.js`);
  }
});

test("closePages puts every page over the workspace away", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const html = fs.readFileSync(path.join(__dirname, "..", "dist", "index.html"), "utf8");
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "app", "skills.js"), "utf8");
  const body = page.slice(page.indexOf("function closePages("), page.indexOf("/// Open the Skills page"));
  const pages = [...html.matchAll(/<div id="(\w+)-page" class="hidden" role="region"/g)].map((m) => m[1]);
  assert.deepEqual(pages, ["inbox", "insights", "machines", "skills"]);
  for (const p of pages) assert.match(body, new RegExp(`close${p[0].toUpperCase()}${p.slice(1)}\\(\\)`), p);
});
