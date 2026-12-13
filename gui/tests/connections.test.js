// Settings → Connections: the pure model (gui/dist/connections.js) and the
// page's wiring in index.html / app.js.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const C = require("../dist/connections.js");

const DIST = path.join(__dirname, "..", "dist");
const APP = require("./app-src").appSource();
const HTML = fs.readFileSync(path.join(DIST, "index.html"), "utf8");
const RUST = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "connections.rs"), "utf8");

const row = (id, state, extra = {}) => ({ id, group: "tickets", name: id, state, summary: `${id} is ${state}`, fix: "", via: null, required: false, testable: true, ...extra });

test("every state has a pill, and an unknown one reads as not set up", () => {
  assert.deepEqual(C.connPill("working"), { label: "Working", cls: "ok" });
  assert.deepEqual(C.connPill("failing"), { label: "Needs attention", cls: "bad" });
  assert.deepEqual(C.connPill("ready"), { label: "Set up", cls: "ready" });
  assert.deepEqual(C.connPill("off"), { label: "Not set up", cls: "off" });
  assert.equal(C.connPill("???").cls, "off");
});

test("there is one vocabulary for how a tool is reached", () => {
  assert.deepEqual(C.VIA.map((v) => v.value), ["agent", "clash"]);
  assert.equal(C.viaLabel("clash"), "By clash itself");
  assert.equal(C.viaLabel("agent"), "Through the agent");
  assert.equal(C.viaLabel("nonsense"), "Through the agent");
});

test("the headline counts what needs attention first", () => {
  const h = C.connHeadline([row("a", "failing"), row("b", "working"), row("c", "working"), row("d", "ready"), row("e", "off")]);
  assert.equal(h.text, "1 needs attention · 2 working · 1 set up, not checked · 1 not set up");
  assert.equal(h.failing, 1);
  assert.equal(C.connHeadline([row("a", "failing"), row("b", "failing")]).text, "2 need attention");
  assert.deepEqual(C.connHeadline([]), { text: "", failing: 0 });
});

test("a row offers its check, and a test that posts is never the primary", () => {
  assert.deepEqual(C.connActions(row("jira", "ready")), [{ id: "test", label: "Test", primary: true }]);
  assert.deepEqual(C.connActions(row("jira", "working")), [{ id: "test", label: "Test", primary: false }]);
  assert.deepEqual(C.connActions(row("jira", "off")), [], "nothing to test before it is set up");
  const slack = C.connActions(row("slack", "ready", { via: "clash" }));
  assert.deepEqual(slack.map((a) => a.id), ["test", "send"]);
  assert.ok(!slack[1].primary);
  assert.deepEqual(C.connActions(row("slack", "ready", { via: "agent" })).map((a) => a.id), ["test"]);
  assert.match(C.sendConfirm({ name: "Slack" }), /Everyone in it will see the message/);
});

test("hooks install, agents name a binary, and reach rows open their page", () => {
  const hook = { group: "hooks", installable: true, testable: false };
  assert.deepEqual(C.connActions(row("claude-hooks", "failing", hook)), [{ id: "install", label: "Install", primary: true }]);
  assert.deepEqual(C.connActions(row("any-agent-hooks", "working", hook)), [{ id: "install", label: "Install again" }]);
  assert.deepEqual(C.connActions(row("hermes-plugin", "off", { group: "hooks", testable: false })), [], "a plugin the agent enables itself");
  assert.deepEqual(C.connActions(row("claude", "off", { group: "agents" })), [{ id: "open", target: "claude", label: "Name its binary…" }]);
  assert.deepEqual(C.connActions(row("claude", "working", { group: "agents" })), []);
  assert.equal(C.connActions(row("remote", "off", { group: "reach" }))[0].target, "remote");
  assert.deepEqual(C.connActions(row("keeper-webhooks", "working", { group: "hooks" })), []);
  assert.equal(C.connActions(row("keeper-webhooks", "failing", { group: "hooks" }))[0].target, "remote.enabled");
  assert.equal(C.connActions(row("mcp", "ready", { group: "hooks" }))[0].label, "Check");
});

