// node --test gui/tests/ — the conversation composer's pure model.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { AGENTS } = require("./agents-fixture.js");
const c = require("../dist/composer.js");
const fs = require("node:fs");
const path = require("node:path");

// What the backend reports for each agent (the `caps` of `get_session_turns`).
const REPORTED = {
  claude: { label: "Claude Code", interject: true, interjectVia: "type", blocked: null, mode: { key: "shift-tab", chord: "shift+Tab", label: "⇧⇥ Mode", title: "Cycle the mode" }, stopKey: "esc" },
  omp: { label: "OMP", interject: true, interjectVia: "type", screenPanels: true, printsAnswers: true, blocked: null, mode: { key: "alt-shift-p", chord: "alt+shift+KeyP", label: "⌥⇧P Mode", title: "Toggle plan mode" }, stopKey: "esc" },
  hermes: { label: "Hermes", interject: true, interjectVia: "command", blocked: null, mode: { command: "yolo", chord: "shift+Tab", label: "⇧⇥ Mode", title: "Toggle YOLO mode" }, stopKey: "ctrl-c", stopGuardMs: 2000 },
};
const caps = (agent) => c.agentCaps(agent, REPORTED[agent]);

test("Stop names the agent's own key, and the wait where a second press does harm", () => {
  assert.equal(caps("hermes").stopKey, "ctrl-c");
  assert.match(c.stopTitle(caps("hermes")), /ctrl-c.*waits 2 s/);
  assert.doesNotMatch(c.stopTitle(caps("claude")), /waits/);
});

test("a slash token exists only at the start of the message", () => {
  assert.deepEqual(c.activeToken("/re", 3), { kind: "slash", query: "re", from: 0, to: 3 });
  assert.deepEqual(c.activeToken("/", 1), { kind: "slash", query: "", from: 0, to: 1 });
  assert.equal(c.activeToken("fix /re", 7), null, "a slash inside a sentence is text");
  assert.equal(c.activeToken("/review the diff", 16), null, "once the command has an argument the palette is done");
  assert.equal(c.activeToken("/review the diff", 3).to, 7, "the caret inside the word still replaces all of it");
});

test("an @ token starts a word and ends at whitespace", () => {
  assert.deepEqual(c.activeToken("look at @src/ap", 15), { kind: "mention", query: "src/ap", from: 8, to: 15 });
  assert.deepEqual(c.activeToken("@", 1), { kind: "mention", query: "", from: 0, to: 1 });
  assert.equal(c.activeToken("mail me@example.com", 19), null, "an address is not a mention");
  assert.equal(c.activeToken("see @a b", 8), null, "whitespace after the @ ends it");
  assert.deepEqual(c.activeToken("see @app.js now", 10), { kind: "mention", query: "app.j", from: 4, to: 11 });
});

test("completing replaces the token and leaves one space", () => {
  const tok = c.activeToken("see @ap and more", 7);
  const done = c.applyCompletion("see @ap and more", tok, c.atMention("src/app.js"));
  assert.equal(done.text, "see @src/app.js and more");
  assert.equal(done.caret, 4 + "@src/app.js".length + 1);
  const slash = c.applyCompletion("/re", c.activeToken("/re", 3), "/review");
  assert.equal(slash.text, "/review ");
  assert.equal(c.atMention("a b/c.md"), '@"a b/c.md"', "a path with a space is quoted");
});

test("a pasted or dropped file is an attachment: named, an image or not, never twice, ten at most", () => {
  assert.deepEqual(c.attachmentOf("/d/shot 1.PNG", "blob:1"), { path: "/d/shot 1.PNG", name: "shot 1.PNG", image: true, thumb: "blob:1" });
  assert.equal(c.attachmentOf("/d/notes.md").image, false);
  assert.equal(c.attachmentOf("/d/notes.md").thumb, "");
  const one = c.attachmentsAdd([], [c.attachmentOf("/a.png"), c.attachmentOf("/a.png"), null]);
  assert.deepEqual([one.list.length, one.dropped], [1, 0]);
  const many = c.attachmentsAdd(one.list, Array.from({ length: 12 }, (_, i) => c.attachmentOf(`/f${i}.txt`)));
  assert.deepEqual([many.list.length, many.dropped], [c.ATTACH_MAX, 3]);
});

test("attached paths go in ahead of the message, as a drop on the terminal puts them", () => {
  assert.equal(c.withAttachments("/d/shot\\ 1.png", "what is wrong here?  "), "/d/shot\\ 1.png what is wrong here?");
  assert.equal(c.withAttachments("/d/a.png", ""), "/d/a.png", "a file alone is a message");
  assert.equal(c.withAttachments("", "hi\n"), "hi");
  assert.equal(c.withAttachments("", "  "), "");
});

test("commands rank exact, prefix, word prefix, substring, then letters in order", () => {
  const list = [
    { name: "review", description: "Review a PR", source: "builtin" },
    { name: "code-review", description: "Review code", source: "skill" },
    { name: "preview", description: "", source: "user" },
    { name: "rewind", description: "Rewind", source: "builtin" },
    { name: "clear", description: "Clear the screen", source: "builtin" },
  ];
  assert.deepEqual(c.rankCommands(list, "review").map((r) => r.name), ["review", "code-review", "preview"]);
  assert.deepEqual(c.rankCommands(list, "/re").map((r) => r.name), ["review", "rewind", "code-review", "preview", "clear"]);
  assert.deepEqual(c.rankCommands(list, "rwd").map((r) => r.name), ["rewind"], "letters in order");
  assert.deepEqual(c.rankCommands(list, "screen").map((r) => r.name), ["clear"], "the description counts last");
  assert.equal(c.rankCommands(list, "").length, 5, "no query lists every command");
  assert.equal(c.rankCommands(list, "", 2).length, 2);
  assert.deepEqual(c.rankCommands(list, "zzz"), []);
  assert.deepEqual(c.rankCommands([{ name: "/x" }], "x")[0].name, "x", "a leading slash is dropped");
});

test("the palette's active row wraps", () => {
  assert.equal(c.paletteMove(0, 3, 1), 1);
  assert.equal(c.paletteMove(2, 3, 1), 0);
  assert.equal(c.paletteMove(0, 3, -1), 2);
  assert.equal(c.paletteMove(5, 0, 1), 0);
});

test("a file match splits into name and folder", () => {
  assert.deepEqual(c.fileRow("src/ui/app.js"), { rel: "src/ui/app.js", name: "app.js", dir: "src/ui" });
  assert.deepEqual(c.fileRow("README.md"), { rel: "README.md", name: "README.md", dir: "" });
});

test("history keeps what was sent, once, newest last, and is capped", () => {
  let h = [];
  h = c.pushHistory(h, "one");
  h = c.pushHistory(h, "one");
  h = c.pushHistory(h, "   ");
  h = c.pushHistory(h, "two  \n");
  assert.deepEqual(h, ["one", "two"]);
  for (let i = 0; i < 150; i++) h = c.pushHistory(h, `p${i}`);
  assert.equal(h.length, c.HISTORY_MAX);
  assert.equal(h[h.length - 1], "p149");
});

test("up walks to older prompts from the first line and down comes back to the draft", () => {
  const items = ["a", "b", "c"];
  let s = { items, index: -1, stash: "" };
  const up1 = c.historyStep(s, -1, "my draft", 3);
  assert.deepEqual([up1.index, up1.text, up1.stash], [2, "c", "my draft"]);
  const up2 = c.historyStep(up1, -1, "c", 1);
  assert.equal(up2.text, "b");
  const up3 = c.historyStep(up2, -1, "b", 1);
  assert.equal(up3.text, "a");
  assert.equal(c.historyStep(up3, -1, "a", 1), null, "nothing older: the caret moves");
  const down = c.historyStep(up3, 1, "a", 1);
  assert.equal(down.text, "b");
  const last = c.historyStep({ items, index: 2, stash: "my draft" }, 1, "c", 1);
  assert.deepEqual([last.index, last.text], [-1, "my draft"], "past the newest is the draft again");
  assert.equal(c.historyStep(s, 1, "x", 1), null, "down outside the history does nothing");
});

