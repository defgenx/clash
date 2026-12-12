// node --test gui/tests/ — zero-dependency tests for workspace session
// ownership across conversation renames.
//
// Claude conversation ids move: `/clear` re-keys the registry via the status
// hook, and `claude --resume` forks into a new transcript that
// `heal_registry_forks` folds into the registry at startup. If a workspace's
// ownership list doesn't follow, the stale id is pruned as dead and the current
// id shows up under UNASSIGNED — a session the user never launched, reappearing
// on every relaunch. These are the two guards against that.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const {
  persistedSessionIds,
  remapWorkspaceIds,
  ownershipTransfers,
  pruneOwnership,
  moveTabToWorkspace,
  mainWorkspaceIndex,
  clashSessionClaims,
  keeperSessionClaims,
  keepersWorkspaceIndex,
  startedSessionClaims,
  workspaceNamed,
} = require("../dist/ws-ownership.js");

test("every session clash started finds a workspace; others stay unassigned", () => {
  const workspaces = [
    { name: "Audit logs", sessions: ["view:workflow:audit/x", "k1"] },
    { name: "main", sessions: ["a"] },
    { name: "Ops", sessions: ["k2", "k3"] },
  ];
  const sessions = [
    { id: "a", registered: true, project: "clash" },
    { id: "k1", registered: true, project: "k8s" },
    { id: "k2", registered: true, project: "k8s" },
    { id: "k3", registered: true, project: "k8s" },
    { id: "r27", registered: true, workflow_item: "audit/x", project: "audit" },
    { id: "lost", registered: true, workflow_item: "gone/y", project: "gone" },
    { id: "neon", registered: true, project: "k8s" },
    { id: "wt", registered: true, project: "k8s-wt", worktree_project: "k8s" },
    { id: "outside", project: "k8s" },
    { id: "wild", registered: true, source: "Wild", project: "k8s" },
    { id: "kp", registered: true, keeper: "ci" },
    { id: "ks", registered: true, started_by: "keeper:ci" },
    { id: "ins", registered: true, started_by: "insights" },
  ];
  const home = (key) => (key === "audit/x" ? 0 : -1);
  assert.deepEqual(startedSessionClaims(sessions, workspaces, home), [
    ["r27", 0],
    ["lost", 1],
    ["neon", 2],
    ["wt", 2],
  ], "item home, else the project's workspace, else main; outside, wild, keeper and Insights rows stay");
  assert.deepEqual(
    startedSessionClaims([{ id: "n", registered: true, workflow_item: "audit/x" }], workspaces, () => 7),
    [["n", 1]],
    "an index past the list is no home"
  );
  const tie = [{ name: "x", sessions: ["p"] }, { name: "main", sessions: [] }, { name: "y", sessions: ["q"] }];
  const rows = [{ id: "p", project: "k" }, { id: "q", project: "k" }, { id: "n", registered: true, project: "k" }];
  assert.deepEqual(startedSessionClaims(rows, tie), [["n", 0]], "a tie goes to the first workspace");
  assert.deepEqual(startedSessionClaims(rows, []), [], "no workspace, no claim");
  assert.deepEqual(
    startedSessionClaims(
      [{ id: "m", registered: true, project: "k8s", started_by: "team:a" }],
      workspaces
    ),
    [["m", 1]],
    "a team member goes where its lead is, whatever its project"
  );
});

test("a device's session is filed in the workspace it named, else the fallback", () => {
  const workspaces = [{ name: "main" }, { name: "Saturn Core" }];
  assert.equal(workspaceNamed(workspaces, "saturn core ", 0), 1);
  assert.equal(workspaceNamed(workspaces, "Elsewhere", 0), 0);
  assert.equal(workspaceNamed(workspaces, null, 1), 1);
});

// Mirrors app.js's isRealSessionId.
const isSessionId = (id) =>
  !!id &&
  !id.startsWith("browser-") &&
  !id.startsWith("shellterm-") &&
  !id.startsWith("view:");

test("collects ids from panes AND ownership, deduped", () => {
  const wss = [
    { panes: ["a", null, "b"], sessions: ["a", "c"] },
    { panes: ["d"], sessions: ["d", "e"] },
  ];
  assert.deepEqual(persistedSessionIds(wss, isSessionId).sort(), [
    "a",
    "b",
    "c",
    "d",
    "e",
  ]);
});