test("a guide shows until the row works, and its commands are marked", () => {
  assert.ok(C.connGuide(row("github", "off")).length > 0);
  assert.deepEqual(C.connGuide(row("github", "working")), []);
  assert.deepEqual(C.connGuide(row("no-such-row", "off")), []);
  assert.deepEqual(C.guideParts("Run `gh auth login` once."), [
    { text: "Run ", code: false },
    { text: "gh auth login", code: true },
    { text: " once.", code: false },
  ]);
  assert.deepEqual(C.guideParts("No command here"), [{ text: "No command here", code: false }]);
});

test("every row the backend lists that can be off has setup steps", () => {
  // The ids are the Rust model's; a row with no guide would unfold empty.
  // The own-server row has its checklist instead.
  for (const id of ["github", "jira", "linear", "slack", "discord", "jev", "remote", "tailscale", "cloudflare", "ngrok", "mcp"]) {
    assert.ok(RUST.includes(`"${id}"`), `${id} is a backend row`);
    assert.ok(C.connGuide(row(id, "off")).length > 0, `${id} has a guide`);
  }
  // An agent's rows bring their own (the Rust test pins one per harness).
  assert.deepEqual(C.connGuide(row("new-agent", "off", { guide: ["Install it."] })), ["Install it."]);
  assert.deepEqual(C.connGuide(row("new-agent", "working", { guide: ["Install it."] })), []);
});

test("only a row that needs you opens by itself", () => {
  assert.equal(C.connOpenByDefault(row("a", "failing")), true);
  for (const s of ["off", "ready", "working"]) assert.equal(C.connOpenByDefault(row("a", s)), false);
});

test("MCP servers are chips that say what was learnt, never more", () => {
  const chips = C.mcpChips([{ name: "linear", state: "connected" }, { name: "slack", state: "needs-auth" }, { name: "x", state: "failed" }, { name: "y", state: null }], false);
  assert.deepEqual(chips.map((c) => [c.cls, c.label]), [["ok", "connected"], ["bad", "sign in"], ["bad", "not connecting"], ["ready", "not checked"]]);
  assert.equal(C.mcpChips([{ name: "y", state: null }], true)[0].label, "");
  assert.deepEqual(C.mcpChips(null, false), []);
});

test("the first-launch checklist puts what clash needs first", () => {
  const rows = [
    row("claude", "working", { group: "agents", required: true }),
    row("omp", "off", { group: "agents" }),
    row("hermes", "working", { group: "agents" }),
    row("github", "ready", { group: "code", required: true }),
    row("claude-hooks", "working", { group: "hooks", required: true }),
    row("jira", "off"),
    row("slack", "working", { via: "agent" }),
    row("remote", "off", { group: "reach" }),
  ];
  const m = C.setupChecklist(rows);
  assert.deepEqual(m.essentials.map((l) => l.id), ["claude", "github", "claude-hooks"]);
  assert.deepEqual(m.optional.map((l) => l.id), ["hermes", "jira", "slack", "remote"], "an agent that is not installed is not listed");
  assert.equal(m.ready, true);
  assert.equal(m.done, 2);
  assert.equal(m.headline, "Almost there: press Test to check what is set up");
  assert.equal(m.essentials[1].action.id, "test");
  assert.equal(m.essentials[2].action, null, "a line that works asks for nothing");
  assert.deepEqual(m.optional[1].action, { id: "goto", target: "jira", label: "Set up…" });
});