test("history does not take the arrows from a line below the first", () => {
  const s = { items: ["a"], index: -1, stash: "" };
  assert.equal(c.historyStep(s, -1, "line one\nline two", 15), null, "caret on the second line");
  assert.ok(c.historyStep(s, -1, "line one\nline two", 3), "caret on the first line");
  assert.equal(c.historyStep({ items: [], index: -1, stash: "" }, -1, "", 0), null, "no history");
  const browsing = { items: ["a\nb", "z"], index: 0, stash: "" };
  assert.equal(c.historyStep(browsing, 1, "a\nb", 0), null, "down from the first line of a two-line prompt moves the caret");
});

const key = (k, extra = {}) => ({ key: k, shiftKey: false, metaKey: false, ctrlKey: false, altKey: false, isComposing: false, ...extra });
const ctx = (extra = {}) => ({ paletteOpen: false, paletteHasItems: false, onFirstLine: true, onLastLine: true, browsing: false, ...extra });

test("Enter sends, shift-Enter is a new line, command-Enter sends too, option-Enter is the other mode", () => {
  assert.equal(c.keyAction(key("Enter"), ctx()), "send");
  assert.equal(c.keyAction(key("Enter", { shiftKey: true }), ctx()), "none");
  assert.equal(c.keyAction(key("Enter", { metaKey: true }), ctx()), "send");
  assert.equal(c.keyAction(key("Enter", { ctrlKey: true }), ctx()), "send");
  assert.equal(c.keyAction(key("Enter", { altKey: true }), ctx()), "send-alt");
  assert.equal(c.keyAction(key("Enter", { isComposing: true }), ctx()), "none", "an IME's Enter is not a send");
  assert.equal(c.keyAction(key("Enter", { keyCode: 229 }), ctx()), "none", "nor is the one WebKit sends after it");
  assert.equal(c.keyAction(key("Enter"), ctx({ touch: true })), "none", "Return on a phone is a new line");
  assert.equal(c.keyAction(key("Enter", { metaKey: true }), ctx({ touch: true })), "send");
  assert.equal(c.keyAction(key("Enter"), ctx({ touch: true, paletteOpen: true, paletteHasItems: true })), "palette-accept");
  assert.equal(c.keyAction(key("Enter"), ctx({ paletteOpen: true, paletteHasItems: true, paletteWaiting: true })), "palette-wait", "the rows shown are the last word's");
});

test("an open palette takes the arrows, Tab and Enter, and Escape closes it", () => {
  const open = ctx({ paletteOpen: true, paletteHasItems: true });
  assert.equal(c.keyAction(key("ArrowDown"), open), "palette-next");
  assert.equal(c.keyAction(key("ArrowUp"), open), "palette-prev");
  assert.equal(c.keyAction(key("Tab"), open), "palette-accept");
  assert.equal(c.keyAction(key("Enter"), open), "palette-accept");
  assert.equal(c.keyAction(key("Escape"), open), "palette-close");
  const empty = ctx({ paletteOpen: true, paletteHasItems: false });
  assert.equal(c.keyAction(key("Enter"), empty), "send", "a command nobody lists is sent as typed");
  assert.equal(c.keyAction(key("Tab"), empty), "none");
});

test("the arrows browse the history only on the first and last line", () => {
  assert.equal(c.keyAction(key("ArrowUp"), ctx()), "history-prev");
  assert.equal(c.keyAction(key("ArrowUp"), ctx({ onFirstLine: false })), "none");
  assert.equal(c.keyAction(key("ArrowDown"), ctx({ browsing: true })), "history-next");
  assert.equal(c.keyAction(key("ArrowDown"), ctx({ browsing: false })), "none", "down with nothing to come back to");
  assert.equal(c.keyAction(key("ArrowUp", { shiftKey: true }), ctx()), "none", "a selection is not history");
});

const sess = (o = {}) => ({ id: "s", agent: "claude", is_running: true, status: "Waiting", ...o });

test("idle sends, working sends into the turn for Claude Code and queues elsewhere, asleep resumes", () => {
  const idle = c.sendMode({ session: sess(), caps: caps("claude") });
  assert.deepEqual([idle.state, idle.canSend, idle.primary.label, idle.primary.when, idle.alt], ["ready", true, "Send", "auto", null]);
  for (const status of ["Thinking", "Running", "Starting"]) {
    const m = c.sendMode({ session: sess({ status }), caps: caps("claude") });
    if (status === "Starting") {
      assert.deepEqual([m.state, m.primary.label, m.primary.when, m.alt], ["working", "Queue", "auto", null], "nothing takes input while it is starting");
    } else {
      assert.deepEqual([m.state, m.primary.label, m.primary.when], ["working", "Send", "now"], "typed text is taken mid-turn, as in its terminal");
      assert.deepEqual([m.alt.label, m.alt.when], ["Queue", "auto"]);
    }
  }
  const steer = c.sendMode({ session: sess({ status: "Thinking", agent: "hermes" }), caps: caps("hermes") });
  assert.deepEqual([steer.primary.label, steer.alt.label], ["Queue", "Interject now"], "a command is not plain typing: it stays the other choice");
  assert.equal(c.sendMode({ session: sess({ status: "Thinking" }), caps: { ...caps("claude"), blocked: "stopped" } }).primary.when, "auto", "nothing is typed into a session with no PTY");
  assert.match(c.altTitle(c.sendMode({ session: sess({ status: "Thinking" }), caps: caps("claude") }), caps("claude")), /idle/);
  assert.equal(c.sendMode({ session: sess({ status: "Thinking", agent: "omp" }), caps: caps("omp") }).primary.when, "now", "OMP takes it mid-turn, as in its terminal");
  assert.equal(c.sendMode({ session: sess({ status: "Thinking", agent: "hermes" }), caps: caps("hermes") }).alt.when, "now", "Hermes interjects through /steer");
  assert.match(c.altTitle(steer, caps("hermes")), /own command/);
  assert.equal(c.sendMode({ session: sess({ status: "Thinking" }) }).alt, null, "until the backend has reported, nothing is offered");
  const asleep = c.sendMode({ session: sess({ is_running: false, status: "idle" }) });
  assert.deepEqual([asleep.state, asleep.primary.label, asleep.canSend], ["asleep", "Resume and send", true]);
  assert.match(c.sendMode({ session: sess({ is_running: false, status: "Errored" }) }).note, /error/);
});

test("a question on screen blocks sending but not typing; a shell or a lost session blocks both", () => {
  const q = c.sendMode({ session: sess({ status: "Prompting" }) });
  assert.deepEqual([q.state, q.canSend, q.canType], ["question", false, true]);
  assert.match(q.note, /Answer it first/);
  const shell = c.sendMode({ session: sess(), shell: true });
  assert.deepEqual([shell.state, shell.canSend, shell.canType], ["shell", false, false]);
  const gone = c.sendMode({ session: null });
  assert.deepEqual([gone.state, gone.canSend, gone.canType], ["gone", false, false]);
  assert.match(gone.note, /gone/);
});

test("the alternate key takes the other mode, and nothing when there is none", () => {
  const working = c.sendMode({ session: sess({ status: "Thinking" }), caps: caps("claude") });
  assert.equal(c.whenFor(working, false), "now");
  assert.equal(c.whenFor(working, true), "auto");
  assert.equal(c.whenFor(c.sendMode({ session: sess() }), true), null);
});

test("a pending prompt is settled by the turn that holds it, once each", () => {
  const t0 = 1_000_000;
  let p = c.pendingAdd([], "fix the test", t0);
  p = c.pendingAdd(p, "fix the test", t0 + 10);
  assert.equal(p.length, 2);
  const turns = [{ startedAt: t0 + 2000, prompt: "fix  the\ntest" }];
  const left = c.reconcilePending(p, turns, t0 + 3000);
  assert.equal(left.length, 1, "one turn settles one prompt");
  assert.equal(left[0].text, "fix the test");
  assert.deepEqual(c.reconcilePending(p, [{ startedAt: t0 + 2000, prompt: "fix the test" }, { startedAt: t0 + 4000, prompt: "fix the test" }], t0 + 5000), []);
});

test("an older turn with the same words does not settle a new prompt", () => {
  const t0 = 1_000_000;
  const p = c.pendingAdd([], "continue", t0);
  assert.equal(c.reconcilePending(p, [{ startedAt: t0 - 60000, prompt: "continue" }], t0 + 1000).length, 1);
});