test("skips synthetic pane keys and empty slots", () => {
  const wss = [
    {
      panes: [null, "browser-1", "shellterm-7", "view:wfboard", "real"],
      sessions: ["real", "shellterm-7"],
    },
  ];
  assert.deepEqual(persistedSessionIds(wss, isSessionId), ["real"]);
});

test("an owned-but-closed session is still collected", () => {
  // The regression: ownership-only ids were left out, so a session with no open
  // pane never got resolved forward.
  const wss = [{ panes: [null], sessions: ["owned-not-open"] }];
  assert.deepEqual(persistedSessionIds(wss, isSessionId), ["owned-not-open"]);
});

test("remap moves both panes and ownership", () => {
  const wss = [{ panes: ["old", null], sessions: ["old", "other"] }];
  assert.equal(remapWorkspaceIds(wss, new Map([["old", "new"]])), true);
  assert.deepEqual(wss[0].panes, ["new", null]);
  assert.deepEqual(wss[0].sessions, ["new", "other"]);
});

test("remap dedupes when two persisted ids collapse onto one session", () => {
  // Pre-fork id and current id both owned — the rename must not leave a dupe.
  const wss = [{ panes: ["pre"], sessions: ["pre", "cur"] }];
  remapWorkspaceIds(wss, new Map([["pre", "cur"]]));
  assert.deepEqual(wss[0].sessions, ["cur"]);
  assert.deepEqual(wss[0].panes, ["cur"]);
});

test("remap reports no change for an empty or identity map", () => {
  const wss = [{ panes: ["a"], sessions: ["a"] }];
  assert.equal(remapWorkspaceIds(wss, new Map()), false);
  assert.equal(remapWorkspaceIds(wss, null), false);
  assert.deepEqual(wss[0].sessions, ["a"]);
});

test("transfer accepts a rename that lands on a listed, unowned session", () => {
  const moved = ownershipTransfers(["old"], ["new"], new Set(["new"]), ["old"]);
  assert.deepEqual([...moved], [["old", "new"]]);
});

test("transfer refuses a target missing from the session list", () => {
  // Genuinely dead: the registry still knows a lineage but nothing is listed.
  const moved = ownershipTransfers(["old"], ["new"], new Set(), ["old"]);
  assert.equal(moved.size, 0);
});

test("transfer refuses a target another workspace already owns", () => {
  const moved = ownershipTransfers(["old"], ["new"], new Set(["new"]), ["new"]);
  assert.equal(moved.size, 0);
});

test("transfer never hands the same target to two vanished ids", () => {
  const moved = ownershipTransfers(
    ["oldA", "oldB"],
    ["same", "same"],
    new Set(["same"]),
    []
  );
  assert.deepEqual([...moved], [["oldA", "same"]]);
});

test("transfer passes through unresolved ids untouched", () => {
  // resolve_session_ids echoes unknown ids back unchanged.
  const moved = ownershipTransfers(["ghost"], ["ghost"], new Set(["ghost"]), []);
  assert.equal(moved.size, 0);
});

test("transfer tolerates a failed resolve (null)", () => {
  const moved = ownershipTransfers(["old"], null, new Set(["new"]), []);
  assert.equal(moved.size, 0);
});

test("prune transfers renamed sessions and drops dead ones", () => {
  const wss = [{ panes: [null], sessions: ["renamed", "dead", "alive"] }];
  const changed = pruneOwnership(
    wss,
    new Set(["renamed", "dead"]),
    new Map([["renamed", "current"]])
  );
  assert.equal(changed, true);
  assert.deepEqual(wss[0].sessions, ["current", "alive"]);
});

test("prune leaves untouched workspaces alone", () => {
  const wss = [{ panes: [null], sessions: ["a"] }, { panes: [null], sessions: ["b"] }];
  assert.equal(pruneOwnership(wss, new Set(["zzz"]), new Map()), false);
  assert.deepEqual(wss[0].sessions, ["a"]);
  assert.deepEqual(wss[1].sessions, ["b"]);
});

test("prune keeps ownership in the workspace that held the old id", () => {
  const wss = [
    { panes: [null], sessions: ["old"] },
    { panes: [null], sessions: ["untouched"] },
  ];
  pruneOwnership(wss, new Set(["old"]), new Map([["old", "new"]]));
  assert.deepEqual(wss[0].sessions, ["new"]);
  assert.deepEqual(wss[1].sessions, ["untouched"]);
});

