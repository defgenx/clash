// node --test gui/tests/ — the sidebar layouts' pure model (gui/dist/layout.js).
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const L = require("../dist/layout.js");

const by = (plan) => Object.fromEntries(plan.views.map((v) => [v.id, v]));

test("Classic stacks every view and keeps each section's own collapse flag", () => {
  const p = L.sidebarPlan("classic", { active: "keepers", open: { wfOpen: true, notesOpen: false } });
  const v = by(p);
  assert.ok(p.views.every((x) => x.shown), "everything on screen");
  assert.equal(v.workflows.expanded, true);
  assert.equal(v.scratches.expanded, false);
  assert.equal(v.keepers.expanded, false, "the active view means nothing to Classic");
  assert.ok(p.views.every((x) => !x.fill));
  assert.equal(p.rail, false);
  assert.equal(p.workspaceChips, true);
});

test("Topbar shows the active view alone, full height, only while dropped down", () => {
  const p = L.sidebarPlan("topbar", { active: "workflows" });
  assert.deepEqual(p.views.filter((x) => x.shown).map((x) => x.id), ["workflows"]);
  assert.equal(by(p).workflows.fill, true);
  assert.equal(p.rail, true);
  assert.equal(p.workspaceChips, false, "workspaces live in the rail");
  assert.equal(L.sidebarPlan("topbar", {}).panel, false, "Topbar's panel is out only when opened");
  assert.equal(L.sidebarPlan("topbar", { panelOpen: true }).panel, true);
  assert.equal(L.sidebarPlan("topbar", {}).place, "top");
  assert.equal(L.sidebarPlan("rail", {}).panel, true, "Rail docks its panels");
});

test("Rail's Stack option: both sidebars stack, each view on its own side, in catalogue order", () => {
  const shown = (p) => p.views.filter((v) => v.shown).map((v) => v.id);
  const sides = { sessions: "left", workflows: "left", keepers: "right", scratches: "right" };
  const p = L.sidebarPlan("rail", { stack: true, stacked: ["scratches", "sessions", "scratches", "workflows", "nope"], sides });
  assert.deepEqual(shown(p), ["sessions", "workflows", "scratches"], "known views, once each, catalogue order");
  assert.deepEqual(p.stacked, ["sessions", "workflows", "scratches"]);
  assert.equal(p.stacking, true);
  assert.deepEqual(p.right, ["keepers", "teams", "scratches"], "placed by side, shown or not (Teams by its default)");
  assert.deepEqual(p.empty, { left: false, right: false });
  assert.ok(p.views.filter((v) => v.shown).every((v) => v.expanded && v.fill), "they share the height");
  assert.equal(p.place, "split");
  assert.equal(p.rightView, null, "no single right view while stacking");
  assert.equal(L.layoutOf("rail", { stack: true }).sections, "some");
  assert.match(L.layoutOf("rail", { stack: true }).detail, /two sidebars that stack/);
  assert.ok(L.managesSections(L.layoutOf("rail", { stack: true })));
  // Everything moved left leaves the right side empty: hidden, not folded.
  const allLeft = L.sidebarPlan("rail", { stack: true, stacked: ["sessions", "scratches"], sides: { scratches: "left" } });
  assert.deepEqual(allLeft.empty, { left: false, right: true });
  // Defaults: Sessions left with Workflows on the right; garbage sides are their default.
  assert.deepEqual(L.normalizeStack([]), L.DEFAULT_STACK);
  assert.deepEqual(L.normalizeStack("scratches"), L.DEFAULT_STACK);
  assert.deepEqual(L.DEFAULT_STACK, ["sessions", "workflows"]);
  assert.deepEqual(L.normalizeSides({ sessions: "up", scratches: "left" }), { sessions: "left", workflows: "right", keepers: "right", teams: "right", scratches: "left" });
  // The option only means something to a stackable layout, and off is plain Rail.
  assert.equal(L.sidebarPlan("rail", {}).stacked, null);
  assert.equal(L.sidebarPlan("rail", {}).stacking, false);
  assert.deepEqual(L.sidebarPlan("rail", {}).right, L.SPLIT_RIGHT);
  for (const id of ["classic", "tabbed", "dock", "split", "topbar"]) {
    assert.equal(L.sidebarPlan(id, { stack: true }).stacked, null, id);
    assert.deepEqual(L.layoutOf(id, { stack: true }), L.layoutOf(id), id);
  }
  // A view's side follows the option; lit icons are the stacked views whose side shows.
  assert.equal(L.sideOf("rail", "workflows", { stack: true, sides }), "left");
  assert.equal(L.sideOf("rail", "workflows", { sides }), "right", "without the option, Rail's fixed sides");
  assert.deepEqual(L.railLit(p), ["sessions", "workflows", "scratches"]);
  assert.deepEqual(L.railLit(p, { right: false }), ["sessions", "workflows"]);
  assert.deepEqual(L.railLit(p, { left: false }), ["scratches"]);
});