test("a turn that appended attachments to the prompt still settles it", () => {
  const t0 = 1_000_000;
  const p = c.pendingAdd([], "look at this screenshot", t0);
  assert.equal(c.reconcilePending(p, [{ startedAt: t0 + 100, prompt: "look at this screenshot\n[Image #1]" }], t0 + 500).length, 0);
  const short = c.pendingAdd([], "ok", t0);
  assert.equal(c.reconcilePending(short, [{ startedAt: t0 + 100, prompt: "ok then do it" }], t0 + 500).length, 1, "a short prompt matches whole only");
});

test("a message sent into a turn settles on that turn's own step, once", () => {
  const t0 = 1_000_000;
  let p = c.pendingAdd([], "also check the tests", t0);
  p = c.pendingAdd(p, "also check the tests", t0 + 10);
  const turn = (steps) => [{ prompt: "go", startedAt: t0 - 60_000, steps }];
  assert.equal(c.reconcilePending(p, turn([{ kind: "tool", at: t0 }]), t0 + 1000).length, 2, "not in the transcript yet");
  assert.equal(c.reconcilePending(p, turn([{ kind: "you", detail: "also check the tests", at: t0 + 500 }]), t0 + 1000).length, 1, "one step settles one prompt");
  assert.equal(c.reconcilePending(p, turn([{ kind: "you", detail: "also check the tests", at: t0 - 30_000 }]), t0 + 1000).length, 2, "an older message with the same words is not it");
  const withFile = c.pendingAdd([], "/tmp/a.png look", t0, "look");
  assert.equal(c.reconcilePending(withFile, [{ prompt: "[Image #1] look", startedAt: t0 + 100 }], t0 + 1000).length, 0, "a file's path recorded as a placeholder");
});

test("a slash command's bubble goes quickly: it may start no turn", () => {
  const t0 = 1_000_000;
  const p = c.pendingAdd([], "/clear", t0);
  assert.equal(c.reconcilePending(p, [], t0 + 5000).length, 1);
  assert.equal(c.reconcilePending(p, [], t0 + 5000)[0].late, false);
  assert.equal(c.reconcilePending(p, [], t0 + 9000).length, 0);
});

test("two dialogs asking the same thing about different commands are two questions", () => {
  const prompt = (about) => ({ question: "Do you want to proceed?", about, choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] });
  assert.notEqual(c.questionView({ prompt: prompt("cargo test") }).key, c.questionView({ prompt: prompt("rm -rf target") }).key);
});

test("a pending prompt turns late, then is dropped", () => {
  const t0 = 1_000_000;
  const p = c.pendingAdd([], "hello there friend", t0);
  assert.equal(c.reconcilePending(p, [], t0 + 1000)[0].late, false);
  assert.equal(c.reconcilePending(p, [], t0 + c.PENDING_LATE_MS + 1)[0].late, true);
  assert.deepEqual(c.reconcilePending(p, [], t0 + c.PENDING_DROP_MS + 1), []);
});

test("queued prompts keep their position for cancelling", () => {
  assert.deepEqual(c.queuedView(["a", "b\nc"]), [
    { index: 0, text: "a", lines: 1 },
    { index: 1, text: "b\nc", lines: 2 },
  ]);
  assert.deepEqual(c.queuedView(undefined), []);
});

test("the question card has one choice per numbered option, in order", () => {
  const v = c.questionView({ prompt: { question: "Do you want to proceed?", choices: [{ key: "2", label: "Yes, and don't ask again" }, { key: "1", label: "Yes" }, { key: "3", label: "No" }] }, hash: "h" });
  assert.equal(v.question, "Do you want to proceed?");
  assert.deepEqual(v.choices.map((x) => x.key), ["1", "2", "3"]);
  assert.ok(v.choices.every((x) => !("primary" in x)), "no option leads: the first is often the one to approve unread");
  assert.equal(v.range, "1–3");
  assert.equal(c.questionView({ prompt: null, hash: "h" }), null);
  assert.equal(c.questionView({ prompt: { question: "x", choices: [] } }), null);
  assert.equal(c.questionView({ prompt: { question: "x", choices: [{ key: "enter", label: "y" }] } }), null, "only digits answer");
  assert.equal(c.questionView(null), null);
});

test("a dialog whose questions are all answered still offers the row that sends them", () => {
  const v = c.questionView({ prompt: { question: null, about: "✓ Which color?", choices: [], action: "Submit", walk: true } });
  assert.deepEqual([v.choices.length, v.range, v.action, v.multi], [0, "", "Submit", false]);
  assert.equal(c.questionHint(v), "", "no key to press on the card");
});

test("sending again ends what a command printed, not a panel the terminal holds", () => {
  const next = c.panelsRest([{ id: "a", live: true, lines: [] }, { id: "b", live: true, screen: true, lines: [] }]);
  assert.deepEqual(next.map((p) => p.live), [false, true]);
  assert.deepEqual(c.panelsRest(null), []);
});

test("a question's view carries descriptions, ticks, the typed option and how it is confirmed", () => {
  const prompt = { question: "Which?", about: "Ask · Fruits", choices: [{ key: "1", label: "Apple", detail: "crisp", checked: true }, { key: "2", label: "Type something else", checked: false, typed: true }], action: "Submit", steps: false, cursor: 0 };
  const v = c.questionView({ prompt });
  assert.deepEqual(v.choices, [{ key: "1", label: "Apple", detail: "crisp", checked: true, typed: false }, { key: "2", label: "Type something else", detail: "", checked: false, typed: true }]);
  assert.deepEqual([v.multi, v.action, v.steps, v.about], [true, "Submit", false, "Ask · Fruits"]);
  assert.equal(c.questionKey("1", v), "1", "a digit ticks");
  assert.equal(c.questionKey("2", v), null, "the typed option takes text, not its digit");
  assert.equal(c.questionHint(v, {}), "Press 1–2 to tick, then Submit");
  assert.equal(c.questionHint(v, { inField: true }), "Tick what applies, then Submit");
  // The cursor moving is a different screen: the card must show the new one.
  assert.notEqual(c.questionView({ prompt: { ...prompt, cursor: 1 } }).key, v.key);
  const plain = c.questionView({ prompt: { question: "q", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] } });
  assert.deepEqual([plain.multi, plain.action, plain.choices[0].checked], [false, "", null]);
});

test("a digit answers only an offered choice, and only with no text field holding the keyboard", () => {
  const v = c.questionView({ prompt: { question: "q", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] } });
  assert.equal(c.questionKey("2", v, { inField: false }), "2");
  assert.equal(c.questionKey("2", v), "2", "no field named: none has it");
  assert.equal(c.questionKey("3", v, { inField: false }), null, "not offered");
  assert.equal(c.questionKey("1", v, { inField: true }), null, "the digit belongs to the text");
  assert.equal(c.questionKey("1", null, { inField: false }), null);
  assert.equal(c.questionKey("a", v, { inField: false }), null);
});

test("the hint comes from the same rule: card or composer", () => {
  const v = c.questionView({ prompt: { question: "q", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }, { key: "3", label: "Maybe" }] } });
  assert.equal(c.questionHint(v, { inField: false }), "Press 1–3 to answer");
  assert.equal(c.questionHint(v, { inField: true }), "Click a choice, or Shift+Tab to the card and press 1–3");
  assert.equal(c.questionHint(null, {}), "");
});