test("the checklist is not ready while something essential is missing or failing", () => {
  const base = [row("claude", "working", { group: "agents", required: true }), row("claude-hooks", "working", { group: "hooks", required: true })];
  const failing = C.setupChecklist([...base, row("github", "failing", { group: "code", required: true, fix: "Run gh auth login" })]);
  assert.equal(failing.ready, false);
  assert.equal(failing.headline, "1 thing to fix before clash can do its job");
  assert.equal(failing.essentials[1].fix, "Run gh auth login");
  const off = C.setupChecklist([row("claude", "off", { group: "agents", required: true }), row("github", "off", { group: "code", required: true }), row("claude-hooks", "working", { group: "hooks", required: true })]);
  assert.equal(off.headline, "2 things to fix before clash can do its job");
  const all = C.setupChecklist([...base, row("github", "working", { group: "code", required: true })]);
  assert.equal(all.headline, "Everything essential works");
  assert.equal(C.setupChecklist([]).essentials.length, 0);
});

test("a hint elsewhere is the row's own state and words", () => {
  const rows = [row("slack", "failing", { name: "Slack", summary: "No webhook.", fix: "Paste one.", via: "clash" })];
  assert.deepEqual(C.connHint(rows, "slack"), { id: "slack", name: "Slack", state: "failing", cls: "bad", label: "Needs attention", text: "No webhook.", fix: "Paste one.", via: "clash" });
  assert.equal(C.connHint(rows, "jira"), null);
  assert.equal(C.connHint(null, "jira"), null);
});

test("a keeper needs the connections its wakes and its answers use", () => {
  assert.deepEqual(C.keeperConnNeeds([{ kind: "daily" }, { kind: "signal" }], ""), []);
  assert.deepEqual(C.keeperConnNeeds([{ kind: "github" }, { kind: "github" }], ""), ["github"]);
  assert.deepEqual(C.keeperConnNeeds([{ kind: "tracker", tracker: "jira" }, { kind: "tracker", tracker: "linear" }], ""), ["jira", "linear"]);
  assert.deepEqual(C.keeperConnNeeds([{ kind: "webhook" }], ""), ["remote", "keeper-webhooks"]);
  assert.deepEqual(C.keeperConnNeeds([{ kind: "slack" }], "slack:#ci"), ["slack"]);
  assert.deepEqual(C.keeperConnNeeds([], "slack:@me"), ["slack"]);
  assert.deepEqual(C.keeperConnNeeds([], "chat"), ["slack"]);
  assert.deepEqual(C.keeperConnNeeds(null, null), []);
});

test("a ticket key goes to the tracker listing its prefix, else the primary", () => {
  const both = { jiraSite: "https://x.atlassian.net", linearWorkspace: "acme", jiraPrefixes: "PS, OPS", linearPrefixes: "eng", primaryTracker: "jira" };
  assert.equal(C.ticketTracker("PS-12", both), "jira");
  assert.equal(C.ticketTracker("eng-7", both), "linear");
  assert.equal(C.ticketTracker("ZZ-1", both), "jira");
  assert.equal(C.ticketTracker("ZZ-1", { ...both, primaryTracker: "linear" }), "linear");
  assert.equal(C.ticketTracker("ZZ-1", { ...both, primaryTracker: "none" }), null);
  assert.equal(C.ticketTracker("ZZ-1", { linearWorkspace: "acme" }), "linear", "the only tracker set up");
  assert.equal(C.ticketTracker("ZZ-1", {}), null);
  assert.equal(C.ticketTracker("not a key", both), null);
  assert.equal(C.ticketTracker("", both), null);
});

test("an item override says the default, and marks itself only when set", () => {
  assert.deepEqual(C.itemOverride({ value: "", fallback: "org:github-pr", from: "Connections" }), {
    overridden: false,
    effective: "org:github-pr",
    note: "Default (from Connections): org:github-pr",
    badge: "",
  });
  const o = C.itemOverride({ value: " none ", fallback: "org:github-pr", from: "Connections" });
  assert.equal(o.overridden, true);
  assert.equal(o.effective, "none");
  assert.equal(o.badge, "Overridden for this item");
  assert.equal(C.itemOverride({ value: "", fallback: "", from: "Workflows" }).note, "Default (from Workflows): none");
});