test("moving a view to a side stacks it there, and a drop lands in the half it is over", () => {
  const m = L.stackMove(["sessions"], {}, "scratches", "left");
  assert.deepEqual(m.stacked, ["sessions", "scratches"]);
  assert.equal(m.sides.scratches, "left");
  assert.equal(m.sides.workflows, "right", "nothing else moves");
  assert.deepEqual(L.stackMove(["sessions"], {}, "scratches", "up").sides, L.normalizeSides({}), "an unknown side changes nothing");
  assert.equal(L.stackDropSide(100, 1400), "left");
  assert.equal(L.stackDropSide(900, 1400), "right");
});

test("Stack's dividers: one per pair of neighbours, trading height between those two only", () => {
  assert.deepEqual(L.stackDividers(["scratches", "keepers", "workflows"]), [
    { above: "workflows", below: "keepers" },
    { above: "keepers", below: "scratches" },
  ]);
  assert.deepEqual(L.stackDividers(["scratches"]), [], "one view, no divider");
  // Neighbours only within a side: no divider runs across the window.
  assert.deepEqual(L.stackDividers(["sessions", "workflows", "scratches"], { workflows: "left" }), [{ above: "sessions", below: "workflows" }]);
  const g = { hAbove: 200, hBelow: 200, minAbove: 80, minBelow: 56 };
  const w = L.stackResize({}, "sessions", "workflows", { ...g, delta: 100 });
  assert.equal(w.sessions, 1.5);
  assert.equal(w.workflows, 0.5);
  assert.equal(w.keepers, 1, "a view outside the pair keeps its share");
  assert.equal(w.sessions + w.workflows, 2, "the pair keeps its combined weight");
  // Each side stops at its minimum.
  assert.equal(L.stackResize({}, "sessions", "workflows", { ...g, delta: -500 }).sessions, 0.4);
  assert.equal(L.stackResize({}, "sessions", "workflows", { ...g, delta: 500 }).workflows, 0.28);
  // A pair with no room to move is left alone.
  assert.deepEqual(L.stackResize({}, "sessions", "workflows", { hAbove: 50, hBelow: 50, delta: 30, minAbove: 80, minBelow: 56 }), L.normalizeStackWeights({}));
});

test("each side's stacked views fill its height, whatever weights a drag left behind", () => {
  // The reported case: Workflows alone on the right with 0.918 left over from
  // the old one-panel Stack — it must take the whole side, not 91.8% of it.
  const stacked = ["sessions", "workflows", "scratches"];
  const sides = { sessions: "left", workflows: "right", scratches: "left", keepers: "right" };
  const f = L.stackFlex(stacked, sides, { sessions: 1.754, workflows: 0.918, scratches: 0.328, keepers: 1 });
  assert.equal(f.workflows, 1, "alone on its side");
  assert.equal(Math.round((f.sessions + f.scratches) * 1000) / 1000, 2, "a side's grows add up to its count");
  assert.ok(Math.abs(f.sessions / f.scratches - 1.754 / 0.328) < 0.01, "the ratio a drag set is kept");
  assert.equal(f.keepers, 1, "an unstacked view is left at 1");
});