test("no choice of the question card leads, in the model or the styles", () => {
  const css = fs.readFileSync(path.join(__dirname, "../dist/style.css"), "utf8");
  assert.doesNotMatch(css, /\.conv-choice[^{]*\.primary|\.conv-choice\.primary/);
  const app = require("./app-src").appSource();
  assert.doesNotMatch(app.slice(app.indexOf("function convQuestionPaint"), app.indexOf("async function convAnswer")), /primary/);
});

const NOW = 10_000_000;
test("the strip names the agent and the model, and says only what the thread cannot", () => {
  const last = { startedAt: NOW - 72000, end: "working" };
  const working = c.stripView({ session: sess({ status: "Thinking" }), agentName: "Claude Code", model: "opus", last, queued: 2, now: NOW });
  assert.deepEqual([working.agent, working.model, working.tone, working.queued, working.text], ["Claude Code", "opus", "working", 2, ""]);
  assert.equal(c.stripView({ session: sess({ status: "Thinking" }), last: { end: "finished", startedAt: 1 }, now: NOW }).tone, "working", "no turn under way yet");
  const question = c.stripView({ session: sess({ status: "Prompting" }), now: NOW });
  assert.deepEqual([question.tone, question.text], ["question", ""], "the question card says it");
  const mid = c.stripView({ session: sess(), last: { end: "working", startedAt: NOW - 30000, endedAt: NOW - 5000 }, now: NOW });
  assert.equal(mid.tone, "working", "the screen says waiting, the transcript says mid-turn");
  assert.equal(c.stripView({ session: sess(), last: { end: "working", startedAt: NOW - 900000, endedAt: NOW - 600000 }, now: NOW }).tone, "waiting", "an old unfinished turn is not trusted");
  const waiting = c.stripView({ session: sess(), last: { end: "finished", startedAt: NOW - 90000, endedAt: NOW - 60000 }, now: NOW });
  assert.deepEqual([waiting.tone, waiting.text], ["waiting", ""], "the last answer says it");
  const asleep = c.stripView({ session: sess({ is_running: false, status: "idle" }), now: NOW });
  assert.deepEqual([asleep.tone, asleep.text], ["asleep", "Asleep: sending resumes it"]);
  const errored = c.stripView({ session: sess({ is_running: false, status: "Errored" }), now: NOW });
  assert.deepEqual([errored.tone, errored.text], ["error", "Stopped with an error"]);
  const gone = c.stripView({ session: null, now: NOW });
  assert.deepEqual([gone.tone, gone.text], ["gone", "Session ended"]);
});

test("a turn is mid-way only while it wrote lately", () => {
  assert.equal(c.midTurn({ end: "working", startedAt: NOW - 90000, endedAt: NOW - 1000 }, NOW), true);
  assert.equal(c.midTurn({ end: "working", startedAt: NOW - 90000, endedAt: NOW - 61000 }, NOW), false);
  assert.equal(c.midTurn({ end: "finished", startedAt: NOW - 9000, endedAt: NOW - 1000 }, NOW), false);
  assert.equal(c.midTurn(null, NOW), false);
});

test("a turn the transcript leaves open is over once the agent sits at its prompt", () => {
  const open = (quiet) => ({ end: "working", startedAt: NOW - 90000, endedAt: NOW - quiet });
  const running = { is_running: true, status: "Waiting" };
  const atPrompt = { ...running, at_prompt: true };
  assert.equal(c.turnLive(running, open(600000), NOW), true, "no sighting of its prompt: the transcript decides");
  assert.equal(c.turnLive(atPrompt, open(c.AT_PROMPT_SETTLE_MS), NOW), false, "at its prompt and quiet: not working");
  assert.equal(c.turnLive(atPrompt, open(2000), NOW), true, "a prompt just sent may predate the sighting");
  assert.equal(c.turnLive(atPrompt, null, NOW), false);
  assert.equal(c.turnLive({ is_running: false }, open(0), NOW), false);
  assert.equal(c.turnLive(null, open(0), NOW), false);
  const strip = c.stripView({ session: atPrompt, last: open(20000), now: NOW });
  assert.equal(strip.tone, "waiting", "the strip agrees: waiting for you, not working");
  assert.equal(c.stripView({ session: atPrompt, last: open(5000), now: NOW }).tone, "working");
});

test("a running figure moves every second", () => {
  assert.equal(c.elapsed(0), "0 s");
  assert.equal(c.elapsed(42500), "42 s");
  assert.equal(c.elapsed(72000), "1 m 12 s");
  assert.equal(c.elapsed(3_900_000), "1 h 05 m");
});

test("the live line has the elapsed time and the step under way", () => {
  const view = { status: "working", run: { startedAt: NOW - 5000 }, blocks: [{ kind: "tools", steps: [{ text: "Read a.rs", current: false }, { text: "Running tests", current: true }] }] };
  assert.deepEqual(c.liveLine(view, NOW), { text: "Working… 5 s", step: "Running tests" });
  assert.equal(c.liveLine({ ...view, status: "finished" }, NOW), null);
  assert.equal(c.liveLine(null, NOW), null);
  assert.equal(c.liveLine({ status: "working", run: {}, blocks: [] }, NOW).text, "Working…");
});

test("the transcript is read fast while busy and slowly otherwise", () => {
  assert.equal(c.pollDue(0, NOW, false), true, "never read");
  assert.equal(c.pollDue(NOW - 1000, NOW, false), false);
  assert.equal(c.pollDue(NOW - 1000, NOW, true), true);
  assert.equal(c.pollDue(NOW - 2500, NOW, false), true);
  assert.ok(c.POLL_FAST_MS < c.POLL_IDLE_MS);
});

test("a turn that starts or ends between two reads moves the session's state", () => {
  const t = (startedAt, end) => ({ startedAt, end });
  assert.equal(c.turnMoved([t(1, "finished")], [t(1, "finished"), t(9)]), true, "a new turn started");
  assert.equal(c.turnMoved([t(1)], [t(1, "finished")]), true, "the turn under way ended");
  assert.equal(c.turnMoved([t(1)], [t(1, "working")]), false, "still working: one more step is no move");
  assert.equal(c.turnMoved([t(1, "finished")], [t(1, "finished")]), false);
  assert.equal(c.turnMoved([], [t(1)]), true, "the first turn");
  assert.equal(c.turnMoved([], []), false);
});

test("a held read is made again at once after a change or a full wait, else at the tick's pace", () => {
  const hold = c.TURNS_HOLD_MS;
  assert.equal(c.holdAgain("1:1", { turns: [], stamp: "2:2" }, 40, hold), true, "the transcript moved");
  assert.equal(c.holdAgain("1:1", { caps: {} }, hold, hold), true, "held the whole wait: nothing changed");
  assert.equal(c.holdAgain("1:1", { caps: {} }, 5, hold), false, "answered at once with nothing new");
  assert.equal(c.holdAgain("1:1", { turns: [], stamp: "1:1" }, 5, hold), false, "the same stamp is no change");
  assert.equal(c.holdAgain("1:1", null, hold, hold), false, "a failed read backs off");
});

test("no name the composer publishes on window is published or declared by another script", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const vm = require("node:vm");
  const dir = path.join(__dirname, "..", "dist");
  const mine = Object.keys(c);
  const clash = [];
  const appParts = fs.readdirSync(path.join(dir, "app")).map((x) => `app/${x}`);
  for (const f of [...fs.readdirSync(dir).filter((x) => x.endsWith(".js") && x !== "composer.js"), ...appParts]) {
    const src = fs.readFileSync(path.join(dir, f), "utf8");
    // Another script's own globals: a top-level declaration or a window export.
    for (const n of mine) if (new RegExp(`^(?:async )?(?:function|const|let|var|class)\\s+${n}\\b`, "m").test(src)) clash.push(`${n} declared in ${f}`);
    if (f.startsWith("app/")) continue;
    const win = {};
    try {
      vm.runInNewContext(src, { window: win, module: undefined, document: undefined });
    } catch (_) {
      continue; // needs the page's globals; the declaration scan above still ran
    }
    for (const n of mine) if (n in win) clash.push(`${n} exported by ${f}`);
  }
  assert.deepEqual(clash, []);
});

test("the composer works from what the backend reports, and offers nothing before it has", () => {
  const claude = caps("claude");
  assert.deepEqual([claude.loaded, claude.label, claude.interject, claude.mode.key, claude.stopKey], [true, "Claude Code", true, "shift-tab", "esc"]);
  assert.equal(c.agentCaps(undefined, REPORTED.claude).glyph.mark, c.agentMark("claude").mark, "a row without an agent is the base one");
  const early = c.agentCaps("hermes");
  assert.deepEqual([early.loaded, early.interject, early.mode, early.stopKey], [false, false, null, ""], "no table guesses for it");
  assert.equal(c.agentCaps("omp", { ...REPORTED.omp, interject: true }).interject, true, "what the backend reports is what counts");
  assert.equal(c.primaryAction({ mode: c.sendMode({ session: sess({ status: "Thinking" }) }), tone: "working", caps: early }).kind, "send", "no Stop before the key is known");
});

test("a mark is moved by how far its ink sits from the middle of its box", () => {
  // Ink in the middle already: nothing to move.
  const centred = { width: 10, actualBoundingBoxLeft: 0, actualBoundingBoxRight: 10, actualBoundingBoxAscent: 6, actualBoundingBoxDescent: -2, fontBoundingBoxAscent: 9, fontBoundingBoxDescent: 1 };
  assert.deepEqual(c.inkShift(centred), { dx: 0, dy: 0 });
  // Ink to the left and low: moved right and up.
  const low = { ...centred, actualBoundingBoxRight: 6, actualBoundingBoxAscent: 4, actualBoundingBoxDescent: 0 };
  assert.deepEqual(c.inkShift(low), { dx: 2, dy: -2 });
  // A browser that reports no boxes moves nothing sideways.
  assert.equal(c.inkShift({ width: 8, actualBoundingBoxRight: 8 }).dx, 0);
});

