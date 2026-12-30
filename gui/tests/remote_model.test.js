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
  assert.equal(m.reachOf("http://127.0.0.1:7878/remote/"), "this-machine");
  assert.equal(m.reachOf("http://[::1]:9/remote/"), "this-machine");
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

test("a history answer is bounded before xterm allocates its rows", () => {
  assert.deepEqual(m.historyView({ ansi: "eA==", rows: 3, total: 900, cols: 45 }), { ansi: "eA==", rows: 3, total: 900, cols: 45 });
  assert.deepEqual(m.historyView({ ansi: "eA==", rows: 1e9, total: 1e9, cols: 1e9 }), { ansi: "eA==", rows: 10000, total: 10000, cols: 500 });
  // No bytes, no rows; a total under the rows sent is the rows sent.
  assert.deepEqual(m.historyView({ rows: 50, total: 9 }), { ansi: "", rows: 0, total: 9, cols: 80 });
  assert.deepEqual(m.historyView({ ansi: "eA==", rows: 50, total: 9, cols: 80 }).total, 50);
  assert.deepEqual(m.historyView(null), { ansi: "", rows: 0, total: 0, cols: 80 });
});

test("the scrollback is asked for whole, a page at a time, and kept up with the screen", () => {
  const at = { now: 10000, nearLatest: true, nearTop: false };
  // Nothing loaded yet: the first page.
  assert.deepEqual(m.historyAsk(null, at), { rows: m.HISTORY_PAGE, inMs: 0 });
  const h = { want: 500, rows: 500, total: 3000, at: 9000, stale: false, busy: false, gone: false };
  // Up to date: nothing.
  assert.equal(m.historyAsk(h, at), null);
  // Near the top of what is loaded, with more above: twice as many rows.
  assert.deepEqual(m.historyAsk(h, { ...at, nearLatest: false, nearTop: true }), { rows: 1000, inMs: 0 });
  assert.deepEqual(m.historyAsk({ ...h, want: 8000, rows: 8000, total: 10000 }, { ...at, nearTop: true }), { rows: 10000, inMs: 0 });
  // Everything loaded: the top is the top.
  assert.equal(m.historyAsk({ ...h, total: 500 }, { ...at, nearTop: true }), null);
  // The screen moved on: the same rows again, once HISTORY_EVERY_MS has passed.
  assert.deepEqual(m.historyAsk({ ...h, stale: true }, at), { rows: 500, inMs: 1000 });
  assert.deepEqual(m.historyAsk({ ...h, stale: true, at: 7000 }, at), { rows: 500, inMs: 0 });
  // ...but not under someone reading further up, whose text it would move.
  assert.equal(m.historyAsk({ ...h, stale: true }, { ...at, nearLatest: false }), null);
  // One request at a time, and none to a machine without the route.
  assert.equal(m.historyAsk({ ...h, busy: true }, { ...at, nearTop: true }), null);
  assert.equal(m.historyAsk({ ...h, gone: true }, { ...at, nearTop: true }), null);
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
  const app = require("./app-src").appSource();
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
  for (const name of ["termSize", "addInstance", "removeInstance", "loadInstances", "saveInstances", "recordPoll", "instanceView", "connectionIndicator", "lookVars", "usedColumns", "termScale", "dockSignature"]) {
    assert.ok(name in win, `${name} must be on window`);
    assert.ok(page.includes(name), `remote.js is expected to use ${name}`);
  }
  const html = fs.readFileSync(path.join(dist, "index.html"), "utf8");
  assert.ok(html.indexOf("remote-model.js") > 0 && html.indexOf("remote-model.js") < html.indexOf('src="app/'));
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
  // Options without numbers go with the prompt they were read from.
  assert.ok(m.choiceButtons(prompt).every((b) => !("shown" in b)));
  const walk = { ...prompt, walk: true };
  assert.ok(m.choiceButtons(walk).every((b) => b.shown === walk));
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
  assert.deepEqual(m.lookVars({ vars: { "--fx-back": "x".repeat(m.LOOK_VAR_MAX) } }), []);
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
  const app = require("./app-src").appSource();
  assert.match(app, /function applyTheme[\s\S]*?pushRemoteAppearance\(\);\n\}/);
  assert.match(app, /function applyTermOption[\s\S]*?pushRemoteAppearance\(\);/);
});

test("an installed iPhone app's top edge is a solid fill, never iOS's blur", () => {
  const html = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "index.html"), "utf8");
  // black-translucent puts the page under the bar, where iOS 26 blurs it.
  assert.match(html, /name="apple-mobile-web-app-status-bar-style" content="default"/);
  // The band WebKit's hit test lands on first, on every screen: the body's first child.
  assert.match(html, /<body class="remote">\s*<div id="r-top-edge" aria-hidden="true"><\/div>/);
  const rule = html.match(/#r-top-edge \{([^}]*)\}/)[1];
  for (const d of [/position: fixed/, /top: 0; left: 0; right: 0/, /height: 12px/, /z-index: 2147483647/, /pointer-events: none/, /background-color: var\(--bg-sidebar\)/, /(^|[^-])background-clip: text/])
    assert.match(rule, d);
  assert.doesNotMatch(rule, /backdrop-filter|opacity|visibility/);
});

