// node --test gui/tests/ — smoke-render the ◉ Keepers view and its editor
// against a stub DOM: the real app.js bodies, so a name that is not in scope
// fails here rather than at click time in a webview with no console.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const APP = fs.readFileSync(path.join(__dirname, "..", "dist", "app.js"), "utf8");
const MODEL = fs.readFileSync(path.join(__dirname, "..", "dist", "keepers.js"), "utf8");

function sandboxFor(views, calls) {
  const win = {};
  vm.runInNewContext(MODEL, { window: win });
  const el = () => {
    const e = stubEl();
    e.add = () => {};
    return e;
  };
  const sandbox = {
    ...win,
    state: { sessions: [{ id: "s1", keeper: "ci", status: "Waiting", is_running: true }], open: new Map() },
    keepersPainting: false,
    document: { createElement: el, body: stubEl(), activeElement: null },
    Option: function (label, value) {
      this.label = label;
      this.value = value;
    },
    AGENT_BADGES: { claude: { short: "CC", title: "Claude Code" } },
    svgIcon: () => "<svg/>",
    escapeHtml: (s) => String(s),
    busyButton: async (_b, fn) => fn(),
    hideBrowserWebviews: () => {},
    fitAll: () => {},
    wireBackdropDismiss: () => {},
    uiConfirm: async () => false,
    uiChoice: async () => null,
    uiTextPrompt: async () => null,
    uiCheckChoice: async () => null,
    uiAlert: () => {},
    flashToast: () => {},
    copyText: () => {},
    openKeepersTab: () => {},
    syncKeepersView: () => {},
    setTimeout: () => {},
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "list_keepers") return views;
      if (cmd === "get_keeper_settings")
        return { enabled: true, dailyCalls: 24, sleepAfter: 20, slackStatus: "connected", remoteOn: true };
      if (cmd === "keeper_hook_info") return { url: "https://x/api/keepers/ci/hook", hasSecret: true };
      if (cmd === "keepers_for_item") return [];
      return {};
    },
  };
  vm.createContext(sandbox);
  for (const fn of [
    "renderKeepersView",
    "keepersHead",
    "keeperCardEl",
    "editKeeperFlow",
    "wakeEditor",
    "keeperHookRow",
    "wfKeepersFlow",
  ])
    vm.runInContext(extractFunction(APP, fn), sandbox);
  return sandbox;
}

const view = {
  keeper: {
    id: "ci",
    name: "CI watcher",
    agent: "claude",
    cwd: "/w",
    sessionId: "s1",
    wakes: [
      { id: "w1", on: { kind: "daily", at: "09:00", days: ["mon"] }, prompt: "brief", enabled: true },
      { id: "w2", on: { kind: "signal", signal: "ci-failing", project: "" }, prompt: "", enabled: true },
      { id: "w3", on: { kind: "every", minutes: 60 }, prompt: "look", enabled: false },
      { id: "w4", on: { kind: "github", repos: ["o/r"], from: [] }, prompt: "", enabled: true },
      { id: "w5", on: { kind: "tracker", tracker: "linear", label: "keeper" }, prompt: "", enabled: true },
      { id: "w6", on: { kind: "slack", channels: [], from: ["U1"] }, prompt: "", enabled: true },
      { id: "w7", on: { kind: "webhook" }, prompt: "", enabled: true },
    ],
    report: "slack:C01",
    propose: true,
  },
  home: "/k/ci",
  calls: [{ id: "c1", state: "pending", source: "you", text: "hi", at: 1 }],
  callsToday: 1,
  next: { w1: "09:00" },
  wakes: ["mon at 09:00", "when a PR's checks fail", "every hour", "on /keeper in o/r", "when a Linear issue gets the label keeper", "when asked on Slack", "on a signed webhook"],
};

test("the Keepers view renders its head and a card", async () => {
  const calls = [];
  const sb = sandboxFor([view], calls);
  const root = stubEl();
  await sb.renderKeepersView(root);
  const texts = descendants(root).map((e) => e.textContent).filter(Boolean);
  assert.ok(texts.includes("KEEPERS · 1"));
  assert.ok(texts.includes("CI watcher"));
  assert.ok(texts.includes("call due"), "idle with a call waiting");
  assert.ok(texts.some((t) => t.startsWith("⏰ mon at 09:00 · next 09:00")));
  assert.ok(texts.includes("Call…") && texts.includes("Remove…"));
  assert.ok(texts.includes("Slack · connected"));
  assert.ok(texts.includes("Copy address") && texts.includes("Rotate"), "the webhook row");
  assert.ok(texts.some((t) => t === "Replies to Slack C01 · may propose workflow items"));
  // Nothing changed: the second paint writes nothing.
  const before = root.children.length;
  await sb.renderKeepersView(root);
  assert.equal(root.children.length, before);
});

test("an empty list explains what a keeper is", async () => {
  const sb = sandboxFor([], []);
  const root = stubEl();
  await sb.renderKeepersView(root);
  assert.ok(descendants(root).some((e) => /a session with a charter/.test(e.innerHTML || "")));
});

test("the editor builds every kind of wake row", () => {
  const sb = sandboxFor([view], []);
  sb.editKeeperFlow(view);
  const dialog = sb.document.body.children[0];
  const texts = descendants(dialog).map((e) => e.textContent).filter(Boolean);
  assert.ok(texts.includes("Edit CI watcher"));
  assert.ok(texts.includes("minutes"), "the interval row");
  assert.ok(texts.includes("mon"), "the day toggles");
  assert.ok(texts.includes("＋ Add a wake"));
  assert.ok(
    descendants(dialog).some((e) => /May propose workflow items/.test(e.innerHTML || "")),
    "the propose box"
  );
});

test("an item with no keepers offers to make one", async () => {
  const calls = [];
  const sb = sandboxFor([view], calls);
  await sb.wfKeepersFlow({ project: "p", slug: "a", meta: { title: "A" } });
  assert.deepEqual(calls.map((c) => c[0]), ["keepers_for_item"]);
  assert.equal(JSON.stringify(calls[0][1]), JSON.stringify({ item: "p/a" }));
});