test("the accent hue is the glyph's own default; the others are painted", () => {
  const css = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "dist", "style.css"), "utf8");
  assert.match(css, /\.conv-glyph \{ --hue: var\(--accent\)/);
});

test("each agent has a distinct mark in a theme colour the stylesheet paints", () => {
  const fs = require("node:fs");
  const css = fs.readFileSync(require("node:path").join(__dirname, "..", "dist", "style.css"), "utf8");
  const marks = AGENTS.map((a) => c.agentGlyph(caps(a.id)));
  assert.equal(new Set(marks.map((m) => m.mark)).size, AGENTS.length, "no two agents share a mark");
  for (const a of AGENTS) assert.ok(c.GLYPH_HUES.includes(a.hue), `${a.id}'s hue (Harness::glyph) is a theme hue`);
  for (const h of c.GLYPH_HUES.filter((x) => x !== "accent")) assert.ok(css.includes(`.conv-glyph[data-hue="${h}"]`), `${h} is painted`);
  assert.deepEqual(c.agentGlyph(c.agentCaps("future-cli", { label: "Future" })), { mark: "F", hue: "accent" }, "an unknown agent gets its initial");
  assert.equal(c.agentGlyph({ label: "X", glyph: { mark: "Q", hue: "#ff0000" } }).hue, "accent", "a colour that is not a theme hue is refused");
});

test("the card takes the status colour, and the stylesheet knows every tone", () => {
  const fs = require("node:fs");
  const css = fs.readFileSync(require("node:path").join(__dirname, "..", "dist", "style.css"), "utf8");
  assert.deepEqual(["working", "question", "error", "waiting", "asleep", "gone", "x"].map(c.composeTone), ["working", "question", "error", "idle", "idle", "idle", "idle"]);
  for (const t of c.COMPOSE_TONES.filter((x) => x !== "idle")) assert.ok(css.includes(`.conv-compose[data-tone="${t}"]`), `${t} is painted`);
});

test("one round button: Stop while it works and the field is empty, Send otherwise", () => {
  const working = c.sendMode({ session: { is_running: true, status: "Thinking", agent: "claude" }, caps: caps("claude") });
  const cl = caps("claude");
  assert.deepEqual(c.primaryAction({ mode: working, tone: "working", hasText: false, caps: cl }), { kind: "stop", label: "Stop", disabled: false });
  assert.equal(c.primaryAction({ mode: working, tone: "working", hasText: false, caps: cl, locked: true }).disabled, true, "locked after a press that must not repeat");
  const typed = c.primaryAction({ mode: working, tone: "working", hasText: true, caps: cl });
  assert.deepEqual([typed.kind, typed.label, typed.disabled], ["send", "Send", false], "text in the field goes into the turn");
  const idle = c.sendMode({ session: { is_running: true, status: "Waiting" } });
  assert.deepEqual(c.primaryAction({ mode: idle, tone: "waiting", hasText: false }), { kind: "send", label: "Send", disabled: true }, "nothing to send");
  assert.equal(c.primaryAction({ mode: idle, tone: "waiting", hasText: true }).disabled, false);
  assert.equal(c.primaryAction({ mode: working, tone: "working", hasText: true, sending: true, caps: cl }).disabled, true, "one send at a time");
  const asking = c.sendMode({ session: { is_running: true, status: "Prompting" } });
  assert.deepEqual(c.primaryAction({ mode: asking, tone: "question", hasText: true }).kind, "send");
  assert.equal(c.primaryAction({ mode: asking, tone: "question", hasText: true }).disabled, true, "a question is answered, not typed over");
  assert.equal(c.primaryAction({ mode: c.sendMode({ session: null }), tone: "gone", hasText: true }).disabled, true);
});

test("the welcome shows for a writable session with an empty, read transcript", () => {
  const writable = c.sendMode({ session: { is_running: true, status: "Waiting" } });
  assert.equal(c.showWelcome({ turns: 0, mode: writable }), true);
  assert.equal(c.showWelcome({ turns: 0, mode: writable, loaded: false }), false, "not while loading");
  assert.equal(c.showWelcome({ turns: 1, mode: writable }), false);
  assert.equal(c.showWelcome({ turns: 0, pending: 1, mode: writable }), false, "a prompt is on its way");
  assert.equal(c.showWelcome({ turns: 0, mode: c.sendMode({ session: null }) }), false, "a gone session offers nothing to start");
  assert.equal(c.showWelcome({ turns: 0, mode: c.sendMode({ session: { is_running: true, status: "Waiting" }, shell: true }) }), false);
});

test("the welcome names the agent and offers openings that are text for the field", () => {
  const v = c.welcomeView({ caps: caps("omp"), cwd: "/w/app/" });
  assert.equal(v.title, "What should OMP do?");
  assert.equal(v.glyph.mark, c.agentMark("omp").mark);
  assert.match(v.hint, /app/);
  assert.ok(v.suggestions.length >= 3 && v.suggestions.length <= 4);
  for (const s of v.suggestions) assert.ok(s.label.length < 28 && s.text.length > s.label.length && !/\n/.test(s.text), s.label);
  assert.equal(new Set(v.suggestions.map((s) => s.label)).size, v.suggestions.length);
  assert.doesNotMatch(c.welcomeView({ caps: caps("claude") }).hint, /in $/, "no folder, no dangling clause");
});

test("only a node never seen before animates in, and the first paint animates nothing", () => {
  assert.deepEqual(c.newKeys(null, ["a", "b"]), []);
  assert.deepEqual(c.newKeys(new Set(["a"]), ["a", "b", "c"]), ["b", "c"]);
  assert.deepEqual(c.newKeys(new Set(["a", "b"]), ["a", "b"]), [], "a repaint of what is there is silent");
});

test("the send mode follows the reported capability, not the agent's name", () => {
  assert.ok(c.sendMode({ session: sess({ status: "Thinking", agent: "omp" }), caps: c.agentCaps("omp", REPORTED.omp) }).alt);
  assert.equal(c.sendMode({ session: sess({ status: "Thinking", agent: "omp" }), caps: c.agentCaps("omp", { ...REPORTED.omp, interject: false }) }).alt, null);
  assert.equal(c.sendMode({ session: sess({ status: "Thinking" }), caps: c.agentCaps("claude", { ...REPORTED.claude, interject: false }) }).alt, null);
});

test("a mode chord is its modifiers and its key code, exactly", () => {
  const ev = (o) => ({ code: "", shiftKey: false, altKey: false, ctrlKey: false, metaKey: false, ...o });
  assert.equal(c.chordMatches("shift+Tab", ev({ code: "Tab", shiftKey: true })), true);
  assert.equal(c.chordMatches("shift+Tab", ev({ code: "Tab" })), false, "Tab alone moves the focus");
  assert.equal(c.chordMatches("shift+Tab", ev({ code: "Tab", shiftKey: true, ctrlKey: true })), false, "another modifier is another key");
  assert.equal(c.chordMatches("alt+shift+KeyP", ev({ code: "KeyP", shiftKey: true, altKey: true })), true, "by code: Option changes the character");
  assert.equal(c.chordMatches("alt+shift+KeyP", ev({ code: "KeyP", shiftKey: true })), false, "a capital P is typed");
  assert.equal(c.chordMatches("", ev({ code: "" })), false);
  const key = (o, ctx) => c.keyAction({ key: "Tab", ...ev(o) }, { modeChord: "shift+Tab", ...ctx });
  assert.equal(key({ code: "Tab", shiftKey: true }), "mode");
  assert.equal(key({ code: "Tab", shiftKey: true }, { paletteOpen: true, paletteHasItems: true }), "mode", "the palette takes plain Tab only");
  assert.equal(key({ code: "Tab", shiftKey: true }, { modeChord: "" }), "none", "no switch while the mode cannot change");
  assert.equal(key({ code: "Tab", shiftKey: true, isComposing: true }), "none");
});

