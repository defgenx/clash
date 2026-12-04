// node --test gui/tests/ — clash instances: the Machines view's and the phone
// page's pure model (gui/dist/remote-model.js).
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const m = require("../dist/remote-model.js");

const TOKEN = "ab".repeat(32);
const status = (extra = {}) => ({
  app: "clash",
  hostname: "studio",
  version: "1.2.3",
  pid: 1,
  startedAt: 0,
  now: 3 * 3600e3 + 5 * 60e3,
  sessionsRunning: 2,
  needsYou: 4,
  ...extra,
});

test("an address says who can reach it", () => {
  assert.equal(m.reachOf("http://127.0.0.1:7878/remote/"), "this-mac");
  assert.equal(m.reachOf("http://[::1]:9/remote/"), "this-mac");
  assert.equal(m.reachOf("http://100.70.1.2:7878/remote/"), "tailnet");
  assert.equal(m.reachOf("http://mac.tail1234.ts.net:7878/"), "tailnet");
  assert.equal(m.reachOf("http://100.200.1.2:7878/"), "network", "outside 100.64/10");
  assert.equal(m.reachOf("http://192.168.1.5:7878/remote/"), "network");
  assert.equal(m.reachOf("http://mac.local:7878/remote/"), "network");
});

test("a peer's terminal size is bounded before xterm allocates it", () => {
  assert.deepEqual(m.termSize({ cols: 120, rows: 40 }), { cols: 120, rows: 40 });
  assert.deepEqual(m.termSize({ cols: 1e9, rows: 1e9 }), { cols: 500, rows: 300 });
  assert.deepEqual(m.termSize({ cols: "80", rows: -3 }), { cols: 80, rows: 24 });
  assert.deepEqual(m.termSize(null), { cols: 80, rows: 24 });
});

test("pairing goes by address and code, the way the Rust side reads them", () => {
  assert.equal(m.parseOrigin("100.64.1.2:7878"), "http://100.64.1.2:7878");
  assert.equal(m.parseOrigin(" http://mac.tail.ts.net:7878/remote/#x "), "http://mac.tail.ts.net:7878");
  assert.equal(m.parseOrigin("https://h"), "https://h");
  assert.equal(m.parseOrigin("ftp://h"), null);
  assert.equal(m.parseOrigin("http://u:p@h:1"), null);
  assert.equal(m.parseOrigin(""), null);
  assert.equal(m.pairCode("424 242"), "424242");
  assert.equal(m.pairCode("42-42-42"), "424242");
  assert.equal(m.showCode("424242"), "424 242");
});

test("instances: local first and never stored, remote one per origin", () => {
  let list = [m.localInstance()];
  list = m.addInstance(list, { url: "http://b:1", token: "t1" });
  list = m.addInstance(list, { url: "http://a:1", token: "t2", name: "Alpha" });
  list = m.addInstance(list, { url: "http://b:1", token: "t3" });
  assert.equal(list.length, 3);
  assert.equal(list.find((i) => i.url === "http://b:1").token, "t3");
  assert.deepEqual(
    m.orderInstances(list).map((i) => i.kind + ":" + i.name),
    ["local:This machine", "remote:Alpha", "remote:b"]
  );
  assert.equal(m.instanceKey(list[0]), "local");
  assert.equal(m.instanceKey(list.find((i) => i.name === "b")), "http://b:1");

  const mem = new Map();
  const storage = { getItem: (k) => mem.get(k) || null, setItem: (k, v) => mem.set(k, v) };
  assert.ok(m.saveInstances(storage, list));
  const back = m.loadInstances(storage);
  assert.equal(back.length, 2, "the local instance is not persisted");
  assert.ok(back.every((i) => i.kind === "remote"));
  assert.deepEqual(m.removeInstance(list, "http://a:1").map((i) => i.url).sort(), ["", "http://b:1"]);
  // Storage that throws (private mode) is an empty list, never a crash.
  const broken = { getItem: () => { throw new Error("denied"); }, setItem: () => { throw new Error("denied"); } };
  assert.deepEqual(m.loadInstances(broken), []);
  assert.equal(m.saveInstances(broken, list), false);
});