test("the ticket row says where the key goes", () => {
  const s = { jiraSite: "https://x.atlassian.net", primaryTracker: "jira" };
  assert.equal(C.ticketRouteNote("", "", s), "No ticket: sharing asks for a key each time.");
  assert.equal(C.ticketRouteNote("PS-1", "", s), "PS-1 belongs to Jira, by its prefix or the primary tracker.");
  assert.equal(C.ticketRouteNote("", "PS-2", s), "PS-2 (found in the title or branch) belongs to Jira, by its prefix or the primary tracker.");
  assert.equal(C.ticketRouteNote("PS-1", "", {}), "PS-1: no tracker is set up for this key.");
});

const SSH = {
  on: true,
  host: "me@box",
  domain: "clash.example.com",
  remotePort: 7878,
  setup: "auto",
  steps: [
    { id: "server", label: "Server reachable over ssh", state: "done", detail: "", fix: null },
    { id: "proxy", label: "Server set up", state: "todo", detail: "Not set up yet.", fix: "setup" },
    { id: "dns", label: "DNS points at the server", state: "failing", detail: "Point clash.example.com at 1.2.3.4 (an A record at your DNS provider).", fix: "check" },
    { id: "tunnel", label: "Tunnel connected", state: "todo", detail: "", fix: "retry" },
  ],
  server: { dir: "~/clash-tunnel", compose: "services:\n  caddy:\n", caddyfile: "clash.example.com {\n}\n", dockerRun: "docker run -d caddy:2-alpine", script: "#!/bin/sh\n" },
};

test("the server checklist marks each step and offers its one fix", () => {
  const steps = C.sshSteps(SSH);
  assert.deepEqual(steps.map((s) => [s.mark, s.cls]), [["✓", "ok"], ["○", "todo"], ["✕", "bad"], ["○", "todo"]]);
  assert.equal(steps[0].button, null);
  assert.deepEqual(steps[1].button, { id: "setup", label: "Set up my server…" });
  assert.deepEqual(steps[2].button, { id: "check", label: "Check again" });
  assert.deepEqual(steps[3].button, { id: "retry", label: "Retry" });
  // Manual: clash runs nothing there, so the same step shows the steps.
  assert.equal(C.sshSteps({ ...SSH, setup: "manual" })[1].button.label, "Show the steps");
  assert.deepEqual(C.sshSteps({}), []);
});

test("the manual path lists every file and command, with the values in", () => {
  const blocks = C.sshManualBlocks(SSH);
  assert.deepEqual(blocks.map((b) => b.id), ["dir", "compose", "caddyfile", "up", "dns", "any"]);
  assert.equal(blocks[0].text, "mkdir -p ~/clash-tunnel/data ~/clash-tunnel/config && cd ~/clash-tunnel");
  assert.equal(blocks[3].alt.text, "docker run -d caddy:2-alpine");
  assert.match(blocks[4].text, /A record: clash\.example\.com/);
  assert.match(blocks[5].text, /127\.0\.0\.1:7878/);
  assert.ok(blocks[4].plain && blocks[5].plain, "prose is not offered as a command to copy");
  assert.deepEqual(C.sshManualBlocks({ ...SSH, server: null }), []);
});

test("the manual steps copy as one script that stops on the first error", () => {
  const script = C.sshManualScript(SSH);
  assert.ok(script.startsWith("#!/bin/sh\nset -e\nmkdir -p ~/clash-tunnel/data ~/clash-tunnel/config\ncd ~/clash-tunnel\n"));
  assert.match(script, /cat > docker-compose\.yml <<'CLASH_EOF'\nservices:\n {2}caddy:\nCLASH_EOF/);
  assert.match(script, /cat > Caddyfile <<'CLASH_EOF'\nclash\.example\.com \{\n\}\nCLASH_EOF/);
  assert.ok(script.endsWith("docker compose up -d\n"));
  assert.doesNotMatch(script, /nginx|certbot/);
  assert.equal(C.sshManualScript({ server: null }), "");
});