test("Stack's weights: anything unreadable is an equal share, nothing collapses to zero", () => {
  assert.deepEqual(L.normalizeStackWeights(null), { sessions: 1, workflows: 1, keepers: 1, teams: 1, scratches: 1 });
  const w = L.normalizeStackWeights({ sessions: 0, workflows: -2, scratches: "x", keepers: 1e9 });
  assert.deepEqual(w, { sessions: 1, workflows: 1, keepers: 20, teams: 1, scratches: 1 });
  assert.equal(L.normalizeStackWeights({ keepers: 0.001 }).keepers, 0.05);
});

test("a stacking click adds, removes or solos a view on its side, and a side's last one folds that side", () => {
  assert.deepEqual(L.stackToggle(["sessions", "scratches"], "workflows"), { stacked: ["sessions", "workflows", "scratches"], fold: null });
  assert.deepEqual(L.stackToggle(["sessions", "workflows", "scratches"], "scratches"), { stacked: ["sessions", "workflows"], fold: null });
  assert.deepEqual(L.stackToggle(["sessions", "scratches"], "scratches"), { stacked: ["sessions", "scratches"], fold: "right" }, "last on the right");
  assert.deepEqual(L.stackToggle(["sessions", "scratches"], "sessions"), { stacked: ["sessions", "scratches"], fold: "left" }, "last on the left");
  // ⌥ solos within the view's side; the other side keeps what it shows.
  assert.deepEqual(L.stackToggle(["sessions", "workflows", "scratches"], "keepers", { solo: true }), { stacked: ["sessions", "keepers"], fold: null });
  assert.deepEqual(L.stackToggle(["scratches"], "nope"), { stacked: ["scratches"], fold: null });
});

test("Dock and Split show every view at once, open and filling, whatever was active or collapsed", () => {
  for (const id of ["dock", "split"]) {
    const p = L.sidebarPlan(id, { active: "keepers", open: { wfOpen: false, notesOpen: false } });
    assert.ok(p.views.every((v) => v.shown && v.expanded && v.fill), id);
    assert.equal(p.rail, false, id);
    assert.equal(p.workspaceChips, true, `${id} keeps the chips`);
    assert.equal(p.panel, true, `${id} docks its views`);
    assert.ok(L.managesSections(L.layoutOf(id)), `${id} drives the sections`);
  }
  assert.equal(L.sidebarPlan("dock", {}).place, "bottom");
  assert.equal(L.sidebarPlan("split", {}).place, "split");
  assert.equal(L.managesSections(L.layoutOf("classic")), false, "Classic leaves them to their flags");
  // Split moves the work lists, never Sessions.
  assert.deepEqual(L.SPLIT_RIGHT, ["workflows", "keepers", "teams", "scratches"]);
  for (const id of L.SPLIT_RIGHT) assert.ok(L.viewOf(id), id);
});

test("Rail: Sessions always on the left, one right-hand view, switched from the rail", () => {
  const plan = (active) => L.sidebarPlan("rail", { active });
  const shown = (p) => p.views.filter((v) => v.shown).map((v) => v.id);
  assert.deepEqual(shown(plan("keepers")), ["sessions", "keepers"]);
  assert.equal(plan("keepers").rightView, "keepers");
  // Choosing Sessions (or nothing usable) keeps a right view on screen.
  assert.deepEqual(shown(plan("sessions")), ["sessions", "workflows"]);
  assert.deepEqual(shown(plan("nope")), ["sessions", "workflows"]);
  const p = plan("scratches");
  assert.equal(p.place, "split");
  assert.equal(p.rail, true);
  assert.equal(p.workspaceChips, false, "workspaces live in the rail");
  assert.equal(p.quickSettings, "popover");
  assert.equal(p.panels, "single");
  assert.ok(p.views.filter((v) => v.shown).every((v) => v.expanded && v.fill));
  // Split shows every view, so it has no right view to pick.
  assert.equal(L.sidebarPlan("split", { active: "keepers" }).rightView, null);
  assert.equal(L.sidebarPlan("topbar", { active: "keepers" }).rightView, null);
});