test("a mode switch says where it landed, or that it waits", () => {
  const mode = { modes: [{ name: "plan mode", label: "Plan", detail: "plans" }, { name: "auto mode", label: "Auto", detail: "acts" }] };
  assert.equal(c.modeNotice({ mode, was: "auto mode", now: "plan mode" }), "Mode: Plan");
  assert.deepEqual([c.modeLabel(mode, "auto mode"), c.modeLabel(mode, "bypass permissions"), c.modeLabel(mode, "")], ["Auto", "Bypass permissions", "Mode"]);
  assert.deepEqual(c.modeRows(mode, "auto mode").map((r) => [r.value, r.name, r.current]), [["plan mode", "Plan", false], ["auto mode", "Auto", true]]);
  assert.equal(c.modeNotice({ was: "plan mode", now: "plan mode" }), "Mode switch sent");
  assert.equal(c.modeNotice({ was: "", now: "" }), "Mode switch sent", "a screen that names no mode");
  assert.equal(c.modeNotice({ was: "asks first", now: "asks first", outcome: "queued" }), "The mode changes when the session is next idle");
  assert.match(c.keyHints(caps("omp"), c.sendMode({ session: sess({ agent: "omp" }), caps: caps("omp") }), { modeChord: "alt+shift+KeyP" }), /⌥⇧P mode/);
});

test("key hints name only the keys that do something here", () => {
  const working = c.sendMode({ session: sess({ status: "Thinking" }), caps: caps("claude") });
  assert.match(c.keyHints(caps("claude"), working), /⌥↵ queue/);
  assert.match(c.keyHints(caps("hermes"), c.sendMode({ session: sess({ status: "Thinking", agent: "hermes" }), caps: caps("hermes") })), /⌥↵ interject/);
  assert.doesNotMatch(c.keyHints(caps("claude"), c.sendMode({ session: sess(), caps: caps("claude") })), /⌥↵/);
  const none = { ...caps("omp"), interject: false, interjectVia: null };
  assert.doesNotMatch(c.keyHints(none, c.sendMode({ session: sess({ status: "Thinking", agent: "omp" }), caps: none })), /interject/);
  assert.equal(c.keyHints(caps("claude"), c.sendMode({ session: null })), "", "a session that is gone has no keys to teach");
});

test("a refusal of the backend splits into its machine prefix and its words", () => {
  assert.deepEqual(c.refusal("prompting: a question is on screen"), { code: "prompting", text: "a question is on screen" });
  assert.deepEqual(c.refusal(new Error("screen-changed: not the one you saw")), { code: "screen-changed", text: "not the one you saw" });
  assert.deepEqual(c.refusal("connection refused: no daemon"), { code: "", text: "" }, "an unknown prefix is not a refusal");
  for (const code of c.REFUSALS) assert.equal(c.refusal(`${code}: x`).code, code);
});