test("prune keeps an id `keep` holds, beside its transfer target", () => {
  const wss = [{ panes: ["open"], sessions: ["open", "openDead", "closed"] }];
  const keep = (id) => id === "open" || id === "openDead";
  pruneOwnership(wss, new Set(["open", "openDead", "closed"]), new Map([["open", "new"]]), keep);
  assert.deepEqual(wss[0].sessions, ["open", "new", "openDead"]);
});

test("prune reports no change when every gone id is kept", () => {
  const wss = [{ panes: ["a"], sessions: ["a"] }];
  assert.equal(pruneOwnership(wss, new Set(["a"]), new Map(), () => true), false);
});

test("full reopen scenario: resumed session stays in its workspace", () => {
  // Session "pre" was owned but closed; a resume forked it to "post", which the
  // backend healed into the registry. On reopen list_sessions reports "post".
  const wss = [{ name: "main", panes: ["open"], sessions: ["open", "pre"] }];
  const saved = persistedSessionIds(wss, isSessionId);
  const resolved = saved.map((id) => (id === "pre" ? "post" : id));
  const remap = new Map();
  saved.forEach((id, i) => {
    if (resolved[i] !== id) remap.set(id, resolved[i]);
  });
  remapWorkspaceIds(wss, remap);
  // "post" is owned by main, so it never renders under UNASSIGNED.
  assert.deepEqual(wss[0].sessions, ["open", "post"]);
  assert.equal(wss[0].sessions.includes("pre"), false);
});

test("transfer follows a live row back to its older PTY id", () => {
  // Ownership moved old → new on a one-tick flip; the row is listed as `old`
  // again. `new` resolves to itself and `old` resolves to `new`: same session.
  const moved = ownershipTransfers(
    ["new"],
    ["new"],
    new Set(["old"]),
    ["new"],
    ["old"],
    ["new"]
  );
  assert.deepEqual([...moved], [["new", "old"]]);
});

test("transfer never claims an unowned row of a different session", () => {
  const moved = ownershipTransfers(
    ["mine"],
    ["mine"],
    new Set(["other"]),
    ["mine"],
    ["other"],
    ["other"]
  );
  assert.equal(moved.size, 0);
});

// ── moveTabToWorkspace: the user's own reassignment of a tab ──

test("moving a tab transfers ownership and empties its old pane", () => {
  const wss = [
    { panes: ["a", "b"], focused: 0, sessions: ["a", "b"] },
    { panes: [null], focused: 0, sessions: [] },
  ];
  assert.equal(moveTabToWorkspace(wss, "a", 1), true);
  assert.deepEqual(wss[0], { panes: [null, "b"], focused: 0, sessions: ["b"] });
  assert.deepEqual(wss[1], { panes: ["a"], focused: 0, sessions: ["a"] });
});

test("an unowned tab (browser, view) becomes owned by the target only", () => {
  const wss = [
    { panes: ["view:inbox"], focused: 0, sessions: [] },
    { panes: [null], focused: 0, sessions: [] },
  ];
  moveTabToWorkspace(wss, "view:inbox", 1);
  assert.deepEqual(wss[0].panes, [null]);
  assert.deepEqual(wss[1].sessions, ["view:inbox"]);
});

test("the target fills its focused pane, else the first empty, else replaces focus", () => {
  const empty = [{ panes: [], sessions: [] }, { panes: ["x", null, null], focused: 2, sessions: [] }];
  moveTabToWorkspace(empty, "a", 1);
  assert.deepEqual(empty[1].panes, ["x", null, "a"]);
  assert.equal(empty[1].focused, 2);

  const firstEmpty = [{ panes: [], sessions: [] }, { panes: ["x", null], focused: 0, sessions: [] }];
  moveTabToWorkspace(firstEmpty, "a", 1);
  assert.deepEqual(firstEmpty[1].panes, ["x", "a"]);
  assert.equal(firstEmpty[1].focused, 1);

  const full = [{ panes: [], sessions: [] }, { panes: ["x", "y"], focused: 1, sessions: [] }];
  moveTabToWorkspace(full, "a", 1);
  assert.deepEqual(full[1].panes, ["x", "a"]);
});

