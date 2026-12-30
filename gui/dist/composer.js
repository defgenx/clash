// Pure model of the Conversation tab's composer — talking to a session from
// its 🗨 tab: the slash palette, @ file mentions, prompt history, what Enter
// does, which send mode the button offers, the question card, the pending
// bubbles that stand in until the transcript has a prompt, and the status
// strip. No DOM and no IO: app.js (*Conversation view* section) renders it,
// gui/tests/composer.test.js exercises it. Behaviour: docs/gui.md →
// *Conversation and subagents*.
(function () {

  /// The tab's clock: one tick a second repaints the live line and decides
  /// whether the transcript is due (`pollDue`).
  const CONV_TICK_MS = 1000;
  /// How long an agent takes to redraw its footer after its mode key.
  const MODE_SETTLE_MS = 300;
  /// How long a dialog takes to redraw after a key, before it is read again.
  const DIALOG_SETTLE_MS = 250;
  /// How often a turn's "N min ago" is rewritten with nothing else changing.
  const WHEN_TICK_MS = 30000;
  /// The transcript is read this often while the session works or a prompt
  /// awaits its turn, and this often otherwise.
  const POLL_FAST_MS = 1000;
  const POLL_IDLE_MS = 2500;
  /// How long the backend holds a read for the transcript to change
  /// (`convHold`): a line shows the moment the agent writes it.
  const TURNS_HOLD_MS = 2500;
  /// How long the screen's old question is ignored after it was answered.
  const ANSWER_SETTLE_MS = 3000;
  /// How long the backend holds a read of the screen for it to change, and the
  /// least time between two: a panel's moving art changes it all the time.
  const SCREEN_HOLD_S = 2;
  const SCREEN_GAP_MS = 120;
  /// How long a command just sent has to draw its panel, and how long a panel
  /// read by difference is followed.
  const PANEL_SETTLE_MS = 6000;
  const PANEL_WATCH_MS = 120000;
  /// How often the screen is read for a panel while none shows.
  const PANEL_POLL_MS = 2000;
  /// A sent prompt the transcript does not show yet is marked late after this
  /// long and dropped after the second figure (a slash command may never
  /// become a turn).
  const PENDING_LATE_MS = 30000;
  const PENDING_DROP_MS = 120000;
  /// A slash command may start no turn at all (`/clear`, `/cost`): its
  /// bubble only says it went.
  const PENDING_COMMAND_MS = 8000;
  /// A turn under way whose last line is older than this is not trusted.
  const MID_TURN_MS = 60000;
  /// The agent at its prompt (`Session.at_prompt`) outweighs a turn its
  /// transcript still shows under way once that turn wrote nothing for this
  /// long: the sighting may predate a prompt just sent.
  const AT_PROMPT_SETTLE_MS = 15000;
  const HISTORY_MAX = 100;
  const PALETTE_MAX = 40;
  const MENTION_LIMIT = 8;

  // ── Tokens at the caret ────────────────────────────────────────

  /// The token the caret sits in that a palette completes: a slash command
  /// (only at the very start of the message) or an `@` file mention (after
  /// whitespace or at the start). `from`/`to` bound what a completion
  /// replaces, the whole word even when the caret is inside it.
  function activeToken(text, caret) {
    const t = String(text || "");
    const c = Math.max(0, Math.min(caret == null ? t.length : caret, t.length));
    const before = t.slice(0, c);
    const tail = (t.slice(c).match(/^[^\s]*/) || [""])[0];
    if (/^\/[^\s]*$/.test(before)) return { kind: "slash", query: before.slice(1), from: 0, to: c + tail.length };
    const at = before.lastIndexOf("@");
    if (at >= 0) {
      const between = before.slice(at + 1);
      const prev = at === 0 ? "" : before[at - 1];
      if (!/\s/.test(between) && (at === 0 || /\s/.test(prev))) return { kind: "mention", query: between, from: at, to: c + tail.length };
    }
    return null;
  }

  /// What a completion types for a file: `@path ` (quoted when the path has
  /// whitespace in it).
  function atMention(rel) {
    const p = String(rel || "");
    return /\s/.test(p) ? `@"${p}"` : `@${p}`;
  }

  /// `text` with `token` replaced by `insert` and one space after it (none
  /// when whitespace follows already); the caret goes after.
  function applyCompletion(text, token, insert) {
    const t = String(text || "");
    const rest = t.slice(token.to);
    const gap = /^\s/.test(rest) ? "" : " ";
    const out = t.slice(0, token.from) + insert + gap + rest;
    return { text: out, caret: token.from + insert.length + 1 };
  }

  // ── The slash palette ──────────────────────────────────────────

  const bare = (name) => String(name || "").replace(/^\//, "");

  /// How well `name` fits `query` — lower is better, `null` for no fit: exact,
  /// prefix, a prefix after `:`/`-`/`_`, any substring, then the query's
  /// letters in order.
  function commandScore(name, query) {
    const n = bare(name).toLowerCase();
    const q = bare(query).toLowerCase();
    if (!q) return 5;
    if (n === q) return 0;
    if (n.startsWith(q)) return 1;
    if (n.split(/[:_-]/).some((w, i) => i > 0 && w.startsWith(q))) return 2;
    if (n.includes(q)) return 3;
    let at = 0;
    for (const ch of q) {
      at = n.indexOf(ch, at);
      if (at < 0) return null;
      at++;
    }
    return 4;
  }

  /// The commands a palette lists for `query`: best fit first, then the shorter
  /// name, then the name. With no query, every command by name.
  function rankCommands(list, query, limit = PALETTE_MAX) {
    const q = bare(query);
    const rows = [];
    for (const c of list || []) {
      if (!c || !c.name) continue;
      let score = commandScore(c.name, q);
      if (score === null && q && String(c.description || "").toLowerCase().includes(q.toLowerCase())) score = 6;
      if (score === null) continue;
      const row = { name: bare(c.name), description: c.description || "", source: c.source || "", score };
      if (typeof c.text === "string") row.text = c.text;
      rows.push(row);
    }
    const saved = (r) => (r.source === "saved" ? 0 : 1);
    rows.sort((a, b) => a.score - b.score || saved(a) - saved(b) || a.name.length - b.name.length || a.name.localeCompare(b.name));
    return rows.slice(0, limit);
  }

  /// Where the menu offers to save a prompt: after the saved ones with no
  /// query, last while the query starts "save", nowhere otherwise.
  function withSaveRow(rows, query) {
    const q = bare(query).toLowerCase();
    if (q && !"save".startsWith(q)) return rows;
    const at = q ? rows.length : rows.filter((r) => r.source === "saved").length;
    return [...rows.slice(0, at), { save: true, name: "Save a prompt…" }, ...rows.slice(at)];
  }

  /// The next active row of a palette of `n` rows, wrapping.
  function paletteMove(active, n, dir) {
    if (n <= 0) return 0;
    return (((active || 0) + dir) % n + n) % n;
  }

  /// A file match as the palette shows it: its name and its folder.
  function fileRow(rel) {
    const p = String(rel || "");
    const slash = p.lastIndexOf("/");
    return { rel: p, name: slash < 0 ? p : p.slice(slash + 1), dir: slash < 0 ? "" : p.slice(0, slash) };
  }

  // ── Prompt history ─────────────────────────────────────────────

  /// `items` plus `text` (newest last): blanks are not kept, a repeat of the
  /// newest is not kept twice, and the list is capped.
  function pushHistory(items, text) {
    const t = String(text || "").replace(/\s+$/, "");
    const list = (items || []).slice();
    if (!t.trim()) return list;
    if (list[list.length - 1] !== t) list.push(t);
    return list.slice(-HISTORY_MAX);
  }

  /// One step through the history. `state`: `{ items, index, stash }` (index
  /// -1 = the draft being typed, kept in `stash` while browsing). ↑ (`dir`
  /// -1) goes to older prompts from the first line; ↓ goes back toward the
  /// draft from the last line. `null` when the key should do what it does
  /// anyway (move the caret).
  function historyStep(state, dir, text, caret) {
    const items = (state && state.items) || [];
    const index = state && Number.isInteger(state.index) ? state.index : -1;
    const t = String(text || "");
    const c = caret == null ? t.length : caret;
    if (dir < 0) {
      if (t.slice(0, c).includes("\n") || !items.length) return null;
      if (index === -1) return { items, index: items.length - 1, stash: t, text: items[items.length - 1] };
      if (index > 0) return { items, index: index - 1, stash: state.stash, text: items[index - 1] };
      return null;
    }
    if (index === -1 || t.slice(c).includes("\n")) return null;
    if (index + 1 >= items.length) return { items, index: -1, stash: "", text: (state && state.stash) || "" };
    return { items, index: index + 1, stash: state.stash, text: items[index + 1] };
  }

  const keysApi = () => (typeof module !== "undefined" && module.exports ? require("./keys.js") : window);

  // ── Keys ───────────────────────────────────────────────────────

  /// Whether a key event is `chord`: modifiers then a `KeyboardEvent.code`,
  /// joined by `+` (`shift+Tab`, `alt+shift+KeyP`). Every modifier must match,
  /// and the code rather than the character, which ⌥ changes.
  function chordMatches(chord, ev) {
    const parts = String(chord || "").split("+");
    const code = parts.pop();
    if (!code || ev.code !== code) return false;
    return ["shift", "alt", "ctrl", "meta"].every((m) => !!ev[`${m}Key`] === parts.includes(m));
  }

  /// What a key in the composer means. `ev`: key, code, shiftKey, metaKey,
  /// ctrlKey, altKey, isComposing. `c`: modeChord (the agent's mode keys, ""
  /// while its mode cannot be switched), paletteOpen, paletteHasItems, onFirstLine,
  /// onLastLine, browsing (the history is being walked), canStop (Stop is
  /// available now), empty (the field holds nothing), paletteWaiting (the list
  /// for the word at the caret is still on its way: Enter waits for it),
  /// touch (an on-screen keyboard, with no ⇧↵: Return is the new line). One of `none` (the
  /// field's own behaviour: a character, a new line, the caret moving),
  /// `send`, `send-alt`, `stop` (Esc in an empty field while Stop is
  /// available), `panel-close` (Esc while the terminal holds a panel), `mode`, `palette-next|prev|accept|wait|close`, `history-prev|next`.
  function keyAction(ev, c) {
    if (keysApi().composingKey(ev)) return "none";
    if (chordMatches(c.modeChord, ev)) return "mode";
    const k = ev.key;
    const plain = !ev.shiftKey && !ev.metaKey && !ev.ctrlKey && !ev.altKey;
    if (c.paletteWaiting && plain && k === "Enter") return "palette-wait";
    if (c.paletteOpen) {
      if (k === "ArrowDown" && plain) return "palette-next";
      if (k === "ArrowUp" && plain) return "palette-prev";
      if (k === "Escape") return "palette-close";
      if (c.paletteHasItems && plain && (k === "Tab" || k === "Enter")) return "palette-accept";
      if (k === "Tab" && !ev.shiftKey) return "none";
    }
    if (k === "Escape" && plain && c.panelOpen) return "panel-close";
    if (k === "Escape" && plain && escStops(c)) return "stop";
    if (k === "Enter") {
      if (ev.shiftKey || (c.touch && plain)) return "none";
      return ev.altKey ? "send-alt" : "send";
    }
    if (k === "ArrowUp" && plain && c.onFirstLine) return "history-prev";
    if (k === "ArrowDown" && plain && c.onLastLine && c.browsing) return "history-next";
    return "none";
  }

  // ── Send modes ─────────────────────────────────────────────────

  const WORKING = new Set(["Starting", "Running", "Thinking"]);

  /// Whether the agent is mid-turn, by the status the session list reports.
  function isWorkingStatus(session) {
    return !!session && !!session.is_running && WORKING.has(session.status);
  }

  // ── What each agent CLI can do ─────────────────────────────────

  const reg = () => (typeof module !== "undefined" && module.exports ? require("./agents.js") : window);

  /// How an agent looks: the mark that stands for it in the thread and the
  /// welcome (a short `mark` and the theme colour `hue`, one of `GLYPH_HUES`),
  /// from its harness (`Harness::glyph`). Presentation only: what an agent can
  /// do comes from the backend (`AgentConsole`, reported by `get_session_turns`).
  function agentMark(id) {
    const a = reg().agentInfo(id || reg().baseAgent());
    const hue = a && GLYPH_HUES.includes(a.hue) ? a.hue : "accent";
    return { mark: (a && a.mark) || String((a && a.label) || id || "·")[0].toUpperCase(), hue };
  }

  /// The move that puts a character's ink in the middle of its box, from a
  /// canvas `TextMetrics`: a mark is centred by its advance and its font's
  /// line, and the drawing itself rarely sits there. Same unit as `m`.
  function inkShift(m) {
    const n = (v) => (Number.isFinite(v) ? v : 0);
    const dx = n(m.width) / 2 - (n(m.actualBoundingBoxRight) - n(m.actualBoundingBoxLeft)) / 2;
    const dy = (n(m.actualBoundingBoxAscent) - n(m.actualBoundingBoxDescent)) / 2 - (n(m.fontBoundingBoxAscent) - n(m.fontBoundingBoxDescent)) / 2;
    return { dx, dy };
  }

  /// The theme colours a glyph may take: `style.css` has a `.conv-glyph`
  /// rule for each.
  const GLYPH_HUES = ["accent", "blue", "green"];

  /// The capabilities of a session's `agent` (absent means the base agent, as
  /// on the session row): what the backend `reported` (`label`, `interject`,
  /// `interjectVia`, `mode`, `modelSwitch`, `effortSwitch`, `stopKey`,
  /// `stopGuardMs`, `blocked`), with the agent's mark. Until it has
  /// reported (`loaded` is false) the agent can only be prompted: Stop, its
  /// mode key and Interject stay away rather than being guessed.
  function agentCaps(agent, reported) {
    const glyph = agentMark(agent);
    if (!reported || typeof reported !== "object") return { loaded: false, label: "", interject: false, interjectVia: null, mode: null, stopKey: "", stopGuardMs: 0, blocked: null, glyph };
    return { interjectVia: null, ...reported, stopGuardMs: reported.stopGuardMs || 0, blocked: reported.blocked || null, loaded: true, glyph };
  }

  /// The mark for an agent's turns, welcome and chip: from `caps.glyph`, else
  /// the first letter of its name in the accent colour.
  function agentGlyph(caps) {
    const g = (caps && caps.glyph) || {};
    const mark = String(g.mark || (caps && caps.label ? caps.label[0].toUpperCase() : "·")).slice(0, 2);
    return { mark, hue: GLYPH_HUES.includes(g.hue) ? g.hue : "accent" };
  }

  /// The tooltip of Stop: the agent's own interrupt key, and, where a second
  /// press does harm (`stopGuardMs`), that Stop waits before it can be pressed
  /// again.
  function stopTitle(caps) {
    const wait = caps.stopGuardMs ? `; it waits ${Math.ceil(caps.stopGuardMs / 1000)} s before it can be pressed again` : "";
    return `Interrupt the agent (sends ${caps.stopKey} to its terminal${wait})`;
  }

  /// The machine prefixes a refusal of the backend leads with
  /// (`conversation_send` / `conversation_key`); the rest of it is words.
  /// Exactly the table `every_refusal_leads_with_its_machine_prefix` pins in
  /// `application::conversation_input` (a test reads that file).
  const REFUSALS = ["empty", "too-long", "prompting", "busy", "foreign", "stopped", "unknown", "queue-full", "screen-changed", "stop-again"];

  /// A failed command as `{ code, text }`: the prefix when it is one of
  /// `REFUSALS` (`code` is "" otherwise) and what follows it.
  function refusal(err) {
    const m = /^(?:Error: )?([a-z]+(?:-[a-z]+)*):\s*(.*)$/s.exec(String(err));
    return m && REFUSALS.includes(m[1]) ? { code: m[1], text: m[2] } : { code: "", text: "" };
  }

  /// The message that switches a session's model: the agent's own command
  /// (`caps.modelSwitch`) and the model. "" when the model is not one plain
  /// token: the bare command would open the agent's picker in its terminal.
  function modelCommand(sw, value) {
    if (!sw || !sw.command) return "";
    const v = String(value || "");
    return v && !v.startsWith("-") && !/[\s\u0000-\u001f\u007f]/.test(v) ? `/${sw.command} ${v}` : "";
  }

  /// The model menu's rows from `conversation_models`; `current` marks the
  /// one the session's transcript reports (its id holds or ends the value).
  function modelRows(models, current) {
    const cur = String(current || "").toLowerCase();
    // Hermes's `provider:model` names its model after the provider; a colon
    // inside a model id (Bedrock's `…-v1:0`) is part of the id.
    const idOf = (v) => {
      const at = v.indexOf(":");
      return at > 0 && !/[/.]/.test(v.slice(0, at)) ? v.slice(at + 1) : v;
    };
    const rows = (Array.isArray(models) ? models : [])
      .filter((m) => m && typeof m.value === "string" && m.value)
      .map((m) => {
        const value = m.value.toLowerCase();
        const id = idOf(value);
        const exact = !!cur && (cur === value || cur === id || idOf(cur) === id);
        const near = !!cur && (exact || cur.includes(id) || id.endsWith(cur));
        return { value: m.value, name: String(m.label || m.value), detail: String(m.detail || ""), group: String(m.group || ""), efforts: Array.isArray(m.efforts) ? m.efforts : null, exact, current: near };
      });
    // The model itself, when it is listed, is the only current one.
    const exact = rows.some((r) => r.exact);
    return rows.map(({ exact: isIt, ...r }) => ({ ...r, current: exact ? isIt : r.current }));
  }

  /// The commands a chip sent (model, effort): kept so their turns stay out
  /// of the thread, as the switch does in the terminal. The latest few.
  const SILENT_KEPT = 20;
  const SILENT_WINDOW_MS = 10 * 60 * 1000;
  function silentAdd(list, text, now = Date.now()) {
    return [...(list || []), { text: String(text || "").trim(), at: now }].slice(-SILENT_KEPT);
  }

  /// `turns` without what a chip sent: a turn whose prompt is one of
  /// `silent`'s commands and began after it (a little before, for clocks),
  /// and a message typed into a turn under way the same way. Each sent
  /// command hides one. Returns `turns` itself when nothing is hidden.
  function withoutSilent(turns, silent) {
    if (!silent || !silent.length || !turns || !turns.length) return turns;
    const left = silent.map((s) => ({ ...s, used: false }));
    const take = (text, at) => {
      const s = left.find((x) => !x.used && x.text === String(text || "").trim() && (at || 0) >= x.at - 5000 && (at || 0) <= x.at + SILENT_WINDOW_MS);
      if (s) s.used = true;
      return !!s;
    };
    let changed = false;
    const out = [];
    for (const t of turns) {
      if (take(t.prompt, t.startedAt) && !(t.tools || 0) && !(t.steps || []).some((st) => st.kind !== "you")) {
        changed = true;
        continue;
      }
      const steps = (t.steps || []).filter((st) => !(st.kind === "you" && take(st.detail || st.what, st.at)));
      if (steps.length !== (t.steps || []).length) {
        changed = true;
        out.push({ ...t, steps });
      } else out.push(t);
    }
    return changed ? out : turns;
  }

  /// What a model switch says once sent: `outcome` is `conversation_send`'s.
  function modelNotice(outcome, name) {
    const later = outcome === "queued" || outcome === "started";
    return later ? `Queued: switches to ${name} once the agent is at its prompt` : `Switching to ${name}`;
  }

  /// What the effort menu says beside a level, where its name says too little.
  const EFFORT_WORDS = { auto: "the model decides", off: "no reasoning", none: "no reasoning", max: "deepest reasoning", ultra: "deepest reasoning" };

  /// The message that sets a session's effort: the agent's own command
  /// (`caps.effortSwitch`) and one of its levels. "" for anything else: the
  /// bare command would open the agent's picker in its terminal.
  function effortCommand(sw, level) {
    return sw && sw.command && Array.isArray(sw.levels) && sw.levels.includes(level) ? `/${sw.command} ${level}` : "";
  }

  /// The effort menu's rows: the agent's levels, `current` (what the
  /// transcript last recorded) marked. `efforts`: the levels the session's
  /// model takes (`modelRows`), null when unknown; empty leaves no row.
  function effortRows(sw, current, efforts = null) {
    const cur = String(current || "").toLowerCase();
    const levels = sw && Array.isArray(sw.levels) ? sw.levels : [];
    const takes = (l) => !efforts || (efforts.length > 0 && (l === "auto" || efforts.includes(l)));
    return levels.filter(takes).map((l) => ({ value: l, name: l, detail: EFFORT_WORDS[l] || "", current: l === cur }));
  }

  /// The effort chip's words: the level the session runs at, else what it is for.
  const modeChoices = (mode) => (mode && Array.isArray(mode.modes) ? mode.modes : []);

  /// The mode chip: the mode's word (`Auto`), its own name when the console
  /// does not list it, "Mode" while nothing named one.
  function modeLabel(mode, name) {
    if (!name) return "Mode";
    const known = modeChoices(mode).find((m) => m.name === name);
    return known ? known.label : name[0].toUpperCase() + name.slice(1);
  }

  /// The mode menu's rows: the modes the console goes through, `name` current.
  function modeRows(mode, name) {
    return modeChoices(mode).map((m) => ({ value: m.name, name: m.label, detail: m.detail || "", current: m.name === name }));
  }

  /// What picking `want` in the menu says, once the session is in `now`.
  function modePicked(mode, want, now) {
    if (now === want) return `Mode: ${modeLabel(mode, now)}`;
    return `This session does not offer ${modeLabel(mode, want)}: it is in ${modeLabel(mode, now)}`;
  }

  /// The keys of a mode switch, as its label draws them (`⇧⇥`).
  function modeKeys(mode) {
    return String((mode && mode.label) || "").split(" ")[0];
  }

  /// What a mode switch says once sent: the mode the screen then names, else
  /// how it left (`outcome`: `conversation_send`'s, for a switch by command).
  function modeNotice({ mode, was, now, outcome = "" }) {
    if (outcome === "queued" || outcome === "started") return "The mode changes when the session is next idle";
    return now && now !== was ? `Mode: ${modeLabel(mode, now)}` : "Mode switch sent";
  }

  function effortLabel(current) {
    const cur = String(current || "").trim();
    return cur ? `Effort: ${cur}` : "Effort";
  }

  /// What an effort change says once sent: `outcome` is `conversation_send`'s.
  function effortNotice(outcome, level) {
    const later = outcome === "queued" || outcome === "started";
    return later ? `Queued: effort goes to ${level} once the agent is at its prompt` : `Effort set to ${level}`;
  }

  /// At most this many files ride one message.
  const ATTACH_MAX = 10;
  const IMAGE_EXT = /\.(png|jpe?g|gif|webp|heic|heif|bmp|tiff?)$/i;

  /// A file the message carries: its path, the name its chip shows, whether
  /// it is an image, and `thumb` (an object URL of its bytes, "" without one).
  function attachmentOf(path, thumb) {
    const p = String(path || "");
    return { path: p, name: p.split("/").filter(Boolean).pop() || p, image: IMAGE_EXT.test(p), thumb: thumb || "" };
  }

  /// `list` with `added` after it: a path already attached is not added twice,
  /// and past `ATTACH_MAX` the rest are left out (`dropped` says how many).
  function attachmentsAdd(list, added) {
    const out = [...(list || [])];
    let dropped = 0;
    for (const a of added || []) {
      if (!a || !a.path || out.some((b) => b.path === a.path)) continue;
      if (out.length >= ATTACH_MAX) dropped++;
      else out.push(a);
    }
    return { list: out, dropped };
  }

  /// What a terminal drop types: the paths, space-separated, each escaped the
  /// way iTerm2/Terminal escape a Finder drop (a backslash before every
  /// shell-special character), so an agent's image-path detection and a shell
  /// both read it as one argument per file.
  function dropPasteText(paths) {
    return paths
      .filter(Boolean)
      .map((p) => String(p).replace(/[^A-Za-z0-9_\-.,:\/@%+=]/g, (c) => `\\${c}`))
      .join(" ");
  }

  /// The text that goes in: the attached paths (already quoted the way a
  /// terminal takes a drop), then the message, as a file dropped on the
  /// agent's terminal would have put them.
  function withAttachments(paths, text) {
    const t = String(text || "").replace(/\s+$/, "");
    return [String(paths || "").trim(), t].filter((x) => x.trim()).join(" ");
  }

  /// The tooltip of Interject now: how the agent takes the text mid-turn
  /// (`interjectVia`: typed as is, or through one of its own commands).
  function interjectTitle(caps) {
    return caps && caps.interjectVia === "command" ? "Send it into the turn under way, through the agent's own command (⌥↵)" : "Send it into the turn under way (⌥↵)";
  }

  /// The tooltip of the other send button, by what it does.
  function altTitle(mode, caps) {
    return mode && mode.alt && mode.alt.kind === "queue" ? "Hold it until the session is next idle (⌥↵)" : interjectTitle(caps);
  }

  /// Whether Esc in the field stops the agent: Stop is live, the field is
  /// empty and no palette is open (Esc closes that first). The key and its hint
  /// both ask this.
  function escStops(c) {
    return !!c && !!c.canStop && !!c.empty && !c.paletteOpen;
  }

  /// The hints under the field: what the keys do for this agent in this state.
  /// `c` is the keyboard state `keyAction` reads (`canStop`, `empty`, `paletteOpen`).
  function keyHints(caps, mode, c) {
    if (mode && !mode.canType) return "";
    const hints = ["↵ send", "⇧↵ new line", "/ commands", "@ files", "↑ earlier prompts"];
    if (mode && mode.alt && caps.interject) hints.splice(2, 0, mode.alt.kind === "queue" ? "⌥↵ queue" : "⌥↵ interject");
    if (c && c.modeChord) hints.push(`${modeKeys(caps.mode)} mode`);
    if (c && c.panelOpen && !c.paletteOpen) hints.push("Esc close the panel");
    else if (escStops(c)) hints.push("Esc stop");
    return hints.join(" · ");
  }

  /// What the composer offers for this session: whether it can send at all,
  /// the label and the `when` of the main button, and the other choice. The
  /// states: `gone`, `shell`, `foreign` (a session another process owns: no
  /// input of ours reaches it), `asleep` (stashed or ended: sending resumes it),
  /// `working` (the main button sends into the turn where the agent takes
  /// typed text mid-turn, as its own terminal does, and queues elsewhere),
  /// `question` (a prompt is on screen: type, but not send), `ready`.
  /// `asking`: a question is on the session's screen, read just now. The
  /// status alone misses one: no hook says an agent's own question is up.
  /// `panel`: the terminal holds a panel in place of its input box, whose
  /// moving screen reads as work; a send closes it first (`leave_panel`).
  function sendMode({ session, shell = false, caps, asking = false, panel = false } = {}) {
    if (shell) return { state: "shell", canSend: false, canType: false, primary: null, alt: null, note: "This is a shell terminal: type in its terminal." };
    if (!session) return { state: "gone", canSend: false, canType: false, primary: null, alt: null, note: "This session is gone: it is no longer listed. Start or open a session to talk to it." };
    if (caps && caps.blocked === "foreign") {
      return { state: "foreign", canSend: false, canType: false, primary: null, alt: null, note: "This session runs outside clash: take it over to talk to it from here." };
    }
    if (!session.is_running) {
      const err = session.status === "Errored";
      return {
        state: "asleep",
        canSend: true,
        canType: true,
        primary: { label: "Resume and send", when: "auto", kind: "resume" },
        alt: null,
        note: err ? "It stopped with an error. Sending resumes it with your message." : "This session is asleep. Sending wakes it with your message.",
      };
    }
    if (session.status === "Prompting" || asking) {
      return { state: "question", canSend: false, canType: true, primary: { label: "Send", when: "auto", kind: "send" }, alt: null, note: "A question is waiting on screen. Answer it first." };
    }
    if (panel) return { state: "panel", canSend: true, canType: true, primary: { label: "Close the panel and send", when: "now", kind: "send" }, alt: null, note: "" };
    if (isWorkingStatus(session)) {
      // Nothing takes input while it is still starting, whatever the agent.
      const interjects = !!(caps && caps.interject) && session.status !== "Starting";
      const queue = { label: "Queue", when: "auto", kind: "queue" };
      if (interjects && caps.interjectVia === "type" && !caps.blocked) {
        return {
          state: "working",
          canSend: true,
          canType: true,
          primary: { label: "Send", when: "now", kind: "interject" },
          alt: queue,
          note: "It is working: your message goes in now and it reads it at its next step. Queue holds one until it is idle.",
        };
      }
      return {
        state: "working",
        canSend: true,
        canType: true,
        primary: queue,
        alt: interjects ? { label: "Interject now", when: "now", kind: "interject" } : null,
        note: interjects ? "Queued prompts go in when it is next idle. Interject sends now." : "Queued prompts go in when it is next idle.",
      };
    }
    return { state: "ready", canSend: true, canType: true, primary: { label: "Send", when: "auto", kind: "send" }, alt: null, note: "" };
  }

  /// The `when` a send takes: the main button's, or the other choice's for the
  /// alternate key.
  function whenFor(mode, alt) {
    if (alt) return mode && mode.alt ? mode.alt.when : null;
    return mode && mode.primary ? mode.primary.when : null;
  }

  // ── Pending bubbles ────────────────────────────────────────────

  const norm = (s) => String(s || "").replace(/\s+/g, " ").trim();

  /// A prompt sent and not yet in the transcript: `{ id, text, at }`, with
  /// `typed` (the words after its attached files' paths) when it carried files.
  // ── What a command drew on the terminal ─────────────────────────────

  /// The built-in command a message runs, by name; "" for any other text.
  /// Only a built-in draws on the terminal what no transcript records.
  function builtinCommand(text, commands) {
    const m = /^\/([\w:.-]+)(?:\s|$)/.exec(String(text || "").trim());
    if (!m) return "";
    const c = (commands || []).find((x) => x && x.name === m[1]);
    return c && c.source === "builtin" ? m[1] : "";
  }

  const PANEL_LINES = 120;
  const PANELS_KEPT = 12;
  /// A command's own echo, with the prompt mark before it.
  const PANEL_ECHO = /^\s*[❯›>]\s*\/\S/;
  /// Nothing but frame characters and a prompt mark.
  const PANEL_EDGE = /^[\s─━▔▁═│┃╭╮╰╯┌┐└┘❯›>]*$/;
  /// A row of nothing but braille art: Claude Code animates one over a panel.
  const PANEL_ART = /^[\s●]*[\u2801-\u28ff][\s●\u2800-\u28ff]*$/;
  const isRule = (l) => l.length >= 20 && (l.match(/[─━▔▁═]/g) || []).length >= l.length * 0.6;

  /// What a command put on the screen: the lines of `after` that `before`
  /// (the screen just ahead of the command) did not hold, from the first new
  /// one down to the agent's input box, without the frame around them or the
  /// command's own echo. Blank lines inside are kept.
  function panelLines(before, after) {
    const had = new Map();
    for (const l of before || []) {
      const k = String(l).trimEnd();
      if (k.trim()) had.set(k, (had.get(k) || 0) + 1);
    }
    const out = [];
    let content = false;
    for (const l of after || []) {
      const k = String(l).trimEnd();
      const blank = !k.trim();
      const left = had.get(k) || 0;
      const old = !blank && left > 0;
      if (old) had.set(k, left - 1);
      if (!out.length && (blank || old)) continue;
      // Past what the command drew, a rule opens the input box.
      if (content && isRule(k)) break;
      if (old) continue;
      if (!blank && !PANEL_EDGE.test(k) && !PANEL_ECHO.test(k)) content = true;
      out.push(k);
    }
    while (out.length && PANEL_EDGE.test(out[0])) out.shift();
    if (out.length && PANEL_ECHO.test(out[0])) out.shift();
    while (out.length && PANEL_EDGE.test(out[0])) out.shift();
    while (out.length && PANEL_EDGE.test(out[out.length - 1])) out.pop();
    return content ? out.slice(0, PANEL_LINES) : [];
  }

  /// A new panel for `text` (the command as typed), placed after the turn
  /// `after` ("" = before every turn), and the list holding it: older panels
  /// stop following the screen, and only the latest few are kept.
  function panelAdd(list, text, after, now = Date.now()) {
    const panel = { id: `${now}:${(list || []).length}`, text: String(text || "").trim(), after: after || "", at: now, lines: [], live: true };
    const kept = (list || []).map((p) => (p.live ? { ...p, live: false } : p));
    return { panel, list: [...kept, panel].slice(-PANELS_KEPT) };
  }

  /// The panels once another message is sent: what a command printed is all
  /// there; one the terminal holds is still followed.
  function panelsRest(panels) {
    return (panels || []).map((p) => (p.live && !p.screen ? { ...p, live: false } : p));
  }

  /// The panels once the transcript has moved on. A panel read by diffing
  /// the screen is dropped when its command became a turn (the turn tells it).
  /// One the terminal drew in place of its input box is in no transcript: it
  /// stays, after the turn its command became.
  function panelsSettle(panels, turns) {
    const out = [];
    for (const p of panels || []) {
      const turn = (turns || []).find((t) => String(t.prompt || "").trim() === p.text && (t.startedAt || 0) >= p.at - 5000);
      if (!turn) out.push(p);
      else if (p.screen && p.lines.length) out.push(p.after === `t${turn.startedAt}` ? p : { ...p, after: `t${turn.startedAt}` });
    }
    return out;
  }

  const PANEL_NAMELESS = "On the terminal";

  /// The panels after one read of the screen. `lines` is the panel the
  /// terminal holds in place of its input box (empty: none). A new one gets a
  /// card named after `command` (the slash command just sent, if any); the one
  /// being followed takes the new text; one that left the screen keeps what it
  /// showed, and follows again if the same panel comes back. Returns `panels`
  /// itself when nothing changed.
  function panelsFollow(panels, lines, { after = "", command = "", now = Date.now() } = {}) {
    const list = panels || [];
    const text = (lines || []).filter((l) => !PANEL_ART.test(l)).slice(0, PANEL_LINES);
    const live = list.find((p) => p.live && p.screen);
    if (!text.length) return live ? list.map((p) => (p === live ? { ...p, live: false } : p)) : list;
    const same = (p) => p.lines.join("\n") === text.join("\n");
    if (live) return same(live) ? list : list.map((p) => (p === live ? { ...p, lines: text } : p));
    // Opened again unchanged: the card it has follows the screen again.
    const last = list[list.length - 1];
    if (last && last.screen && same(last)) return list.map((p) => (p === last ? { ...p, live: true } : p));
    const added = panelAdd(list, command || PANEL_NAMELESS, after, now);
    return added.list.map((p) => (p === added.panel ? { ...p, screen: true, lines: text } : p));
  }

  /// A panel as its card shows it.
  function panelView(p) {
    const lines = (p && p.lines) || [];
    // Without the terminal's own left margin.
    const margin = Math.min(...lines.filter((l) => l.trim()).map((l) => l.search(/\S/)));
    const text = lines.map((l) => l.slice(margin)).join("\n");
    return {
      text,
      note: lines.length ? (p.live ? "On the terminal now" : "What the terminal showed") : p.live ? "Reading the terminal…" : "The terminal showed nothing new",
      // A panel that stays open says how to leave it.
      // A panel in place of the input box leaves on Esc; another says so.
      closable: !!p.live && (!!p.screen || /\besc\b[^\n]*\b(close|cancel|exit|dismiss|go back)\b/i.test(text)),
    };
  }

  /// The panel that is up on the terminal and leaves on Esc, if any.
  function openPanel(panels) {
    return (panels || []).find((p) => panelView(p).closable) || null;
  }

  /// The thread's order: each turn (by key), then the panels that came after
  /// it; a panel whose turn is not shown comes first.
  function weavePanels(keys, panels) {
    const out = [];
    const known = new Set(keys || []);
    for (const p of panels || []) if (!known.has(p.after)) out.push({ panel: p });
    for (const key of keys || []) {
      out.push({ key });
      for (const p of panels || []) if (p.after === key) out.push({ panel: p });
    }
    return out;
  }

  function pendingAdd(list, text, now = Date.now(), typed = null) {
    const t = String(text || "");
    const p = { id: `${now}:${(list || []).length}`, text: t, at: now };
    if (typed != null) p.typed = String(typed);
    return [...(list || []), p];
  }

  /// What the terminal's input box holds, once two reads in a row found it: a
  /// message on its way in passes through that box. `read` is the last one.
  function terminalDraft(read, screen) {
    const text = String((screen && screen.draft) || "");
    return { read: text, shown: text && text === read ? text : "" };
  }

  /// What waits in the agent's own queue (`waiting` of a read), but for what a
  /// chip sent; nothing once its process is gone, and its queue with it.
  function waitingView(waiting, silent, live) {
    if (!live) return [];
    const hidden = (w) => (silent || []).some((s) => s.text === String(w.text || "").trim() && (w.at || 0) >= s.at - 5000 && (w.at || 0) <= s.at + SILENT_WINDOW_MS);
    return (waiting || []).filter((w) => w && w.text && !hidden(w));
  }

  /// The pending prompts the transcript does not show yet. A turn settles the
  /// oldest pending prompt it began after (a little before it, for clocks)
  /// whose text it holds — equal, or the same start when the agent appended
  /// attachments, or for a prompt that carried files the same end (the agent
  /// may record an image's path as a placeholder) — and each turn settles one.
  /// A message that went into a turn under way settles on that turn's `you`
  /// step, and one in the agent's queue on its `waiting` entry. Old ones are
  /// dropped, but not while the agent is `busy`: it may only read them later.
  function reconcilePending(pending, turns, now = Date.now(), { waiting = [], busy = false } = {}) {
    const used = new Set();
    const keep = [];
    for (const p of pending || []) {
      const want = norm(p.text);
      const holds = (text) => {
        const got = norm(text);
        if (got === want || (want.length >= 8 && got.startsWith(want))) return true;
        return p.typed != null && got.endsWith(norm(p.typed));
      };
      let hit = null;
      (turns || []).some((t, ix) => {
        if (!used.has(ix) && (t.startedAt || 0) >= p.at - 5000 && holds(t.prompt)) hit = ix;
        else {
          const si = (t.steps || []).findIndex((st, sx) => st.kind === "you" && !used.has(`${ix}:${sx}`) && (st.at || 0) >= p.at - 5000 && holds(st.detail || st.what));
          if (si >= 0) hit = `${ix}:${si}`;
        }
        return hit != null;
      });
      if (hit == null) {
        const wi = waiting.findIndex((w, i) => !used.has(`w${i}`) && (w.at || 0) >= p.at - 5000 && holds(w.text));
        if (wi >= 0) hit = `w${wi}`;
      }
      if (hit != null) {
        used.add(hit);
        continue;
      }
      const command = p.text.startsWith("/");
      if (now - p.at > (command ? PENDING_COMMAND_MS : PENDING_DROP_MS) && (command || !busy)) continue;
      keep.push({ ...p, late: !command && now - p.at > PENDING_LATE_MS });
    }
    return keep;
  }

  /// The queued prompts as bubbles: their position in the queue (what
  /// `cancel_queued_prompt` takes) and how much to show.
  function queuedView(texts) {
    return (texts || []).map((text, index) => ({ index, text: String(text), lines: String(text).split("\n").length }));
  }

  // ── The question card ──────────────────────────────────────────

  /// The card for a screen reading: the question and one choice per option,
  /// each answered by its own key. `null` when nothing is asked or no option
  /// could be read.
  function questionView(screen) {
    const p = screen && screen.prompt;
    if (!p || !Array.isArray(p.choices)) return null;
    const choices = p.choices
      .filter((c) => c && /^[1-9]$/.test(String(c.key)))
      .map((c) => ({
        key: String(c.key),
        label: String(c.label || "").slice(0, 240),
        detail: String(c.detail || "").slice(0, 400),
        // A checkbox's state, null for an option that is simply picked.
        checked: typeof c.checked === "boolean" ? c.checked : null,
        typed: !!c.typed,
      }))
      .sort((a, b) => Number(a.key) - Number(b.key));
    // Every question answered: only the row that sends them is left.
    if (!choices.length && !p.action) return null;
    const range = !choices.length ? "" : choices.length > 1 ? `${choices[0].key}–${choices[choices.length - 1].key}` : choices[0].key;
    return {
      question: String(p.question || "").slice(0, 400),
      about: String(p.about || "").slice(0, 600),
      choices,
      range,
      multi: choices.some((c) => c.checked !== null),
      // The row that confirms a checkbox list, and whether ←/→ move between
      // the dialog's questions.
      action: String(p.action || "").slice(0, 40),
      steps: !!p.steps,
      shown: p,
      // Everything the backend compares before it acts on the dialog.
      key: JSON.stringify(p),
    };
  }

  /// The key a digit answers, or `null`: the card must offer it, and no text
  /// the digit belongs to may be in play: the composer holds none (`empty`) and
  /// no text field has the keyboard (`inField`). One rule for the key handler
  /// and for `questionHint`.
  function questionKey(key, view, { empty = true, inField = false } = {}) {
    if (!view || !empty || inField || !/^[1-9]$/.test(String(key))) return null;
    return view.choices.some((c) => c.key === key && !c.typed) ? key : null;
  }

  /// What the card says about answering by key, from the same rule: digits
  /// answer while the keyboard is on the card and not in a field.
  function questionHint(view, { inField = false } = {}) {
    if (!view || !view.choices.length) return "";
    if (view.multi) {
      const then = view.action ? `then ${view.action}` : "then confirm";
      return inField ? `Tick what applies, ${then}` : `Press ${view.range} to tick, ${then}`;
    }
    return inField ? "Click a choice, or Shift+Tab to the card and press " + view.range : `Press ${view.range} to answer`;
  }

  // ── Status strip and live line ─────────────────────────────────

  /// A turn the transcript still shows under way and that wrote a line lately:
  /// the agent is working even when the screen detector says it waits (it
  /// calls eight silent seconds "waiting").
  function midTurn(last, now = Date.now()) {
    if (!last || (last.end || "working") !== "working") return false;
    return now - (last.endedAt || last.startedAt || 0) < MID_TURN_MS;
  }

  /// Whether `last`, the newest turn, may still be at work: its session runs,
  /// and is not at its prompt with that turn quiet. A turn can end with no
  /// word of it in the transcript (a prompt nothing answered), and the
  /// terminal is then the truth: Claude Code's input box with no turn running.
  function turnLive(session, last, now = Date.now()) {
    if (!session || !session.is_running) return false;
    if (!session.at_prompt) return true;
    const wrote = last ? last.endedAt || last.startedAt || 0 : 0;
    return now - wrote < AT_PROMPT_SETTLE_MS;
  }

  /// Whether the newest turn stands on a question the agent asked you and
  /// nothing has followed: its dialog should be on screen.
  function awaitsAnswer(last) {
    if (!last || (last.end || "working") !== "working") return false;
    const steps = last.steps || [];
    return steps.length > 0 && steps[steps.length - 1].kind === "ask";
  }

  /// A running figure that moves every second: `42 s`, `1 m 12 s`, `1 h 05 m`
  /// (the shared `runDuration` rounds to the minute, which would look stuck).
  function elapsed(ms) {
    const s = Math.max(0, Math.floor(ms / 1000));
    if (s < 60) return `${s} s`;
    const m = Math.floor(s / 60);
    if (m < 60) return `${m} m ${String(s % 60).padStart(2, "0")} s`;
    return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} m`;
  }

  /// The strip over the composer. `agentName`: `agentCaps(…).label`; `model` when
  /// known; `last`: the newest turn (a `Run`) or null. `text` is said only where
  /// the thread cannot say it (asleep, errored, ended): working has the live line,
  /// a question its card, and waiting the last answer.
  function stripView({ session, mode, agentName, model, last, queued = 0, now = Date.now() }) {
    const base = { agent: agentName || "", model: model || "", queued, text: "" };
    if (!session) return { ...base, tone: "gone", text: "Session ended" };
    if (!session.is_running) return { ...base, tone: session.status === "Errored" ? "error" : "asleep", text: session.status === "Errored" ? "Stopped with an error" : "Asleep: sending resumes it" };
    if (session.status === "Prompting" || (mode && mode.state === "question")) return { ...base, tone: "question" };
    const works = isWorkingStatus(session) && !(mode && mode.state === "panel");
    if (works || (midTurn(last, now) && turnLive(session, last, now))) return { ...base, tone: "working" };
    return { ...base, tone: "waiting" };
  }

  function liveLine(view, now = Date.now()) {
    if (!view || view.status !== "working") return null;
    const since = view.run && view.run.startedAt ? now - view.run.startedAt : 0;
    let step = "";
    for (const b of view.blocks || []) if (b.kind === "tools") for (const s of b.steps) if (s.current) step = s.text;
    return { text: since > 0 ? `Working… ${elapsed(since)}` : "Working…", step };
  }

  /// Whether the transcript is due: fast while the agent works or a prompt is
  /// pending, slow otherwise.
  function pollDue(last, now, busy) {
    return !last || now - last >= (busy ? POLL_FAST_MS : POLL_IDLE_MS);
  }

  /// Whether the newest turn started or ended between two reads of the
  /// turns: the session's status moves with it, sooner than its next refresh.
  function turnMoved(before, after) {
    const a = before && before.length ? before[before.length - 1] : null;
    const b = after && after.length ? after[after.length - 1] : null;
    if (!a || !b) return !!a !== !!b;
    return a.startedAt !== b.startedAt || (a.end || "working") !== (b.end || "working");
  }

  /// Whether a read held up to `hold` ms is made again at once: the
  /// transcript moved (a new stamp came back) or the backend held it most of
  /// the wait. A quick answer with nothing new (a backend that does not hold,
  /// an error) waits for the tick's pace instead.
  function holdAgain(sent, reply, took, hold) {
    if (reply && Array.isArray(reply.turns) && reply.stamp !== sent) return true;
    return !!reply && took >= hold / 2;
  }

  // ── The composer's look: one button, a tone, a welcome ─────────

  /// The tones the composer's card takes, from the strip's: the focus ring
  /// and the edge follow them (`style.css` has a rule for each).
  const COMPOSE_TONES = ["idle", "working", "question", "error"];

  function composeTone(tone) {
    return COMPOSE_TONES.includes(tone) ? tone : "idle";
  }

  /// How long after a send the round button stays a (disabled) send arrow
  /// before it may turn into Stop, and while the pointer is still on it: a
  /// second click meant for "send" must not interrupt the turn it started.
  const STOP_ARM_MS = 1500;

  /// Whether the round button may turn into Stop: nothing was sent a moment
  /// ago and the pointer is not still on it.
  function stopArmed({ sentAt = 0, now = Date.now(), hovering = false } = {}) {
    return !hovering && now - sentAt >= STOP_ARM_MS;
  }

  /// Stop, while the agent works and the agent's interrupt key is known
  /// (`caps`): `null` when there is none, else whether it is `disabled` (the
  /// agent's own guard against a second press is still running). The one
  /// answer for the round button, the small Stop beside a draft and Esc.
  function stopControl({ mode, tone, sending = false, caps, locked = false }) {
    if (tone !== "working" || !mode.canSend || sending || !caps || !caps.stopKey || caps.blocked) return null;
    return { disabled: !!locked };
  }

  /// What the one round button does. While the agent works and the field is
  /// empty it is Stop (once it is `armed`, see `stopArmed`); with text in the
  /// field it sends in the mode's own way.
  /// A question on screen, a session that is gone and an empty field leave it
  /// disabled.
  function primaryAction({ mode, tone, hasText = false, sending = false, caps, locked = false, armed = true }) {
    const stop = stopControl({ mode, tone, sending, caps, locked });
    if (stop && !hasText && armed) return { kind: "stop", label: "Stop", disabled: stop.disabled };
    return { kind: "send", label: mode.primary ? mode.primary.label : "Send", disabled: !mode.canSend || !hasText || sending };
  }

  /// The small Stop beside a draft: shown while the agent works and the field
  /// holds text, since the round button then sends.
  function draftStop(args) {
    const stop = stopControl(args);
    return stop && args.hasText ? stop : null;
  }

  /// Whether the empty thread shows the welcome: the session can be written
  /// to, nothing is on its way and the transcript has been read and holds no
  /// turn.
  function showWelcome({ turns, pending = 0, mode, loaded = true }) {
    return !!loaded && !turns && !pending && !!mode && !!mode.canType;
  }

  /// What the tab's head and outline show: with no turn and nothing on its
  /// way there is nothing to list, search or follow, so only the welcome and
  /// the composer remain.
  function headView({ turns, pending = 0 }) {
    const any = turns > 0 || pending > 0;
    return { outline: any, tools: any };
  }

  /// The welcome: the agent's mark, a question, and a few openings that fill
  /// the field (never send). `cwd` is where the session works.
  function welcomeView({ caps, cwd = "" }) {
    const folder = String(cwd || "").split("/").filter(Boolean).pop() || "";
    const where = folder ? ` in ${folder}` : "";
    return {
      glyph: agentGlyph(caps),
      title: `What should ${caps.label || "the agent"} do?`,
      hint: folder ? `Working in ${folder}. Pick a start or write your own.` : "Pick a start or write your own.",
      suggestions: [
        { label: "Explain this codebase", text: `Give me a tour of this codebase${where}: its layout, its entry points and how the parts fit together.` },
        { label: "Review my changes", text: "Review my uncommitted changes and list anything risky or unfinished." },
        { label: "Find a bug", text: "Look for bugs in the code I changed recently and tell me what you find before you fix anything." },
        { label: "Add tests", text: "Add tests for the code I changed most recently, in the style of the tests already here." },
      ],
    };
  }

  /// The keys of `keys` that were not in `seen`: the nodes that are new and
  /// may animate in. The first paint (`seen` is null) animates nothing, and a
  /// repaint of nodes already seen never animates again.
  function newKeys(seen, keys) {
    if (!seen) return [];
    return keys.filter((k) => !seen.has(k));
  }

  const api = {
    CONV_TICK_MS,
    MODE_SETTLE_MS,
    DIALOG_SETTLE_MS,
    WHEN_TICK_MS,
    POLL_FAST_MS,
    TURNS_HOLD_MS,
    POLL_IDLE_MS,
    ANSWER_SETTLE_MS,
    SCREEN_HOLD_S,
    SCREEN_GAP_MS,
    PENDING_LATE_MS,
    PENDING_DROP_MS,
    HISTORY_MAX,
    PALETTE_MAX,
    MENTION_LIMIT,
    activeToken,
    atMention,
    applyCompletion,
    commandScore,
    rankCommands, withSaveRow,
    paletteMove,
    fileRow,
    pushHistory,
    historyStep,
    keyAction,
    isWorkingStatus,
    agentMark,
    inkShift,
    GLYPH_HUES,
    agentGlyph,
    stopTitle,
    COMPOSE_TONES,
    composeTone,
    STOP_ARM_MS,
    stopArmed,
    stopControl,
    primaryAction,
    draftStop,
    showWelcome,
    headView,
    welcomeView,
    newKeys,
    agentCaps,
    REFUSALS,
    refusal,
    altTitle,
    modelCommand,
    modelRows,
    modelNotice,
    effortCommand,
    ATTACH_MAX,
    attachmentOf,
    attachmentsAdd,
    dropPasteText,
    withAttachments,
    effortRows,
    effortLabel,
    modeLabel,
    modeRows,
    modePicked,
    modeNotice,
    chordMatches,
    awaitsAnswer,
    effortNotice,
    escStops,
    keyHints,
    sendMode,
    whenFor,
    PANEL_SETTLE_MS,
    PANEL_WATCH_MS,
    PANEL_POLL_MS,
    builtinCommand,
    panelLines,
    panelAdd,
    panelsRest,
    panelsSettle,
    panelView,
    openPanel,
    PANEL_NAMELESS,
    panelsFollow,
    silentAdd,
    withoutSilent,
    weavePanels,
    pendingAdd,
    terminalDraft,
    waitingView,
    reconcilePending,
    queuedView,
    questionView,
    questionKey,
    questionHint,
    stripView,
    liveLine,
    midTurn,
    turnLive,
    AT_PROMPT_SETTLE_MS,
    elapsed,
    pollDue,
    holdAgain,
    turnMoved,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