test("REFUSALS is exactly the set the backend's table pins", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/conversation_input.rs"), "utf8");
  const table = rust.slice(rust.indexOf("fn every_refusal_leads_with_its_machine_prefix"));
  const pinned = [...table.slice(0, table.indexOf("fn when_and_outcome_words")).matchAll(/"([a-z]+(?:-[a-z]+)*):"/g)].map((m) => m[1]);
  assert.ok(pinned.length >= 10, "the table was found");
  const message = rust.slice(rust.indexOf("pub fn message(self)"), rust.indexOf("fn every_refusal"));
  const spoken = [...message.matchAll(/"([a-z]+(?:-[a-z]+)*): /g)].map((m) => m[1]);
  assert.deepEqual([...spoken].sort(), [...pinned].sort(), "every refusal the backend words is in its table");
  assert.deepEqual([...c.REFUSALS].sort(), [...pinned].sort(), "the frontend knows exactly the backend's refusals");
});

test("a session another process owns offers no input, stop or mode", () => {
  const m = c.sendMode({ session: sess({ status: "Thinking" }), caps: c.agentCaps("claude", { ...REPORTED.claude, blocked: "foreign" }) });
  assert.equal(m.state, "foreign");
  assert.deepEqual([m.canSend, m.canType, m.primary, m.alt], [false, false, null, null]);
  assert.match(m.note, /outside clash/);
  assert.equal(c.primaryAction({ mode: m, tone: "working" }).kind, "send", "no Stop that nothing would answer");
});

test("Stop is one answer for the button, the draft's small stop and Esc", () => {
  const working = c.sendMode({ session: sess({ status: "Thinking" }), caps: caps("claude") });
  const base = { mode: working, tone: "working", caps: caps("claude") };
  assert.deepEqual(c.stopControl(base), { disabled: false });
  assert.deepEqual(c.stopControl({ ...base, locked: true }), { disabled: true });
  assert.equal(c.stopControl({ ...base, tone: "waiting" }), null, "nothing to stop when idle");
  assert.equal(c.stopControl({ ...base, caps: c.agentCaps("claude") }), null, "no key known yet");
  assert.equal(c.draftStop({ ...base, hasText: false }), null, "the round button is Stop then");
  assert.deepEqual(c.draftStop({ ...base, hasText: true }), { disabled: false }, "a draft does not hide Stop");
  assert.equal(c.draftStop({ ...base, hasText: true, locked: true }).disabled, true);
});

test("the round button stays a disabled arrow right after a send and while the pointer is on it", () => {
  const working = c.sendMode({ session: sess({ status: "Thinking" }), caps: caps("claude") });
  const args = { mode: working, tone: "working", caps: caps("claude"), hasText: false };
  assert.equal(c.primaryAction({ ...args, armed: true }).kind, "stop");
  const early = c.primaryAction({ ...args, armed: false });
  assert.deepEqual([early.kind, early.disabled], ["send", true]);
  const now = 100000;
  assert.equal(c.stopArmed({ sentAt: now - 500, now }), false, "a send just landed");
  assert.equal(c.stopArmed({ sentAt: now - c.STOP_ARM_MS, now }), true);
  assert.equal(c.stopArmed({ sentAt: now - 60000, now, hovering: true }), false, "the pointer is still on it");
  assert.equal(c.stopArmed({ now }), true, "nothing was ever sent");
});

test("Esc stops an empty composer while Stop is available, and closes the palette first", () => {
  const key = (k) => ({ key: k, shiftKey: false, metaKey: false, ctrlKey: false, altKey: false });
  const ctx = (o) => ({ paletteOpen: false, paletteHasItems: false, onFirstLine: true, onLastLine: true, browsing: false, canStop: true, empty: true, ...o });
  assert.equal(c.keyAction(key("Escape"), ctx()), "stop");
  assert.equal(c.keyAction(key("Escape"), ctx({ empty: false })), "none", "a draft is not discarded by Esc");
  assert.equal(c.keyAction(key("Escape"), ctx({ canStop: false })), "none");
  assert.equal(c.keyAction(key("Escape"), ctx({ paletteOpen: true })), "palette-close");
  const mode = c.sendMode({ session: sess({ status: "Thinking" }), caps: caps("claude") });
  const live = { canStop: true, empty: true, paletteOpen: false };
  assert.match(c.keyHints(caps("claude"), mode, live), /Esc stop/);
  assert.doesNotMatch(c.keyHints(caps("claude"), mode, { ...live, empty: false }), /Esc stop/, "a draft: Esc does nothing");
  assert.doesNotMatch(c.keyHints(caps("claude"), mode, { ...live, paletteOpen: true }), /Esc stop/, "Esc closes the palette");
  assert.doesNotMatch(c.keyHints(caps("claude"), mode, { ...live, canStop: false }), /Esc stop/, "Stop is not live");
  assert.doesNotMatch(c.keyHints(caps("claude"), mode), /Esc stop/);
  assert.doesNotMatch(c.keyHints(caps("claude"), c.sendMode({ session: sess(), caps: caps("claude") }), { canStop: false, empty: true }), /Esc stop/);
  for (const state of [live, { ...live, empty: false }, { ...live, paletteOpen: true }, { ...live, canStop: false }]) {
    const stops = c.keyAction({ key: "Escape" }, state) === "stop";
    assert.equal(c.escStops(state), stops, "the hint and the key are one rule");
    assert.equal(/Esc stop/.test(c.keyHints(caps("claude"), mode, state)), stops);
  }
});

test("with no turn and nothing on its way the head shows no outline, search or follow", () => {
  assert.deepEqual(c.headView({ turns: 0, pending: 0 }), { outline: false, tools: false });
  assert.deepEqual(c.headView({ turns: 0, pending: 1 }), { outline: true, tools: true }, "a prompt on its way brings them back");
  assert.deepEqual(c.headView({ turns: 3 }), { outline: true, tools: true });
});

test("reported caps are normalised: no stop guard is 0, no block is null, no via is null", () => {
  const k = c.agentCaps("claude", { label: "x", interject: false, stopGuardMs: null });
  assert.deepEqual([k.stopGuardMs, k.blocked, k.interjectVia, k.loaded], [0, null, null, true]);
  assert.equal(c.agentCaps("claude", undefined).loaded, false);
});

test("the frontend asks no command of its own for caps", () => {
  const app = require("./app-src").appSource();
  assert.doesNotMatch(app, /conversation_caps|convLoadCaps/);
});

test("a model switch is the agent's own command, and one plain token at most", () => {
  const arg = { command: "model" };
  assert.equal(c.modelCommand(arg, "opus"), "/model opus");
  assert.equal(c.modelCommand(arg, "openrouter:anthropic/claude-x"), "/model openrouter:anthropic/claude-x");
  for (const bad of ["", "two words", "a\nb", "--flag", null]) assert.equal(c.modelCommand(arg, bad), "", String(bad));
  assert.equal(c.modelCommand(null, "opus"), "");
});

test("the model menu marks the session's model and drops rows without a value", () => {
  const rows = c.modelRows(
    [{ value: "", label: "Default" }, { value: "opus", label: "Opus", detail: "d" }, { value: "openrouter:anthropic/claude-x", label: "claude-x", group: "openrouter" }, null],
    "claude-opus-5-5",
  );
  assert.deepEqual(rows.map((r) => [r.value, r.name, r.current]), [["opus", "Opus", true], ["openrouter:anthropic/claude-x", "claude-x", false]]);
  assert.equal(c.modelRows(rows, "anthropic/claude-x")[1].current, true);
  assert.deepEqual(c.modelRows(null, "x"), []);
  assert.ok(c.modelRows([{ value: "opus" }], "").every((r) => !r.current));
  // OMP's selectors: a colon inside the id is not a provider, and only the model itself is current.
  const omp = [
    { value: "amazon-bedrock/anthropic.claude-3-5-haiku-20241022-v1:0" },
    { value: "amazon-bedrock/anthropic.claude-3-haiku-20240307-v1:0" },
    { value: "openrouter/z-ai/glm-5.3" },
    { value: "openrouter/z-ai/glm-5.3-flash" },
  ];
  assert.deepEqual(c.modelRows(omp, "openrouter/z-ai/glm-5.3").map((r) => r.current), [false, false, true, false]);
  assert.deepEqual(c.modelRows(omp, "amazon-bedrock/anthropic.claude-3-haiku-20240307-v1:0").map((r) => r.current), [false, true, false, false]);
  // Hermes reports `provider:model`, as its list names them.
  assert.deepEqual(c.modelRows([{ value: "openrouter:z-ai/glm-5.3" }, { value: "anthropic:claude-opus-5-5" }], "openrouter:z-ai/glm-5.3").map((r) => r.current), [true, false]);
});

test("an effort change is the agent's own command with one of its levels, never the bare picker", () => {
  const claude = { command: "effort", levels: ["low", "high", "auto"] };
  assert.equal(c.effortCommand(claude, "high"), "/effort high");
  assert.equal(c.effortCommand({ command: "reasoning", levels: ["none", "ultra"] }, "ultra"), "/reasoning ultra");
  for (const bad of ["", "extreme", "high now", null]) assert.equal(c.effortCommand(claude, bad), "", String(bad));
  assert.equal(c.effortCommand(null, "high"), "");
});

test("the effort menu lists the agent's levels and marks the one the session runs at", () => {
  const rows = c.effortRows({ command: "effort", levels: ["off", "high", "auto"] }, "high");
  assert.deepEqual(rows.map((r) => [r.value, r.current]), [["off", false], ["high", true], ["auto", false]]);
  assert.equal(rows[2].detail, "the model decides");
  assert.deepEqual(c.effortRows(null, "high"), []);
  // Only what the session's model takes; none when it has no such setting.
  const sw = { command: "effort", levels: ["low", "xhigh", "auto"] };
  assert.deepEqual(c.effortRows(sw, "", ["low"]).map((r) => r.value), ["low", "auto"]);
  assert.deepEqual(c.effortRows(sw, "", []), []);
  assert.equal(c.effortRows(sw, "", null).length, 3);
  assert.equal(c.effortLabel("xhigh"), "Effort: xhigh");
  assert.equal(c.effortLabel(""), "Effort", "unknown: what the chip is for");
  assert.equal(c.effortNotice("sent", "max"), "Effort set to max");
  assert.match(c.effortNotice("queued", "max"), /^Queued: effort goes to max/);
});

test("a model switch says whether it went or waits", () => {
  assert.equal(c.modelNotice("sent", "Opus"), "Switching to Opus");
  assert.match(c.modelNotice("queued", "Opus"), /^Queued: switches to Opus/);
  assert.match(c.modelNotice("started", "Opus"), /^Queued/);
});

test("a command's panel is what it added to the screen, down to the input box", () => {
  const rule = "─".repeat(60);
  const before = ["banner", "", rule, "❯ Try something", rule, "  model · $0.00"];
  // A dialog replaces the input box.
  const dialog = ["banner", "", "▔".repeat(60), "  Settings  Usage", "", "  23% used", "", "  esc to close"];
  assert.deepEqual(c.panelLines(before, dialog), ["  Settings  Usage", "", "  23% used", "", "  esc to close"]);
  // Printed output sits above the box, whose status line may have changed.
  const printed = ["banner", "❯ /context", "  ⎿  Context usage", "     91k/400k tokens", "", rule, "❯ ", rule, "  model · $0.01"];
  assert.deepEqual(c.panelLines(before, printed), ["  ⎿  Context usage", "     91k/400k tokens"]);
  // Nothing new, or only a frame: no panel.
  assert.deepEqual(c.panelLines(before, before), []);
  assert.deepEqual(c.panelLines(before, [...before.slice(0, 3), "❯ ", ...before.slice(4)]), []);
  assert.deepEqual(c.panelLines(null, null), []);
  // The command's echo alone is no answer yet.
  assert.deepEqual(c.panelLines(before, ["banner", "❯ /usage", "", ...before.slice(2)]), []);
  assert.equal(c.panelLines([], Array.from({ length: 400 }, (_, i) => `line ${i}`)).length, 120);
});

test("only a built-in command gets a panel, and a panel the transcript tells is dropped", () => {
  const cmds = [{ name: "usage", source: "builtin" }, { name: "review", source: "skill" }];
  assert.equal(c.builtinCommand(" /usage ", cmds), "usage");
  assert.equal(c.builtinCommand("/usage all", cmds), "usage");
  assert.equal(c.builtinCommand("/review 12", cmds), "");
  assert.equal(c.builtinCommand("/usagex", cmds), "");
  assert.equal(c.builtinCommand("what is /usage", cmds), "");
  assert.equal(c.builtinCommand("/usage", null), "");

  const one = c.panelAdd([], " /usage ", "t3", 100000);
  assert.deepEqual([one.panel.text, one.panel.after, one.panel.live, one.panel.lines], ["/usage", "t3", true, []]);
  const two = c.panelAdd(one.list, "/context", "t3", 200000);
  assert.deepEqual(two.list.map((p) => p.live), [false, true], "only the latest follows the screen");
  assert.equal(c.panelAdd(Array.from({ length: 30 }, (_, i) => ({ id: String(i), live: false })), "/x", "", 1).list.length, 12);

  // /context printed into the transcript: its turn shows it.
  const turns = [{ prompt: "/context", startedAt: 200100 }, { prompt: "/usage", startedAt: 10 }];
  assert.deepEqual(c.panelsSettle(two.list, turns).map((p) => p.text), ["/usage"]);

  assert.deepEqual(c.weavePanels(["t1", "t3"], two.list).map((e) => e.key || e.panel.text), ["t1", "t3", "/usage", "/context"]);
  assert.deepEqual(c.weavePanels(["t9"], one.list).map((e) => e.key || e.panel.text), ["/usage", "t9"], "its turn is not shown: first");
  assert.deepEqual(c.weavePanels([], []), []);

  assert.equal(c.panelView(one.panel).note, "Reading the terminal…");
  assert.equal(c.panelView({ ...one.panel, live: false }).note, "The terminal showed nothing new");
  const open = c.panelView({ ...one.panel, lines: ["23% used", "←/→ to switch · esc to close"] });
  assert.deepEqual([open.note, open.closable], ["On the terminal now", true]);
  assert.equal(c.panelView({ ...one.panel, live: false, lines: ["esc to close"] }).closable, false);
  assert.equal(c.panelView({ ...one.panel, lines: ["Warning: no usage data"] }).closable, false);
});

test("a panel read off the screen follows it, keeps what it showed, and survives its command's turn", () => {
  const usage = ["  Settings  Usage", "", "  8% used"];
  assert.deepEqual(c.panelsFollow([], [], {}), []);
  const none = [];
  assert.equal(c.panelsFollow(none, [], {}), none, "nothing changed: the same list");
  const one = c.panelsFollow([], usage, { after: "t3", command: "/usage", now: 100000 });
  assert.deepEqual([one[0].text, one[0].after, one[0].live, one[0].screen, one[0].lines], ["/usage", "t3", true, true, usage]);
  assert.equal(c.panelsFollow(one, usage, { command: "/other" }), one);
  const moved = c.panelsFollow(one, [...usage, "  25% used"], {});
  assert.deepEqual([moved.length, moved[0].lines.length], [1, 4]);
  const gone = c.panelsFollow(moved, [], {});
  assert.deepEqual([gone[0].live, gone[0].lines.length], [false, 4]);
  assert.equal(c.panelsFollow(gone, [], {}), gone);
  // The same panel again: its card follows again; another one is a new card.
  const back = c.panelsFollow(gone, moved[0].lines, {});
  assert.deepEqual([back.length, back[0].live], [1, true]);
  const other = c.panelsFollow(gone, ["  MCP servers"], { after: "t4", now: 200000 });
  assert.deepEqual(other.map((p) => p.text), ["/usage", "On the terminal"]);
  assert.equal(c.panelsFollow([], Array.from({ length: 400 }, (_, i) => `l${i}`), {})[0].lines.length, 120);

  // Dismissed: the command's turn says nothing of what it showed.
  const kept = c.panelsSettle(gone, [{ prompt: "/usage", startedAt: 100500 }]);
  assert.deepEqual([kept.length, kept[0].after, kept[0].lines.length], [1, "t100500", 4]);
  assert.equal(c.panelsSettle(kept, [{ prompt: "/usage", startedAt: 100500 }])[0], kept[0]);
  assert.equal(c.panelView(one[0]).closable, true, "Esc leaves a panel that took the input box");
  assert.equal(c.panelView(gone[0]).closable, false);
});

test("a switch a chip sent stays out of the thread", () => {
  const silent = c.silentAdd([], " /model opus ", 100000);
  assert.deepEqual(silent, [{ text: "/model opus", at: 100000 }]);
  assert.equal(c.silentAdd(Array.from({ length: 30 }, () => ({ text: "x", at: 1 })), "/y").length, 20);
  const turns = [
    { prompt: "/model opus", startedAt: 50000, steps: [] },
    { prompt: "fix it", startedAt: 90000, tools: 2, steps: [{ kind: "you", detail: "/model opus", at: 100500 }, { kind: "tool", what: "Read" }] },
    { prompt: "/model opus", startedAt: 101000, steps: [] },
  ];
  const got = c.withoutSilent(turns, silent);
  // The earlier switch was typed by you; the chip's one hid in the turn under way.
  assert.deepEqual(got.map((t) => t.prompt), ["/model opus", "fix it", "/model opus"]);
  assert.deepEqual(got[1].steps.map((s) => s.kind), ["tool"]);
  const two = c.silentAdd(silent, "/model opus", 101000);
  assert.deepEqual(c.withoutSilent(turns, two).map((t) => t.prompt), ["/model opus", "fix it"]);
  assert.equal(c.withoutSilent(turns, []), turns);
  assert.equal(c.withoutSilent(turns, [{ text: "/effort max", at: 1 }]), turns, "nothing hidden: the same list");
});

test("dropPasteText escapes like a terminal drop", () => {
  const { dropPasteText } = require("../dist/composer.js");
  assert.equal(dropPasteText(["/tmp/a.png"]), "/tmp/a.png");
  assert.equal(
    dropPasteText(["/Users/me/Screen Shot (2).png", "/x/it's.jpg"]),
    "/Users/me/Screen\\ Shot\\ \\(2\\).png /x/it\\'s.jpg",
  );
  assert.equal(dropPasteText(["", null, "/a"]), "/a");
});

test("saved prompts lead the menu, carry their text, and saving one is offered beside them", () => {
  const list = [{ name: "clear", source: "builtin" }, { name: "tests", source: "saved", text: "Run the tests" }];
  const all = c.rankCommands(list, "");
  assert.deepEqual(all.map((r) => [r.name, r.text]), [["tests", "Run the tests"], ["clear", undefined]]);
  assert.deepEqual(c.withSaveRow(all, "").map((r) => (r.save ? "+" : r.name)), ["tests", "+", "clear"]);
  assert.deepEqual(c.withSaveRow([], "sa").map((r) => !!r.save), [true]);
  assert.deepEqual(c.withSaveRow(all, "te"), all);
});

test("the thread only scrolls up and down, and a turn's foot shrinks with a narrow one", () => {
  const css = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "dist", "style.css"), "utf8");
  assert.match(css, /\.conv-main \{[^}]*overflow: hidden auto;/);
  assert.match(css, /\.conv-turn-foot \{[^}]*minmax\(min\(280px, 100%\), 1fr\)/);
});