test("a view's side, and the rail icons lit for what is on screen", () => {
  assert.equal(L.sideOf("rail", "keepers"), "right");
  assert.equal(L.sideOf("rail", "sessions"), "left");
  assert.equal(L.sideOf("split", "workflows"), "right");
  assert.equal(L.sideOf("tabbed", "workflows"), "left", "only the split layouts have a right side");
  const rs = L.sidebarPlan("rail", { active: "keepers" });
  assert.deepEqual(L.railLit(rs), ["sessions", "keepers"]);
  assert.deepEqual(L.railLit(rs, { left: false }), ["keepers"], "a folded side lights nothing");
  assert.deepEqual(L.railLit(rs, { right: false }), ["sessions"]);
  assert.deepEqual(L.railLit(L.sidebarPlan("topbar", { active: "keepers" })), [], "Topbar's panel is not out");
  assert.deepEqual(L.railLit(L.sidebarPlan("topbar", { active: "keepers", panelOpen: true })), ["keepers"]);
});

test("every layout says where it sits and how its sections behave", () => {
  for (const l of L.LAYOUTS) {
    assert.ok(["left", "bottom", "split", "top"].includes(l.place), `${l.id}: place`);
    assert.ok(["collapsible", "one", "some", "all"].includes(l.sections), `${l.id}: sections`);
    // An overlay panel needs a rail to open it from.
    if (l.overlay) assert.ok(l.rail, `${l.id}: overlay without a rail`);
  }
  // The places are what make the layouts different; no two may share one shape.
  const shapes = L.LAYOUTS.map((l) => [l.place, l.sections, l.rail, !!l.tabs, l.overlay].join("/"));
  assert.equal(new Set(shapes).size, shapes.length, "two layouts with the same shape");
});

test("unknown layouts and views fall back instead of blanking the sidebar", () => {
  const p = L.sidebarPlan("nope", { active: "nope" });
  assert.equal(p.layout, L.DEFAULT_LAYOUT);
  assert.equal(p.active, "sessions");
  assert.equal(L.sidebarPlan("rail", { active: "nope" }).active, "sessions");
});

test("a saved sidebar naming a view this build lacks loads without it", () => {
  // gui-state.json written by another build may name a view this one lacks
  // anywhere a view id is kept: the Rail/Tabbed/Topbar view, the stack, its
  // sides and weights, and Classic's open flags. Each one drops it.
  const VIEWS = ["sessions", "workflows", "keepers", "teams", "scratches"];
  assert.equal(L.viewOf("gone"), null);
  assert.equal(L.sidebarPlan("tabbed", { active: "gone" }).active, "sessions");
  assert.equal(L.sidebarPlan("rail", { active: "gone" }).rightView, "workflows");
  assert.deepEqual(L.normalizeStack(["sessions", "gone", "workflows"]), ["sessions", "workflows"]);
  assert.deepEqual(L.normalizeStack(["gone"]), L.DEFAULT_STACK);
  assert.deepEqual(Object.keys(L.normalizeSides({ gone: "left", scratches: "left" })), VIEWS);
  assert.deepEqual(Object.keys(L.normalizeStackWeights({ gone: 3 })), VIEWS);
  const stacked = L.sidebarPlan("rail", { stack: true, stacked: ["gone", "sessions"], sides: { gone: "right" } });
  assert.deepEqual(stacked.stacked, ["sessions"]);
  assert.deepEqual(stacked.empty, { left: false, right: true });
  assert.deepEqual(L.stackMove(["sessions"], {}, "gone", "right"), { stacked: ["sessions"], sides: L.normalizeSides({}) });
  assert.deepEqual(L.stackToggle(["sessions"], "gone"), { stacked: ["sessions"], fold: null });
  const classic = L.sidebarPlan("classic", { open: { goneOpen: true, wfOpen: true } });
  assert.deepEqual(classic.views.map((v) => v.id), VIEWS);
});