test("a peer's status is untrusted: its numbers stay numbers", () => {
  const inst = { kind: "remote", name: "b", url: "http://b:1", token: TOKEN };
  const evil = '<img src=x onerror="alert(1)">';
  const p = m.recordPoll(
    null,
    { ok: true, status: status({ needsYou: evil, sessionsRunning: evil, startedAt: evil, now: {}, version: "9".repeat(80) }) },
    1,
  );
  const v = m.instanceView(inst, p, 1);
  assert.equal(v.needsYou, 0);
  assert.equal(typeof v.needsYou, "number");
  assert.equal(v.facts[2], "0 sessions running");
  assert.ok(v.facts[0].length <= 33, "a version string is bounded");
  assert.ok(!v.facts.join(" ").includes("<"));
});

test("connected, reconnecting, unreachable — from the polls alone", () => {
  const inst = { kind: "remote", name: "b", url: "http://b:1", token: TOKEN };
  const t0 = 1_000_000;
  let p = m.recordPoll(null, { ok: true, status: status() }, t0);
  let v = m.instanceView(inst, p, t0);
  assert.equal(v.state, "connected");
  assert.equal(v.name, "studio");
  assert.deepEqual(v.facts, ["v1.2.3", "up 3 h 5 min", "2 sessions running"]);
  assert.equal(v.needsYou, 4);
  assert.deepEqual(m.connectionIndicator(v), { state: "connected", text: "Connected to studio" });

  p = m.recordPoll(p, { error: "no answer" }, t0 + 5000);
  v = m.instanceView(inst, p, t0 + 5000);
  assert.equal(v.state, "reconnecting");
  assert.equal(m.connectionIndicator(v).state, "reconnecting");

  for (let i = 0; i < m.REMOTE_LOST_AFTER; i++) p = m.recordPoll(p, { error: "no answer" }, t0 + 120e3);
  v = m.instanceView(inst, p, t0 + 180e3);
  assert.equal(v.state, "unreachable");
  assert.equal(v.detail, "unreachable — last seen 3 min ago");
  assert.equal(v.needsYou, null, "a stale count is not shown as current");
  assert.equal(m.connectionIndicator(v).state, "lost");

  // A good answer clears everything.
  p = m.recordPoll(p, { ok: true, status: status() }, t0 + 200e3);
  assert.equal(m.instanceView(inst, p, t0 + 200e3).state, "connected");

  // Never answered; refused token; something that is not clash.
  assert.equal(m.instanceView(inst, m.recordPoll(null, { error: "x" }, 1), 1).detail, "unreachable — never answered");
  assert.equal(m.instanceView(inst, m.recordPoll(null, { unauthorized: true }, 1), 1).state, "unpaired");
  assert.equal(m.instanceView(inst, m.recordPoll(null, { ok: true, status: { app: "nginx" } }, 1), 1).state, "unreachable");
  assert.equal(m.instanceView(inst, null, 1).state, "checking");
  assert.deepEqual(m.connectionIndicator(null), { state: "none", text: "No instance paired" });
});

test("the local instance reads as this clash", () => {
  const v = m.instanceView(m.localInstance(), m.recordPoll(null, { ok: true, status: status() }, 1), 1);
  assert.equal(v.kind, "local");
  assert.equal(v.detail, "this clash");
  assert.equal(m.connectionIndicator(v).text, "studio · this clash");
});