test("the server entry's one line is its first problem, else its next step", () => {
  assert.equal(C.sshHeadline({ host: "", domain: "" }), "Two fields: your server and your domain.");
  assert.match(C.sshHeadline(SSH), /^Point clash\.example\.com at 1\.2\.3\.4/);
  const todo = { ...SSH, steps: SSH.steps.filter((s) => s.state !== "failing") };
  assert.equal(C.sshHeadline(todo), "Next: server set up.");
  assert.equal(C.sshHeadline({ ...SSH, steps: [SSH.steps[0]] }), "Connected: https://clash.example.com");
  // A server that serves on another port: the address carries it.
  assert.equal(
    C.sshHeadline({ ...SSH, site: "https://clash.example.com:8443", steps: [SSH.steps[0]] }),
    "Connected: https://clash.example.com:8443"
  );
});

test("a server that wants a password offers to enter one", () => {
  const view = { ...SSH, steps: [{ id: "server", label: "Server reachable over ssh", state: "failing", detail: "`me@box` wants a password", fix: "password" }] };
  assert.deepEqual(C.sshSteps(view)[0].button, { id: "password", label: "Enter password…" });
});

test("the setup says what the script is written for, its ports, and what it asks first", () => {
  const view = { ...SSH, site: "https://clash.example.com", server: { ...SSH.server, madeFor: "Ubuntu 24.04 LTS (Debian / Ubuntu)", httpsPort: 443, httpPort: 80 } };
  const words = C.sshSetupWords(view);
  assert.match(words, /^Written for Ubuntu 24\.04 LTS \(Debian \/ Ubuntu\): clash sets up Linux servers only\./);
  assert.match(words, /asks before installing Docker \(only if it is missing\) and before opening ports 80 and 443/);
  assert.doesNotMatch(words, /taken/);
  const moved = C.sshSetupWords({ ...view, site: "https://clash.example.com:8443", server: { ...view.server, httpsPort: 8443 } });
  assert.match(moved, /Port 443 is taken on the server, so Caddy serves the page on 8443 — the address becomes https:\/\/clash\.example\.com:8443\./);
  const noHttp = C.sshSetupWords({ ...view, server: { ...view.server, httpPort: 8080 } });
  assert.match(noHttp, /Port 80 is taken on the server, so Caddy uses 8080 for HTTP/);
});

test("the page has a card for every connection the backend lists", () => {
  // `status()` pushes rows by id; a row without a card would never show.
  const cards = [...HTML.matchAll(/data-conn="([a-z-]+)"/g)].map((m) => m[1]);
  assert.equal(new Set(cards).size, cards.length, "one card per connection");
  for (const id of ["github", "jira", "linear", "slack", "discord", "jev", "remote", "tailscale", "cloudflare", "ngrok", "ssh", "keeper-webhooks", "mcp"]) {
    assert.ok(cards.includes(id), `a card for ${id}`);
    assert.ok(RUST.includes(`"${id}"`), `${id} is a backend row`);
  }
  // A row about an agent (`row.agent`) is drawn from the row, so a new
  // harness needs no card here.
  for (const id of ["claude", "omp", "hermes", "claude-hooks", "omp-hooks", "hermes-plugin"]) assert.ok(!cards.includes(id), `${id} has no static card`);
  assert.match(APP, /function ensureAgentCards\(page, rows\)/);
  assert.match(APP, /ensureAgentCards\(page, connView\.rows\);\n  for \(const el of page\.querySelectorAll\("\.conn"\)\)/);
  const groups = [...HTML.matchAll(/data-conn-group="([a-z]+)"/g)].map((m) => m[1]);
  assert.deepEqual(groups, C.CONN_GROUPS.map((g) => g.id));
  assert.ok(HTML.indexOf('src="connections.js"') < HTML.indexOf('src="app/'));
});