test("a tab already shown in the target only gains focus", () => {
  const wss = [{ panes: ["a"], focused: 0, sessions: [] }, { panes: ["a", "b"], focused: 1, sessions: [] }];
  moveTabToWorkspace(wss, "a", 1);
  assert.deepEqual(wss[1].panes, ["a", "b"]);
  assert.equal(wss[1].focused, 0);
  assert.deepEqual(wss[1].sessions, ["a"]);
});

test("follows() carries a session's own view tabs out of other panes", () => {
  const wss = [
    { panes: ["a", "view:subs:a", "view:subs:b"], focused: 0, sessions: ["a"] },
    { panes: [null], focused: 0, sessions: [] },
  ];
  moveTabToWorkspace(wss, "a", 1, { follows: (p) => p === "view:subs:a" });
  assert.deepEqual(wss[0].panes, [null, null, "view:subs:b"]);
});

test("place: false only reassigns ownership (a closed session)", () => {
  const wss = [
    { panes: ["x"], focused: 0, sessions: ["a", "x"] },
    { panes: ["y"], focused: 0, sessions: ["y"] },
  ];
  moveTabToWorkspace(wss, "a", 1, { place: false });
  assert.deepEqual(wss[0].sessions, ["x"]);
  assert.deepEqual(wss[1], { panes: ["y"], focused: 0, sessions: ["y", "a"] });
});

test("along ids change owner with the tab and leave their old panes", () => {
  // A workflow tab takes every agent session of its item, open or stashed.
  const wss = [
    { panes: ["view:workflow:p/s", "agent-1"], focused: 0, sessions: ["view:workflow:p/s", "agent-1", "agent-2", "x"] },
    { panes: ["y"], focused: 0, sessions: ["y", "agent-2"] },
  ];
  moveTabToWorkspace(wss, "view:workflow:p/s", 1, { along: ["agent-1", "agent-2"] });
  assert.deepEqual(wss[0], { panes: [null, null], focused: 0, sessions: ["x"] });
  assert.deepEqual(wss[1].panes, ["view:workflow:p/s"]);
  assert.deepEqual(wss[1].sessions, ["y", "agent-2", "view:workflow:p/s", "agent-1"]);
});

test("an unknown target workspace changes nothing", () => {
  const wss = [{ panes: ["a"], focused: 0, sessions: ["a"] }];
  assert.equal(moveTabToWorkspace(wss, "a", 3), false);
  assert.deepEqual(wss[0], { panes: ["a"], focused: 0, sessions: ["a"] });
});

test("the main workspace is the one named main, else the first", () => {
  assert.equal(mainWorkspaceIndex([{ name: "Saturn" }, { name: " Main " }]), 1);
  assert.equal(mainWorkspaceIndex([{ name: "Saturn" }, { name: "Hydra" }]), 0);
  assert.equal(mainWorkspaceIndex([]), 0);
});

test("an Insights analyst nobody owns is claimed; one the user moved stays", () => {
  const sessions = [
    { id: "a", started_by: "insights", source: "Daemon" },
    { id: "b", started_by: "insights", source: "Unknown" },
    { id: "c", started_by: "keeper:ci", source: "Daemon" },
    { id: "d", source: "Daemon" },
    { id: "e", started_by: "insights", source: "Wild" },
  ];
  const workspaces = [{ name: "main", sessions: [] }, { name: "Hydra", sessions: ["b"] }];
  assert.deepEqual(clashSessionClaims(sessions, workspaces), ["a"]);
  assert.deepEqual(clashSessionClaims(null, workspaces), []);
});

test("keepers' sessions and the sessions they started go to the Keepers workspace, unless one was moved", () => {
  const sessions = [
    { id: "k", keeper: "ci", source: "Daemon" },
    { id: "r1", started_by: "keeper:ci", source: "Daemon" },
    { id: "r2", started_by: "keeper:ci", source: "Unknown" },
    { id: "mine", source: "Daemon" },
    { id: "an", started_by: "insights", source: "Daemon" },
    { id: "w", keeper: "ci", source: "Wild" },
  ];
  const workspaces = [{ name: "main", sessions: ["r2"] }, { name: " keepers ", sessions: [] }];
  assert.deepEqual(keeperSessionClaims(sessions, workspaces), ["k", "r1"]);
  assert.deepEqual(keeperSessionClaims(null, workspaces), []);
  assert.equal(keepersWorkspaceIndex(workspaces), 1, "found by name, wherever it sits");
  assert.equal(keepersWorkspaceIndex([{ name: "main", sessions: [] }]), -1);
});