test("a view turned off shows nowhere and keeps its place for when it is back", () => {
  const hidden = ["teams"];
  const shown = (plan) => plan.views.filter((v) => v.shown).map((v) => v.id);
  // Classic: the section is gone, whatever its open flag says.
  assert.deepEqual(shown(L.sidebarPlan("classic", { open: { teamsOpen: true }, hidden })), ["sessions", "workflows", "keepers", "scratches"]);
  assert.ok(shown(L.sidebarPlan("classic", { open: { teamsOpen: true } })).includes("teams"), "on, it is back");
  // One-view layouts: an active hidden view falls back.
  assert.equal(L.sidebarPlan("tabbed", { active: "teams", hidden }).active, "sessions");
  assert.equal(L.sidebarPlan("tabbed", { active: "teams" }).active, "teams");
  assert.equal(L.sidebarPlan("rail", { active: "teams", hidden }).rightView, "workflows");
  assert.equal(L.sidebarPlan("rail", { active: "teams" }).rightView, "teams");
  // Dock and Split show every view but the hidden one.
  assert.ok(!shown(L.sidebarPlan("dock", { hidden })).includes("teams"));
  assert.ok(shown(L.sidebarPlan("split", {})).includes("teams"));
  // Stacking: a stacked hidden view is skipped, and comes back when on.
  const opts = { stack: true, stacked: ["sessions", "teams"], sides: { teams: "right" } };
  const off = L.sidebarPlan("rail", { ...opts, hidden });
  assert.deepEqual(off.stacked, ["sessions"]);
  assert.deepEqual(off.empty, { left: false, right: true }, "nothing left on its side: the side hides");
  assert.deepEqual(L.sidebarPlan("rail", opts).stacked, ["sessions", "teams"]);
  assert.deepEqual(L.sidebarPlan("rail", { stack: true, stacked: ["teams"], hidden }).stacked, L.DEFAULT_STACK, "never an empty stack");
  // Unstacking a side's last shown view folds it, a hidden one beside it or not.
  assert.deepEqual(L.stackToggle(["sessions", "workflows", "teams"], "workflows", { hidden }), { stacked: ["sessions", "workflows", "teams"], fold: "right" });
  // Sessions is never hidden; the switchers leave hidden views out.
  assert.ok(shown(L.sidebarPlan("tabbed", { hidden: ["sessions"] })).includes("sessions"));
  assert.ok(!L.railItems("sessions", {}, hidden).some((i) => i.id === "teams"));
  assert.ok(L.railItems("sessions", {}).some((i) => i.id === "teams"));
});

test("workspace initials and rail badges", () => {
  assert.equal(L.workspaceInitials("Saturn Core", 0), "SC");
  assert.equal(L.workspaceInitials("main", 0), "MA");
  assert.equal(L.workspaceInitials("audit-logs", 0), "AL");
  assert.equal(L.workspaceInitials("  ", 4), "5");
  const items = L.railItems("keepers", { workflows: 3, keepers: 0 });
  assert.deepEqual(items.map((i) => i.id), L.SIDEBAR_VIEWS.map((v) => v.id));
  assert.equal(items.find((i) => i.id === "workflows").badge, 3);
  assert.equal(items.find((i) => i.id === "keepers").active, true);
});

test("every view's elements and every layout exist where app.js expects them", () => {
  const html = fs.readFileSync(path.join(__dirname, "..", "dist", "index.html"), "utf8");
  for (const v of L.SIDEBAR_VIEWS) {
    assert.ok(v.elements.includes(v.body), `${v.id}'s body is one of its elements`);
    assert.ok(v.min > 0, `${v.id} says how small it may get`);
    for (const id of [...v.elements, ...(v.resizer ? [v.resizer] : [])]) {
      assert.ok(html.includes(`id="${id}"`), `${v.id} owns #${id}, which index.html lacks`);
    }
  }
  // The setting offers exactly the catalogue.
  const select = html.slice(html.indexOf('id="set-layout"'), html.indexOf("</select>", html.indexOf('id="set-layout"')));
  for (const l of L.LAYOUTS) assert.ok(select.includes(`value="${l.id}"`), `${l.id} missing from the setting`);
  // The browser branch publishes the global app.js reads.
  const sandbox = { globalThis: {} };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "layout.js"), "utf8"), sandbox);
  assert.equal(typeof sandbox.SidebarLayout.sidebarPlan, "function");
});