test("the browser branch publishes every name the GUI and the phone page use", () => {
  const dist = path.join(__dirname, "..", "dist");
  const win = {};
  vm.runInNewContext(fs.readFileSync(path.join(dist, "remote-model.js"), "utf8"), { window: win });
  const app = fs.readFileSync(path.join(dist, "app.js"), "utf8");
  const page = fs.readFileSync(path.join(dist, "remote", "remote.js"), "utf8");
  for (const name of [
    "REMOTE_POLL_MS",
    "parseOrigin",
    "localInstance",
    "instanceKey",
    "orderInstances",
    "recordPoll",
    "instanceView",
  ]) {
    assert.ok(name in win, `${name} must be on window`);
    assert.ok(app.includes(name), `app.js is expected to use ${name}`);
  }
  for (const name of ["termSize", "addInstance", "removeInstance", "loadInstances", "saveInstances", "recordPoll", "instanceView", "connectionIndicator", "lookVars", "usedColumns", "termScale", "sessionSections", "dockSignature"]) {
    assert.ok(name in win, `${name} must be on window`);
    assert.ok(page.includes(name), `remote.js is expected to use ${name}`);
  }
  const html = fs.readFileSync(path.join(dist, "index.html"), "utf8");
  assert.ok(html.indexOf("remote-model.js") > 0 && html.indexOf("remote-model.js") < html.indexOf('src="app.js"'));
  const phone = fs.readFileSync(path.join(dist, "remote", "index.html"), "utf8");
  for (const s of ["attention.js", "remote-model.js", "remote.js"]) assert.ok(phone.includes(`src="${s}"`), s);
  assert.ok(phone.indexOf("attention.js") < phone.indexOf('src="remote.js"'));
});

test("the phone page never puts the token in a URL", () => {
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  assert.match(page, /Authorization: `Bearer \$\{machine\.token\}`/);
  assert.doesNotMatch(page, /[?&]token=/);
  // The pairing fragment is dropped from the address bar once read.
  assert.match(page, /history\.replaceState\(null, "", location\.pathname\)/);
});

test("a prompt's options become buttons, and every answer takes a second tap", () => {
  const prompt = { question: "Proceed?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }, { key: "x", label: "bad" }] };
  assert.deepEqual(m.choiceButtons(prompt).map((b) => [b.key, b.label, b.confirm]), [
    ["1", "1 · Yes", true],
    ["2", "2 · No", true],
  ]);
  assert.deepEqual(m.choiceButtons(null), []);
  // Keys that answer or interrupt confirm; moving the selection doesn't.
  const bar = Object.fromEntries(m.KEY_BAR.map((k) => [k.key, k.confirm]));
  assert.deepEqual(bar, { up: false, down: false, "shift-tab": false, enter: true, esc: true, "ctrl-c": true });
});

test("a confirming button arms on the first tap and sends on a second one in time", () => {
  const yes = { key: "1", confirm: true };
  const first = m.tapButton(yes, null, "c1", 1000);
  assert.equal(first.do, "arm");
  assert.equal(m.tapButton(yes, first.armed, "c1", 1000 + m.ARM_MS - 1).do, "send");
  assert.equal(m.tapButton(yes, first.armed, "c1", 1000 + m.ARM_MS).do, "arm", "too late: arms again");
  assert.equal(m.tapButton(yes, first.armed, "c2", 1500).do, "arm", "another button never fires the armed one");
  assert.equal(m.tapButton({ key: "up", confirm: false }, null, "up", 0).do, "send");
});

test("the screen shows its last rows without the blank ones below the prompt", () => {
  assert.deepEqual(m.screenTail(["a", "b", "", "  "]), ["a", "b"]);
  assert.deepEqual(m.screenTail(["1", "2", "3"], 2), ["2", "3"]);
  assert.deepEqual(m.screenTail(null), []);
  assert.match(m.actionError(403), /Allow actions/);
  assert.match(m.actionError(404), /gone/);
  assert.match(m.actionError(502), /isn't running/);
});

test("the phone paints itself with the desktop's look, and nothing else", () => {
  const look = { vars: { "--bg": "#141414", "--accent": "#e8a33d", color: "red", "--x": "red; } body { display:none" } };
  assert.deepEqual(m.lookVars(look), [["--bg", "#141414"], ["--accent", "#e8a33d"]]);
  assert.deepEqual(m.lookVars(null), []);
});

test("a session's terminal fits the columns in use, readable, and pinches in bounds", () => {
  const box = "╭" + "─".repeat(118) + "╮";
  const lines = ["  ⏺ Done: 3 files changed", "│ > fix the tests" + " ".repeat(102) + "│", box, "", "   "];
  assert.equal(m.usedColumns(lines, 120), 40, "rules and borders don't widen it; at least 40");
  assert.equal(m.usedColumns(["x".repeat(70)], 120), 71);
  assert.equal(m.usedColumns(["x".repeat(200)], 120), 120);
  assert.equal(m.usedColumns([], 30), 30, "a narrow terminal is used whole");
  // Fit: the used width fills the box…
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 1000, usedWidth: 500, fontSize: 13 }), 0.8);
  // …but never below a readable glyph (7.5px of 13), nor past 1.6×.
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 2000, usedWidth: 2000, fontSize: 13 }), 7.5 / 13);
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 200, usedWidth: 100, fontSize: 13 }), 1.6);
  // A pinch: from the whole grid (no smaller than 4px glyphs) to 3×.
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 800, usedWidth: 300, fontSize: 13, zoom: 0.1 }), 0.5);
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 4000, usedWidth: 300, fontSize: 13, zoom: 0.01 }), 4 / 13);
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 800, usedWidth: 300, fontSize: 13, zoom: 9 }), 3);
  assert.equal(m.termScale({ boxWidth: 400, fullWidth: 800, usedWidth: 300, fontSize: 13, zoom: 1.25 }), 1.25);
  assert.equal(m.termScale({ boxWidth: 0, fullWidth: 800 }), 1);
});