test("with typing allowed the key bar drives the terminal: the keys a message cannot type, none waits for a second tap", () => {
  const { keyBar, KEY_BAR } = require("../dist/remote-model.js");
  assert.equal(keyBar(false), KEY_BAR);
  const keys = keyBar(true);
  assert.ok(keys.every((k) => k.confirm === false));
  // The composer sends text, then Enter; Enter, Backspace and the arrows
  // are keys of their own, for menus and for what a message cannot undo.
  for (const k of ["esc", "enter", "backspace", "tab", "up", "down", "left", "right", "ctrl-c", "ctrl-d"]) assert.ok(keys.some((x) => x.key === k), k);
  assert.equal(new Set(keys.map((k) => k.key)).size, keys.length, "no key twice");
  // Every key the bar offers is one the server knows.
  const rs = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "..", "src", "application", "remote.rs"), "utf8");
  for (const k of keys) assert.ok(rs.includes(`"${k.key}" => b`), `${k.key} is not a server key`);
});

test("a dock row is rebuilt only when what it shows changes", () => {
  const keys = m.keyBar(true);
  const base = { typing: true, armed: null };
  assert.equal(m.dockSignature(keys, base), m.dockSignature(m.keyBar(true), { ...base }), "a new screen alone: same row");
  assert.notEqual(m.dockSignature(keys, base), m.dockSignature(m.keyBar(false), { ...base, typing: false }), "typing mode");
  assert.notEqual(m.dockSignature(keys, base), m.dockSignature(keys, { ...base, armed: "key-esc" }), "a button armed");
  const prompt = (q, label) => m.choiceButtons({ question: q, choices: [{ key: "1", label }] });
  assert.notEqual(m.dockSignature(prompt("Go?", "Yes"), { question: "Go?" }), m.dockSignature(prompt("Go?", "Yes, always"), { question: "Go?" }));
  assert.equal(m.dockSignature(null), m.dockSignature([]));
});

test("the session view keeps its buttons in step, and types through its own inputs, never xterm's", () => {
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  const render = page.slice(page.indexOf("function renderSession()"), page.indexOf("async function press("));
  // Every rebuild of a dock row sits behind its signature.
  for (const [row, sig] of [["parts.keys.replaceChildren", "parts.keySig !== keySig"], ["parts.choices.replaceChildren", "parts.choiceSig !== choiceSig"]]) {
    assert.ok(render.includes(row), row);
    assert.ok(render.indexOf(sig) >= 0 && render.indexOf(sig) < render.indexOf(row), `${row} only when ${sig}`);
  }
  // xterm only shows: its hidden textarea would raise the keyboard and
  // misread iOS's autocorrect and dictation.
  const paint = page.slice(page.indexOf("function paintTerminal("), page.indexOf("function keepLatestInView("));
  assert.match(paint, /disableStdin: true/);
  assert.match(paint, /setAttribute\("inputmode", "none"\)/);
  assert.doesNotMatch(paint, /onData/);
  // The composer: a message with typing on, a follow-up without.
  const submit = page.slice(page.indexOf("async function submitMessage("), page.indexOf("function paintTerminal("));
  assert.match(submit, /sessionPath\("input", id\), \{ text, submit: true \}/);
  assert.match(submit, /sessionPath\("followup", id\)/);
  assert.match(submit, /\{ key: "enter" \}/, "an empty composer presses Enter");
  // Enter sends — but never mid-composition (an IME, a dictation).
  assert.match(page, /e\.key === "Enter" && !newLine && !composingKey\(e\)/);
  // Keys and Send keep the composer's focus, so the keyboard stays up.
  assert.match(page, /const send = keepFocus\(/);
  // A tap on the screen types into it, focused inside the tap (iOS raises
  // its keyboard only then), and only where typing is allowed.
  assert.match(page, /if \(liveAllowed\(\)\) liveIn\.focus\(\{ preventScroll: true \}\)/);
  assert.match(page.slice(page.indexOf("function liveAllowed("), page.indexOf("function wireLiveTyping(")), /typing\(\) && actionsOn\(\)/);
  // Live keys go raw (no submit), in order, in pieces /input accepts.
  const flush = page.slice(page.indexOf("function flushLive("), page.indexOf("function paintTerminal("));
  assert.match(flush, /liveChunks\(text\)/);
  assert.match(flush, /sessionPath\("input", id\), \{ text: piece \}/);
  assert.match(flush, /liveChain = liveChain\.then/);
  // Every edit of the live input is cancelled: the keyboard has no word to autocorrect.
  const wire = page.slice(page.indexOf("function wireLiveTyping("), page.indexOf("let liveBuf"));
  assert.match(wire, /"beforeinput"[\s\S]*e\.preventDefault\(\)/);
  const css = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "index.html"), "utf8");
  assert.match(css, /\.r-live-in \{[^}]*font-size: 16px/, "under 16px iOS zooms the page on focus");
});