test("retired layouts: Focus falls back to Classic, Flyout, Rail Split and Stack become Rail", () => {
  assert.deepEqual(L.LAYOUTS.map((l) => l.id), ["classic", "rail", "tabbed", "dock", "split", "topbar"]);
  assert.equal(L.layoutOf("stack").id, "rail");
  assert.equal(L.RETIRED_LAYOUTS.stack, "rail");
  assert.equal(L.layoutOf("railsplit").id, "rail");
  assert.equal(L.layoutOf("focus").id, "classic");
  assert.equal(L.layoutOf("flyout").id, "rail");
  assert.equal(L.sidebarPlan("flyout", {}).layout, "rail");
});

test("right panels: stacked in Classic, one at a time in Rail and Split, drawers in Topbar", () => {
  assert.equal(L.sidebarPlan("classic", {}).panels, "stack");
  assert.equal(L.sidebarPlan("rail", {}).panels, "single");
  assert.equal(L.sidebarPlan("split", {}).panels, "single", "beside a second sidebar, one panel is enough");
  assert.equal(L.sidebarPlan("topbar", {}).panels, "overlay");
  assert.deepEqual(L.rightPanelsAfterOpen("stack", ["files"], "details"), ["files", "details"]);
  assert.deepEqual(L.rightPanelsAfterOpen("single", ["files"], "details"), ["details"]);
  assert.deepEqual(L.rightPanelsAfterOpen("overlay", ["details"], "files"), ["files"]);
  assert.deepEqual(L.rightPanelsAfterOpen("stack", [], "files"), ["files"]);
  for (const l of L.LAYOUTS) assert.ok(["stack", "single", "overlay"].includes(l.panels), `${l.id} says how panels open`);
});

test("quick settings: a footer section in Classic, the rail's ⚙ popover in Rail and Topbar", () => {
  assert.equal(L.sidebarPlan("classic", {}).quickSettings, "footer");
  assert.equal(L.sidebarPlan("rail", {}).quickSettings, "popover");
  assert.equal(L.sidebarPlan("rail", { stack: true }).quickSettings, "popover");
  assert.equal(L.sidebarPlan("topbar", {}).quickSettings, "popover");
  // A rail layout without the popover would leave them under the open view.
  for (const l of L.LAYOUTS) assert.equal(l.quickSettings === "popover", l.rail, `${l.id}: popover iff rail`);
});

test("Tabbed: one view at a time like Rail, but switched by a tab strip beside the workspace chips", () => {
  const plan = L.sidebarPlan("tabbed", { active: "keepers", open: { wfOpen: true } });
  assert.equal(plan.rail, false);
  assert.equal(plan.viewTabs, true);
  assert.equal(plan.workspaceChips, true, "no rail, so the chips stay");
  assert.equal(plan.panel, true);
  assert.deepEqual(plan.views.filter((v) => v.shown).map((v) => v.id), ["keepers"]);
  assert.ok(plan.views.find((v) => v.id === "keepers").fill);
  assert.equal(plan.quickSettings, "footer");
  for (const id of ["classic", "rail", "dock", "split", "topbar"]) assert.equal(L.sidebarPlan(id, {}).viewTabs, false, id);
});

test("a row's name clips to its column whatever element it is built from", () => {
  const css = fs.readFileSync(path.join(__dirname, "..", "dist", "style.css"), "utf8");
  const rule = css.match(/\n\.session-name \{([^}]*)\}/);
  assert.ok(rule, ".session-name rule");
  assert.match(rule[1], /display: block;/, "an inline <span> name never ellipsizes and widens the row");
  assert.match(rule[1], /text-overflow: ellipsis;/);
});