test("the phone's sidebar lists sessions in the desktop's sections and order", () => {
  const { sectionOf } = require("../dist/status-info.js");
  const rows = [
    { id: "a", status: "done" },
    { id: "b", is_running: true, status: "Waiting" },
    { id: "c", status: "idle" },
    { id: "d", status: "Errored" },
  ];
  assert.deepEqual(
    m.sessionSections(rows, sectionOf).map((g) => [g.label, g.rows.map((r) => r.id)]),
    [["ACTIVE", ["b"]], ["FAILED", ["d"]], ["STASHED", ["c"]], ["DONE", ["a"]]]
  );
});

test("the phone page is the desktop's look: its stylesheet, tokens and components", () => {
  const dir = path.join(__dirname, "..", "dist");
  const html = fs.readFileSync(path.join(dir, "remote", "index.html"), "utf8");
  const page = fs.readFileSync(path.join(dir, "remote", "remote.js"), "utf8");
  // The desktop's own stylesheet, status vocabulary and terminal — never a copy.
  for (const s of ['href="style.css"', 'href="xterm.css"', 'src="status-info.js"', 'src="wf-decisions.js"', 'src="xterm.js"'])
    assert.ok(html.includes(s), s);
  // No palette of its own: every colour in the phone CSS is a desktop token.
  const css = html.split("<style>")[1].split("</style>")[0];
  assert.doesNotMatch(css, /:[^;{}]*#[0-9a-f]{3,8}\b/i, "no hex colour in the phone CSS");
  assert.doesNotMatch(css, /rgba?\(/, "no literal colour in the phone CSS");
  assert.doesNotMatch(css, /prefers-color-scheme/, "the Mac's theme decides, not the phone's");
  // It applies the desktop's pushed look and draws rows with the desktop's classes.
  assert.match(page, /\/api\/appearance/);
  assert.match(page, /lookVars\(/);
  for (const cls of ["session-item", "status-ring", "status-label", "section-label", "inbox-row", "wf-decision-option", "mx-card"])
    assert.ok(page.includes(cls), cls);
  // The desktop pushes its look on every theme or terminal-font change.
  const app = fs.readFileSync(path.join(dir, "app.js"), "utf8");
  assert.match(app, /function applyTheme[\s\S]*?pushRemoteAppearance\(\);\n\}/);
  assert.match(app, /function applyTermOption[\s\S]*?pushRemoteAppearance\(\);/);
});

test("with typing allowed the key bar is a keyboard: the keys a phone lacks, none waits for a second tap", () => {
  const { keyBar, typedBatches, KEY_BAR } = require("../dist/remote-model.js");
  assert.equal(keyBar(false), KEY_BAR);
  const keys = keyBar(true);
  assert.ok(keys.every((k) => k.confirm === false));
  for (const k of ["esc", "tab", "left", "right", "ctrl-d"]) assert.ok(keys.some((x) => x.key === k), k);
  // The phone keyboard has its own: no duplicates on the bar.
  for (const k of ["enter", "backspace"]) assert.ok(!keys.some((x) => x.key === k), k);
  // Every key the bar offers is one the server knows.
  const rs = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "..", "src", "application", "remote.rs"), "utf8");
  for (const k of keys) assert.ok(rs.includes(`"${k.key}" => b`), `${k.key} is not a server key`);
  assert.deepEqual(typedBatches(["l", "s", "\r"]), ["ls\r"]);
  assert.deepEqual(typedBatches(["abcdef"], 4), ["abcd", "ef"]);
  assert.deepEqual(typedBatches([]), []);
});