test("a panel on the terminal is no work: a send goes in now, and its art stays out of the card", () => {
  const session = { is_running: true, status: "Running", agent: "claude" };
  const mode = c.sendMode({ session, caps: caps("claude"), panel: true });
  assert.deepEqual([mode.state, mode.canSend, mode.primary.when], ["panel", true, "now"]);
  assert.equal(c.sendMode({ session, caps: caps("claude"), panel: true, asking: true }).state, "question", "a question comes first");
  assert.equal(c.stripView({ session, mode }).tone, "waiting");
  const [p] = c.panelsFollow([], ["  Usage", "  ⠉⠒⠢⡤⠤⢄⣀", "   ⡰⢏●⡦⠣ ⣂⠶●⡴⣠", "  ⠙ 8% used"], {});
  assert.deepEqual(p.lines, ["  Usage", "  ⠙ 8% used"]);
  assert.equal(c.panelView(p).text, "Usage\n⠙ 8% used", "no left margin");
  assert.equal(c.panelView({ lines: [], live: true }).text, "");
  assert.equal(c.openPanel([p]), p);
  assert.equal(c.openPanel([{ ...p, live: false }]), null);
});

test("a message in the agent's own queue is shown from there, and never dropped while it works", () => {
  const t0 = 1_000_000;
  const p = c.pendingAdd([], "also check the tests", t0);
  const waiting = [{ at: t0 + 200, text: "also check the tests" }];
  assert.deepEqual(c.reconcilePending(p, [], t0 + 1000, { waiting }), [], "its waiting entry shows it");
  assert.equal(c.reconcilePending([...p, ...c.pendingAdd([], "also check the tests", t0 + 1)], [], t0 + 1000, { waiting }).length, 1, "one settles one");
  assert.equal(c.reconcilePending(p, [], t0 + c.PENDING_DROP_MS + 1, { busy: true }).length, 1);
  assert.deepEqual(c.reconcilePending(p, [], t0 + c.PENDING_DROP_MS + 1), []);
  assert.deepEqual(c.waitingView(waiting, [], true), waiting);
  assert.deepEqual(c.waitingView(waiting, [], false), [], "its queue went with its process");
  assert.deepEqual(c.waitingView([{ at: t0, text: "/model opus" }], [{ text: "/model opus", at: t0 }], true), [], "a chip's own command");
});

test("the terminal's draft shows once two reads in a row found it", () => {
  const one = c.terminalDraft("", { draft: "half a thought" });
  assert.deepEqual(one, { read: "half a thought", shown: "" });
  assert.equal(c.terminalDraft(one.read, { draft: "half a thought" }).shown, "half a thought");
  assert.equal(c.terminalDraft(one.read, { draft: null }).shown, "");
  assert.deepEqual(c.terminalDraft("x", null), { read: "", shown: "" });
});