test("a secret is only ever written, and a posting test asks first", () => {
  // Each secret field crosses as a `*Set` flag and is cleared on every sync.
  for (const flag of ["jiraTokenSet", "linearKeySet", "slackWebhookSet", "discordWebhookSet"]) assert.match(APP, new RegExp(`"${flag}"`));
  const sync = APP.slice(APP.indexOf("function syncShareSettingsUi"), APP.indexOf("async function setShare"));
  assert.match(sync, /for \(const \[id, , flag, empty\] of SHARE_SECRETS\) \{\s+\$\(id\)\.value = "";/);
  for (const id of ["set-wf-jira-token", "set-trk-linear-key", "set-slack-webhook", "set-discord-webhook", "set-jev-key"]) {
    assert.match(HTML, new RegExp(`id="${id}" type="password"`), `${id} is a password field`);
  }
  const run = APP.slice(APP.indexOf("async function runConnAction"), APP.indexOf("async function testConnection"));
  assert.match(run, /if \(send && !\(await uiDialog\(\{ message: sendConfirm\(row\)/);
  // A plain Test never posts.
  assert.match(APP, /async function testConnection\(id, send = false\)/);
});

test("the server's password is asked for, masked, and never kept by the page", () => {
  // No field holds it: a button opens a masked dialog, the backend holds it in memory.
  assert.doesNotMatch(HTML, /id="set-ssh-password" type="password"/);
  assert.match(HTML, /<button id="set-ssh-password" class="act-btn" type="button">Enter password…<\/button>/);
  assert.match(HTML, /never written to disk/);
  const ask = APP.slice(APP.indexOf("async function sshAskPassword"), APP.indexOf("async function setSsh"));
  assert.match(ask, /secret: true,/);
  assert.match(ask, /await setSsh\(\{ password \}\);/);
  assert.doesNotMatch(ask, /localStorage|save_gui_state|flushWorkspaces/);
  assert.match(APP, /if \(!multiline\) field\.type = secret \? "password" : "text";/);
  // Asked once per need: a Cancel is not asked again until the need comes back.
  const render = APP.slice(APP.indexOf("function renderSsh"), APP.indexOf("function refreshSsh"));
  assert.match(render, /if \(!view\.passwordNeeded\) sshAskedNeed = false;\s+else if \(!sshAskedNeed\) \{\s+sshAskedNeed = true;/);
});

test("the server setup shows its script before anything runs", () => {
  const dlg = APP.slice(APP.indexOf("function sshSetupDialog"), APP.indexOf("function sshWatchSetup"));
  assert.match(dlg, /This is what will run on \$\{view\.host\}/);
  assert.match(dlg, /sshSetupWords\(view\)/);
  assert.match(dlg, /if \(!view\.server\.script\) return uiAlert\(view\.server\.scriptError/);
  assert.ok(dlg.indexOf("view.server.script") < dlg.indexOf('invoke("ssh_tunnel_setup"'), "the script is on screen before the run");
  assert.match(dlg, /hideBrowserWebviews\(\);/);
  assert.match(dlg, /wireBackdropDismiss\(backdrop, done\)/);
  // Turning the tunnel on is confirmed, and advises against typing access.
  const on = APP.slice(APP.indexOf('$("set-ssh-on").addEventListener'));
  assert.match(on, /await uiConfirm\(/);
  assert.match(on, /Keep “Let paired devices type into sessions” off/);
});

test("the setup checklist's seen flag is a top-level field, like the tours", () => {
  assert.match(APP, /setup: \{ seen: setupSeen \},/);
  assert.match(APP, /if \(data\.setup && data\.setup\.seen\) setupSeen = true;/);
  assert.doesNotMatch(APP, /settings\.setupSeen/);
  assert.match(HTML, /id="setup-checklist-btn"/);
});