test("a dock row is rebuilt only when what it shows changes", () => {
  const keys = m.keyBar(true);
  const base = { typing: true, followOpen: false, armed: null };
  assert.equal(m.dockSignature(keys, base), m.dockSignature(m.keyBar(true), { ...base }), "a new screen alone: same row");
  assert.notEqual(m.dockSignature(keys, base), m.dockSignature(m.keyBar(false), { ...base, typing: false }), "typing mode");
  assert.notEqual(m.dockSignature(keys, base), m.dockSignature(keys, { ...base, followOpen: true }), "the follow-up opened");
  assert.notEqual(m.dockSignature(keys, base), m.dockSignature(keys, { ...base, armed: "key-esc" }), "a button armed");
  const prompt = (q, label) => m.choiceButtons({ question: q, choices: [{ key: "1", label }] });
  assert.notEqual(m.dockSignature(prompt("Go?", "Yes"), { question: "Go?" }), m.dockSignature(prompt("Go?", "Yes, always"), { question: "Go?" }));
  assert.equal(m.dockSignature(null), m.dockSignature([]));
});

test("the session view keeps its buttons, its keyboard and its typing mode in step", () => {
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  const render = page.slice(page.indexOf("function renderSession()"), page.indexOf("function measureDock()"));
  // Every rebuild of a dock row sits behind its signature.
  for (const [row, sig] of [["parts.keys.replaceChildren", "parts.keySig !== keySig"], ["parts.choices.replaceChildren", "parts.choiceSig !== choiceSig"]]) {
    assert.ok(render.includes(row), row);
    assert.ok(render.indexOf(sig) >= 0 && render.indexOf(sig) < render.indexOf(row), `${row} only when ${sig}`);
  }
  assert.match(render, /disableStdin = !typing\(\)/, "typing turned on or off reaches the open terminal");
  const tap = page.slice(page.indexOf("box.onclick = () => {"), page.indexOf("wirePinch(box);"));
  assert.match(tap, /r-keyboard/, "a focused terminal with no keyboard up takes the focus again");
  assert.match(tap, /textarea\.blur\(\)[\s\S]*term\.t\.focus\(\)/);
});

test("a phone that sized a session always gives the desktop its size back", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "..", "dist", "app.js"), "utf8");
  // Leaving the session, or the page going to the background, releases it.
  assert.match(page, /function open\(next\) \{\n    if \(view\.kind === "session" && \(next\.kind !== "session" \|\| next\.id !== view\.id\)\) releaseFit\(\);/);
  assert.match(page, /if \(document\.visibilityState !== "visible"\) return releaseFit\(\);/);
  assert.match(page, /\{ release: true \}/);
  // It only ever asks while it may act, for a running session.
  assert.match(page, /if \(!fitOn \|\| !actionsOn\(\) \|\| view\.kind !== "session" \|\| !parts\) return;/);
  // The desktop takes it back when its terminal gets the focus.
  assert.match(app, /term\.textarea\.addEventListener\("focus", \(\) => invoke\("resize_session"/);
});