test("the terminal shows the session's history above its screen, in its own read-only xterm", () => {
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  const hist = page.slice(page.indexOf("function pumpHistory("), page.indexOf("function keepLatestInView("));
  assert.match(hist, /historyAsk\(hist, \{/);
  assert.match(hist, /sessionPath\("history"\) \+ `\?rows=\$\{want\}`/);
  assert.match(hist, /historyView\(r\.body\)/, "the answer is bounded before xterm sees it");
  assert.match(hist, /disableStdin: true/);
  assert.match(hist, /setAttribute\("inputmode", "none"\)/);
  assert.doesNotMatch(hist, /onData|\.reset\(\)/, "no input, and no blank frame between two paints");
  // A new screen makes it stale, a scroll may ask for more, and leaving drops it.
  const paint = page.slice(page.indexOf("function paintTerminal("), page.indexOf("function pumpHistory("));
  assert.match(paint, /if \(hist\) hist\.stale = true;\s*pumpHistory\(\);/);
  assert.match(page, /stuck = scroll\.scrollTop \+ scroll\.clientHeight >= scroll\.scrollHeight - 4;\s*pumpHistory\(\);/);
  assert.match(page.slice(page.indexOf("function dropTerminal("), page.indexOf("let parts = null")), /dropHistory\(\)/);
});

test("live typing: what a key and an input event type", () => {
  assert.equal(m.liveKey({ key: "Enter" }), "\r");
  assert.equal(m.liveKey({ key: "Escape" }), "\x1b");
  assert.equal(m.liveKey({ key: "ArrowUp" }), "\x1b[A");
  assert.equal(m.liveKey({ key: "Tab", shiftKey: true }), "\x1b[Z");
  assert.equal(m.liveKey({ key: "c", ctrlKey: true }), "\x03");
  assert.equal(m.liveKey({ key: "C", ctrlKey: true }), "\x03");
  assert.equal(m.liveKey({ key: "a" }), null, "text is the input event's");
  assert.equal(m.liveKey({ key: "Backspace" }), null, "a soft keyboard may send no key for it");
  assert.equal(m.liveKey({ key: "Enter", isComposing: true }), null);
  assert.equal(m.liveKey({ key: "v", metaKey: true }), null, "⌘V pastes");
  assert.equal(m.liveInput("insertText", "é"), "é");
  assert.equal(m.liveInput("insertText", ""), null);
  assert.equal(m.liveInput("deleteContentBackward", null), "\x7f");
  assert.equal(m.liveInput("deleteWordBackward", null), "\x17");
  assert.equal(m.liveInput("insertLineBreak", null), "\r");
  assert.equal(m.liveInput("insertFromPaste", "a\nb"), "\x1b[200~a\nb\x1b[201~", "a paste's newlines do not submit");
  assert.equal(m.liveInput("insertFromPaste", "a\x1b[201~b"), "\x1b[200~ab\x1b[201~", "nor can it end the paste early");
  assert.equal(m.liveInput("formatBold", null), null);
  assert.deepEqual(m.liveChunks("abcde", 2), ["ab", "cd", "e"]);
  assert.deepEqual(m.liveChunks("a😀b", 2), ["a", "😀", "b"], "a character is never split");
  assert.deepEqual(m.liveChunks(""), []);
  for (const piece of m.liveChunks("😀".repeat(9000))) assert.ok(Buffer.byteLength(piece) <= 16 * 1024);
});

test("a phone that sized a session always gives the desktop its size back", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  const app = require("./app-src").appSource();
  // Leaving the session, or the page going to the background, releases it.
  assert.match(page, /function go\(next\) \{\n    if \(view\.kind === "session" && \(next\.kind !== "session" \|\| next\.id !== view\.id\)\) releaseFit\(\);/);
  assert.match(page, /if \(document\.visibilityState !== "visible"\) \{\n\s*markVisited\(\);\n\s*return releaseFit\(\);/);
  assert.match(page, /\{ release: true \}/);
  // It only ever asks while it may act, for a running session.
  assert.match(page, /if \(!fitOn \|\| !actionsOn\(\) \|\| view\.kind !== "session" \|\| !parts\) return;/);
  // The desktop takes it back when its terminal gets the focus.
  assert.match(app, /term\.textarea\.addEventListener\("focus", \(\) => invoke\("resize_session"/);
});

test("team presets from another machine are coerced before the page uses them", () => {
  const got = m.teamCards({
    enabled: 1,
    presets: [
      { id: "review", name: "Review", about: "x".repeat(900), project: "/code/app", roles: ["security", 7, "tests"], prompts: [{ id: "pr", label: "A PR", text: "Review PR" }, { label: "no id" }] },
      { id: "../evil", name: "bad" },
      "nope",
      { id: "bare" },
    ],
  });
  assert.equal(got.enabled, true);
  assert.deepEqual(got.presets.map((p) => p.id), ["review", "bare"]);
  assert.equal(got.presets[0].about.length, 600);
  assert.deepEqual(got.presets[0].roles, ["security", "tests"]);
  assert.deepEqual(got.presets[0].prompts, [{ id: "pr", label: "A PR", text: "Review PR" }]);
  assert.deepEqual(got.presets[1], { id: "bare", name: "bare", about: "", project: "", roles: [], prompts: [] });
  assert.deepEqual(m.teamCards(null), { enabled: false, presets: [] });
});

test("a team start says its cost and sends the prompt's text only when edited", () => {
  assert.equal(m.teamCostLine(3), "3 teammates and the lead: each is a full agent session, so this costs about 4× one session.");
  assert.match(m.teamCostLine(1), /^1 teammate and the lead/);
  const preset = { prompts: [{ id: "pr", label: "A PR", text: "Review PR" }] };
  assert.deepEqual(m.teamStartBody(preset, { promptId: "pr", text: "Review PR ", cwd: " /code/app " }), { promptId: "pr", cwd: "/code/app" });
  assert.deepEqual(m.teamStartBody(preset, { promptId: "pr", text: "Review PR 12" }), { promptId: "pr", text: "Review PR 12" });
  assert.deepEqual(m.teamStartBody(preset, { promptId: "gone", text: "do this" }), { text: "do this" });
  assert.deepEqual(m.teamStartBody(preset, {}), {});
});

test("the banner says when the machine stopped answering, and how old the screen is", () => {
  const now = 1_000_000;
  assert.equal(m.connectionBanner({ state: "connected", text: "x" }, now, now), "");
  assert.equal(m.connectionBanner(null, 0, now), "");
  assert.equal(
    m.connectionBanner({ state: "reconnecting", text: "Reconnecting to studio…" }, now - 5000, now),
    "Reconnecting to studio… Showing what it said just now."
  );
  assert.equal(
    m.connectionBanner({ state: "lost", text: "Lost studio" }, now - 180000, now),
    "Lost studio — is it awake and on the network? Showing what it said 3 min ago. Retrying…"
  );
  assert.equal(m.connectionBanner({ state: "lost", text: "Lost studio" }, 0, now), "Lost studio — is it awake and on the network? Retrying…");
});

test("the next session that needs you follows the open one, and wraps", () => {
  const s = (id, status, extra = {}) => ({ id, status, is_running: true, ...extra });
  const list = [s("a", "Prompting"), s("b", "Thinking"), s("c", "Prompting"), s("d", "Prompting", { wild_pid: 9 }), s("e", "Prompting", { is_running: false })];
  assert.deepEqual(m.nextNeedingYou(list, "b"), { id: "c", more: 1 });
  assert.deepEqual(m.nextNeedingYou(list, "c"), { id: "a", more: 0 });
  assert.equal(m.nextNeedingYou(list.slice(1, 2), "b"), null);
  assert.deepEqual(m.nextNeedingYou(list, "gone"), { id: "a", more: 1 });
  assert.equal(m.nextNeedingYou(null, "a"), null);
});

test("the phone's Keepers tab shows what a run did through the desktop's model", () => {
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  // The shared helpers decide every line; the page only draws them.
  for (const name of ["keeperInboxRows", "keeperNeeds", "keeperFeedView", "keeperOutcomeOf", "withoutNeeds"]) assert.ok(page.includes(`${name}(`), name);
  const card = page.slice(page.indexOf("function keeperResultEl"), page.indexOf("function renderKeepers"));
  assert.ok(card.length > 0);
  // The card is the desktop's (keepers.js); its text is set as text, and its
  // links leave through the https-only opener.
  const model = fs.readFileSync(path.join(__dirname, "..", "dist", "keepers.js"), "utf8");
  const node = model.slice(model.indexOf("function keeperResultNode"), model.indexOf("const needsYou"));
  assert.ok(node.length > 0 && card.includes("keeperResultNode(el, r,"));
  assert.ok(!/innerHTML|insertAdjacentHTML|renderMd/.test(card + node), "a result is never markup");
  assert.ok(!/window\.open|location/.test(card) && card.includes("openUrl: (url) => openOutside(url)"));
  assert.ok(node.includes("o.openUrl(r.url)") && node.includes("o.openUrl(l.url)"));
  // The inbox gets the keeper rows, and one opens its keeper on what needs you.
  assert.match(page, /attentionRows\(\{[^}]*keepers: keeperInboxRows\(/);
  assert.ok(page.includes('openKeeper(r.keeperId, "needs")'));
});

test("a session shows as its conversation unless the device chose the terminal", () => {
  const can = { actions: true, wild: false };
  assert.equal(m.remoteFace(null, can), "conv");
  assert.equal(m.remoteFace("term", can), "term");
  assert.equal(m.remoteFace("anything", can), "conv");
  assert.equal(m.remoteFace(null, { actions: false, wild: false }), "term", "no conversation routes without actions");
  assert.equal(m.remoteFace(null, { actions: true, wild: true }), "term", "a session clash does not own");
});

test("each conversation command is one of the machine's session routes", () => {
  assert.deepEqual(m.convRequest("get_session_turns", { sessionId: "s1", count: 30, stamp: null, agentId: null }), { path: "turns?count=30" });
  assert.deepEqual(m.convRequest("get_session_turns", { count: 60, stamp: "9:1", agentId: "agent a" }), { path: "turns?count=60&stamp=9%3A1&agent=agent%20a" });
  // A held read: the desktop waits for the transcript to change before it answers.
  assert.deepEqual(m.convRequest("get_session_turns", { count: 30, stamp: "9:1", agentId: null, waitMs: 2500 }), { path: "turns?count=30&stamp=9%3A1&wait=2500" });
  assert.deepEqual(m.convRequest("conversation_send", { sessionId: "s1", text: "hi", when: "now" }), { path: "say", body: { text: "hi", when: "now" } });
  assert.deepEqual(m.convRequest("conversation_send", { text: "hi" }).body.when, "auto");
  assert.deepEqual(m.convRequest("conversation_key", { key: "esc" }), { path: "conv-key", body: { key: "esc" } });
  assert.deepEqual(m.convRequest("conversation_key", { key: "1", shown: { question: "q", choices: [] } }).body, { key: "1", shown: { question: "q", choices: [] } });
  assert.deepEqual(m.convRequest("get_session_image", { image: "u-1:0", agentId: "a1" }), { path: "image?image=u-1%3A0&agent=a1" });
  assert.deepEqual(m.convRequest("conversation_commands", {}), { path: "commands" });
  assert.deepEqual(m.convRequest("resume_after_limit", { sessionId: "s1" }), { path: "resume-later", body: {} });
  assert.deepEqual(m.convRequest("edit_saved_prompt", { sessionId: "s1", was: "a", prompt: null }), { path: "prompts", body: { was: "a", prompt: null } });
  assert.deepEqual(m.convRequest("conversation_mode", { sessionId: "s1", mode: "plan mode" }), { path: "conv-mode", body: { mode: "plan mode" } });
  assert.deepEqual(m.convRequest("conversation_models", { sessionId: "s1" }), { path: "models" });
  assert.deepEqual(m.convRequest("conversation_screen", {}), { path: "question" });
  assert.deepEqual(m.convRequest("conversation_screen", { after: "ab", waitSecs: 2 }), { path: "question?after=ab&wait=2" });
  assert.deepEqual(m.convRequest("cancel_queued_prompt", { index: 2 }), { path: "queued/cancel", body: { index: 2 } });
  assert.deepEqual(m.convRequest("get_subagent_cards", {}), { path: "subagents" });
  assert.deepEqual(m.convRequest("explorer_find", {}), { value: { matches: [], capped: false } });
  assert.equal(m.convRequest("delete_everything", {}), null);
});

test("the view asks a device for nothing its routes do not cover", () => {
  const view = fs.readFileSync(path.join(__dirname, "../dist/conv-view.js"), "utf8");
  const asked = new Set([...view.matchAll(/invoke\("([a-z_]+)"/g)].map((x) => x[1]));
  assert.ok(asked.size >= 7);
  for (const cmd of asked) assert.ok(m.CONV_ROUTES[cmd], `${cmd} has no route on a device`);
});

test("without free typing a device never writes into a turn in progress", () => {
  const caps = { label: "Claude Code", interject: true, interjectVia: "type", stopKey: "esc" };
  assert.deepEqual(m.deviceCaps(caps, true), caps);
  // A session started here is filed in the desktop workspace picked in the list.
  const wss = { active: 1, list: [{ name: "main" }, { name: " Saturn Core " }] };
  assert.equal(m.pickedWorkspace(wss, null), "Saturn Core", "nothing picked: the desktop's active one");
  assert.equal(m.pickedWorkspace(wss, 0), "main");
  assert.equal(m.pickedWorkspace(wss, -1), null, "All");
  assert.equal(m.pickedWorkspace(null, null), null);
  // A folder's sessions say which workspace a new one there belongs to.
  const owned = { active: 0, list: [{ name: "main", sessions: ["a"] }, { name: "games", sessions: ["b", "c"] }] };
  const rows = [
    { id: "a", cwd: "/w/api" },
    { id: "b", cwd: "/w/rpg" },
    { id: "c", project_path: "/w/rpg/" },
  ];
  assert.equal(m.folderWorkspace(owned, rows, "/w/rpg"), 1);
  assert.equal(m.folderWorkspace(owned, rows, " /w/api/ "), 0);
  assert.equal(m.folderWorkspace(owned, rows, "/w/new"), null, "a folder no session uses keeps the pick");
  assert.equal(m.folderWorkspace({ list: [owned.list[1]] }, rows, "/w/rpg"), null, "one workspace: nothing to choose");
  assert.deepEqual(m.deviceCaps(caps, false), { ...caps, interject: false, interjectVia: null });
  assert.equal(m.deviceCaps(null, false), null);
});

test("a typed folder starts from the default directory", () => {
  assert.equal(m.folderPrefix("/w"), "/w/");
  assert.equal(m.folderPrefix(" /w/ "), "/w/");
  assert.equal(m.folderPrefix(""), "", "none set: nothing to start from");
  const remote = fs.readFileSync(path.join(__dirname, "../dist/remote/remote.js"), "utf8");
  assert.match(remote, /pick\.value \|\| folderPrefix\(data\.defaultCwd/);
});

test("notifications are offered only where the page can receive them", () => {
  const base = { here: true, secure: true, worker: true, push: true, ios: true, standalone: true, permission: "default" };
  const server = { enabled: true, subscribed: false, key: "BAAA" };
  assert.equal(m.pushView({ ...base, here: false, server }), null, "another machine cannot notify this page");
  assert.equal(m.pushView({ ...base, secure: false, server }).state, "insecure");
  assert.equal(m.pushView({ ...base, standalone: false, server }).state, "install");
  assert.equal(m.pushView({ ...base, ios: false, standalone: false, server }).state, "off", "outside iOS a tab can subscribe");
  assert.equal(m.pushView({ ...base, push: false, server }).state, "unsupported");
  assert.equal(m.pushView({ ...base, server: null }).state, "checking");
  assert.equal(m.pushView({ ...base, server: { ...server, enabled: false } }).state, "off-mac");
  assert.equal(m.pushView({ ...base, permission: "denied", server }).state, "denied");
  assert.deepEqual(
    [m.pushView({ ...base, server }).action, m.pushView({ ...base, server: { ...server, subscribed: true } }).action],
    ["on", "off"]
  );
});

test("a push key decodes from base64url and a tap's hash names what it opens", () => {
  assert.deepEqual(Array.from(m.keyBytes("BP8")), [4, 255]);
  assert.deepEqual(Array.from(m.keyBytes("-_8")), [251, 255]);
  assert.deepEqual(m.openFromHash("#open=3f2a-b"), { kind: "session", id: "3f2a-b" });
  assert.deepEqual(m.openFromHash("#x=1&open=abc"), { kind: "session", id: "abc" });
  assert.deepEqual(m.openFromHash("#keeper=ci"), { kind: "keeper", id: "ci" });
  assert.deepEqual(m.openFromHash("#item=my%20app/fix-%C3%A9"), { kind: "item", key: "my app/fix-é" });
  assert.equal(m.openFromHash("#item=app"), null);
  assert.equal(m.openFromHash("#item=a%ZZ/b"), null);
  assert.equal(m.openFromHash("#open=<img>"), null);
  assert.equal(m.openFromHash(""), null);
});

test("a machine whose helper answers reads as closed, with a start when actions are allowed", () => {
  const inst = { kind: "remote", name: "studio", url: "https://studio.ts.net", token: TOKEN };
  const poll = m.recordPoll(m.emptyPoll(), { ok: true, status: status({ closed: true, sessionsRunning: 0, needsYou: 0 }) }, 1000);
  const v = m.instanceView(inst, poll, 2000);
  assert.equal(v.state, "closed");
  assert.deepEqual(v.facts, [], "no uptime or sessions for a closed clash");
  const ind = m.connectionIndicator(v);
  assert.equal(ind.state, "closed");
  assert.equal(m.connectionBanner(ind, 1000, 2000), "clash is closed on studio.");
  assert.deepEqual(m.startOffer(ind, { actions: true }), { start: true });
  assert.ok(m.startOffer(ind, { actions: false }).hint.includes("Allow actions"));
  assert.equal(m.startOffer(m.connectionIndicator(m.instanceView(inst, m.recordPoll(m.emptyPoll(), { ok: true, status: status() }, 1000), 2000)), { actions: true }), null);
});

test("a shortcut names a tab, and nothing else", () => {
  assert.equal(m.tabFromHash("#tab=sessions"), "sessions");
  assert.equal(m.tabFromHash("#open=x&tab=new"), "new");
  assert.equal(m.tabFromHash("#tab=settings"), null, "not a tab");
  assert.equal(m.tabFromHash("#tab=<b>"), null);
  assert.equal(m.tabFromHash(""), null);
});

test("an installed page offers nothing; a browser says how it installs", () => {
  assert.deepEqual(m.appView({ standalone: true, ios: true, canPrompt: true }), { installed: true, offer: null, text: "" });
  assert.equal(m.appView({ canPrompt: true, ios: false }).offer, "prompt");
  assert.equal(m.appView({ ios: true }).offer, "ios");
  assert.match(m.appView({ ios: true }).text, /Share.*Add to Home Screen/);
  assert.equal(m.appView({ macSafari: true }).offer, "dock");
  assert.deepEqual(m.appView({}), { installed: false, offer: null, text: "" }, "a browser with no install says nothing");
  assert.equal(m.appView(null).offer, null);
});

test("the shortcuts in the manifest open tabs the page knows", () => {
  const rs = fs.readFileSync(path.join(__dirname, "../src-tauri/src/remote.rs"), "utf8");
  const urls = [...rs.matchAll(/"url": "\/remote\/(#tab=[a-z]+)"/g)].map((x) => x[1]);
  assert.ok(urls.length >= 2, "the manifest lists shortcuts");
  for (const u of urls) assert.ok(m.tabFromHash(u), u);
});

test("a sheet dragged down closes past a third of it or on a flick, else springs back", () => {
  assert.equal(m.sheetDragCloses(150, 900, 600), true);
  assert.equal(m.sheetDragCloses(90, 900, 240), true);
  assert.equal(m.sheetDragCloses(60, 900, 600), false);
  assert.equal(m.sheetDragCloses(60, 80, 600), true);
  assert.equal(m.sheetDragCloses(12, 10, 600), false);
  assert.equal(m.sheetDragCloses(-80, 50, 600), false);
});

test("what is typed while a message goes out stays in the box", () => {
  assert.equal(m.leftToSend("onetwo", "one"), "two");
  assert.equal(m.leftToSend("one", "one"), "");
  assert.equal(m.leftToSend("edited since", "one"), "edited since");
});

test("the terminal is never drawn or measured while hidden, and shown again it is fitted", () => {
  const page = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  assert.match(page, /if \(boxShown && screen && screen\.view && screen\.view\.ansi\) paintTerminal\(/);
  assert.match(page.slice(page.indexOf("function fitTerminal(")), /^[^]{0,300}if \(!parts\.box\.clientWidth\) return;/);
  const face = page.slice(page.indexOf("function setFace("), page.indexOf("let convOpen = null"));
  const at = ["renderSession()", "syncFit()", "fitTerminal()"].map((c) => face.indexOf(c));
  assert.ok(at[0] > 0 && at[0] < at[1] && at[1] < at[2], "the box is shown before it is measured");
  // A fit and a release go one after the other, or the older one can win.
  assert.equal(page.split('sessionPath("fit"').length - 1, 1, "every size goes through sendFit");
});

test("the page is the part above the keyboard, whatever the zoom", () => {
  const vv = (height, more) => ({ height, offsetTop: 0, scale: 1, ...more });
  assert.deepEqual(m.keyboardFrame(vv(508), 844, true), { top: 0, height: 508, bottom: 508 });
  assert.deepEqual(m.keyboardFrame(vv(508, { offsetTop: 60.4 }), 844, true), { top: 60, height: 508, bottom: 568 });
  // Zoomed, the viewport shrinks: 470 at 1.08 is the same 508 above the keyboard.
  assert.deepEqual(m.keyboardFrame(vv(470, { scale: 1.08, offsetTop: 40 }), 844, true), { top: 0, height: 508, bottom: 508 });
  // A zoom alone, a short viewport with no field focused, a browser bar: no keyboard.
  assert.equal(m.keyboardFrame(vv(422, { scale: 2 }), 844, true), null);
  assert.equal(m.keyboardFrame(vv(508), 844, false), null);
  assert.equal(m.keyboardFrame(vv(760), 844, true), null);
});

test("the keyboard is read again when a field takes the focus", () => {
  const js = fs.readFileSync(path.join(__dirname, "..", "dist", "remote", "remote.js"), "utf8");
  assert.match(js, /addEventListener\("focusin", \(\) => \{\s*trackKeyboard\(\);/);
});

test("every script the phone page loads compiles", () => {
  // A redeclared name or a stray brace is a blank phone, with no log to say why.
  const dist = path.join(__dirname, "..", "dist");
  const html = fs.readFileSync(path.join(dist, "remote", "index.html"), "utf8");
  const srcs = [...html.matchAll(/<script src="([^"]+)"/g)].map((x) => x[1]);
  assert.ok(srcs.includes("remote.js") && srcs.includes("stream.js"));
  for (const src of srcs) {
    const file = [path.join(dist, "remote", src), path.join(dist, src), path.join(dist, "vendor", src)].find((f) => fs.existsSync(f));
    assert.ok(file, `${src} is served from nowhere`);
    assert.doesNotThrow(() => new vm.Script(fs.readFileSync(file, "utf8"), { filename: src }), src);
  }
});

test("the server has a route for every script the phone page loads", () => {
  // A script with no route is a 404 the page cannot report: its globals are missing at click time.
  const dist = path.join(__dirname, "..", "dist");
  const html = fs.readFileSync(path.join(dist, "remote", "index.html"), "utf8");
  const rs = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "remote.rs"), "utf8");
  for (const [, src] of html.matchAll(/<script src="([^"]+)"/g)) assert.ok(rs.includes(`"/remote/${src}"`), `remote.rs serves no /remote/${src}`);
});

test("a screen from another clash is read as untrusted", () => {
  const ansi = Buffer.from("hi").toString("base64");
  const f = m.screenFrame({ ansi, cursor: [2, 5], cursor_hidden: true });
  assert.deepEqual([...f.bytes], [104, 105]);
  assert.deepEqual([f.row, f.col, f.hidden], [2, 5, true]);
  assert.equal(m.screenFrame({ ansi: "%%%" }), null);
  assert.equal(m.screenFrame({ ansi: 5 }), null);
  assert.equal(m.screenFrame(null), null);
  const odd = m.screenFrame({ ansi, cursor: 7 });
  assert.deepEqual([odd.row, odd.col], [0, 0]);
  const wild = m.screenFrame({ ansi, cursor: [-1, 1e9] });
  assert.deepEqual([wild.row, wild.col], [0, 500]);
});

test("a page is stale once the clash that served it answers with another version", () => {
  assert.equal(m.pageStale("1.2.0", status({ version: "1.2.0" })), false);
  assert.equal(m.pageStale("1.2.0", status({ version: "1.3.0" })), true);
  // Nothing to compare with, or the closed-clash helper answering: not stale.
  assert.equal(m.pageStale("", status({ version: "1.3.0" })), false);
  assert.equal(m.pageStale("1.2.0", status({ version: "1.3.0", closed: true })), false);
  assert.equal(m.pageStale("1.2.0", null), false);
});

test("a machine's Insights suggestions are read as untrusted", () => {
  const raw = {
    runId: "20261204-0930",
    finishedAt: 5,
    items: [
      { identity: "workflow:deps", kind: "workflow", kindLabel: "Workflow item", title: "Bump the deps", why: "w".repeat(900), saves: "15 min", act: "Start planning", remote: true },
      { identity: "keeper:ci", kind: "keeper", kindLabel: "Keeper", title: "Watch CI", act: "Create keeper…", remote: false },
      { identity: "../etc", title: "bad" },
      null,
    ],
  };
  const news = m.remoteInsights(raw);
  assert.equal(news.count, 2);
  assert.equal(news.finishedAt, 5);
  assert.deepEqual(news.items.map((it) => [it.identity, it.act, it.page]), [
    ["workflow:deps", "Start planning", false],
    // Started only where the machine says a device may.
    ["keeper:ci", "", false],
  ]);
  assert.equal(news.items[0].why.length, 600);
  assert.equal(m.remoteInsights({ items: Array.from({ length: 30 }, (_, i) => ({ identity: `skill:s${i}` })) }).count, 12);
  for (const bad of [null, "x", {}, { items: "x" }, { items: [] }]) assert.equal(m.remoteInsights(bad), null);
});

test("the open suggestions from another clash are read as untrusted", () => {
  const card = (over) => ({
    identity: "workflow:flaky",
    kind: "workflow",
    kindLabel: "Workflow item",
    glyph: "⇶",
    title: "Fix the flaky test",
    why: "x".repeat(900),
    evidence: { line: "5 times", examples: ["a", 7, "b", "c", "d"] },
    confidence: { id: "medium", label: "Medium" },
    action: { label: "Start planning", does: "Starts it", problem: null },
    remote: true,
    ...over,
  });
  const raw = {
    runId: "r2",
    finishedAt: 5,
    summary: "How you work",
    groups: [
      { id: "high", label: "Worth doing", hint: "h", cards: [card({}), card({ identity: "not an identity" }), card({ identity: "skill:x", remote: "yes", confidence: { id: "<b>", label: "?" } })] },
      { id: "low", label: "Maybe", hint: "", cards: [] },
    ],
  };
  const v = m.remoteSuggestions(raw);
  assert.equal(v.total, 2);
  assert.deepEqual(v.groups.map((g) => g.id), ["high"], "an empty group is left out");
  const [a, b] = v.groups[0].cards;
  assert.equal(a.why.length, 600);
  assert.deepEqual(a.evidence.examples, ["a", "b", "c"]);
  assert.equal(a.remote, true);
  assert.equal(b.remote, false, "only a literal true lets a device start it");
  assert.equal(b.confidence.id, "low");
  assert.equal(b.action.problem, null);
  assert.equal(m.remoteSuggestions({ groups: [] }), null);
  assert.equal(m.remoteSuggestions("nope"), null);
  const many = m.remoteSuggestions({ groups: [{ id: "high", cards: Array.from({ length: 60 }, (_, i) => card({ identity: `skill:s${i}` })) }] });
  assert.equal(many.total, 40, "at most 40 cards");
});

test("Insights is a tab a shortcut can name", () => {
  assert.equal(m.tabFromHash("#tab=insights"), "insights");
  assert.ok(m.APP_TABS.includes("insights"));
});

test("a drag is left to the page only when nothing under the finger can scroll its way", () => {
  const box = (top) => ({ top, height: 100, full: 300 });
  assert.ok(m.scrollsInside([box(50)], -5) && m.scrollsInside([box(50)], 5));
  assert.ok(!m.scrollsInside([box(0)], 5), "at the top, pulled down");
  assert.ok(!m.scrollsInside([box(200)], -5), "at the end, pushed up");
  assert.ok(m.scrollsInside([box(0), box(50)], 5), "the box around it still can");
  assert.ok(!m.scrollsInside([], 5));
});
