// clash instances — the pure half of the Machines view and the phone page
// (docs/remote.md).
//
// An instance is a clash GUI you can see: `{ kind, name, url, token }`.
// `kind: "local"` is the clash this page runs inside (read from its own state,
// no HTTP, no token); `kind: "remote"` is another clash reached over HTTP with
// its pairing token. Status, polling and inbox logic are the same for both —
// only the transport differs, and the transport is the caller's: the phone
// page fetches, the desktop GUI asks its backend. Drawn by `remote/remote.js`
// (phone) and the *Machines* section of app.js (desktop).
(function () {
  "use strict";
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);

  /// How often an instance is polled.
  const REMOTE_POLL_MS = 5000;
  /// Failed polls in a row before an instance that was connected reads as
  /// unreachable rather than reconnecting.
  const REMOTE_LOST_AFTER = 3;
  const REMOTE_STORAGE_KEY = "clash.remote.instances";

  /// The token an older pairing link carried in its fragment (`#token=…`).
  /// Who can reach an address: this machine only, the tailnet (100.64/10,
  /// encrypted by WireGuard) or the network it sits on (plain HTTP to
  /// everyone there). Mirrors the `reach` of `bind_choices`.
  function reachOf(url) {
    let host;
    try {
      host = new URL(url).hostname.replace(/^\[|\]$/g, "");
    } catch (_) {
      return "network";
    }
    if (host === "localhost" || host === "::1" || /^127\./.test(host)) return "this-machine";
    const m = /^100\.(\d+)\./.exec(host);
    if (m && (Number(m[1]) & 0xc0) === 64) return "tailnet";
    if (/\.ts\.net$/i.test(host)) return "tailnet";
    return "network";
  }

  /// A terminal size from a peer's screen view, bounded: the peer is
  /// untrusted, and xterm allocates the whole grid it is given.
  function termSize(view) {
    const clamp = (v, max, dflt) => (Number.isInteger(v) && v > 0 ? Math.min(v, max) : dflt);
    return { cols: clamp(view && view.cols, 500, 80), rows: clamp(view && view.rows, 300, 24) };
  }

  /// A machine's new Insights suggestions (`/api/state` → `insights`), read
  /// as untrusted and capped: what attention.js `attentionRows` takes as
  /// `insights`, or null. A suggestion is started here only when the machine
  /// says it can be (`remote`), and has no page to open.
  function remoteInsights(raw) {
    const str = (v, max) => (typeof v === "string" ? v.trim().slice(0, max) : "");
    if (!raw || typeof raw !== "object" || !Array.isArray(raw.items)) return null;
    const items = raw.items
      .filter((it) => it && typeof it === "object" && /^[a-z-]{1,20}:[a-z0-9-]{1,60}$/.test(it.identity))
      .slice(0, 12)
      .map((it) => ({
        identity: it.identity,
        kind: str(it.kind, 20),
        kindLabel: str(it.kindLabel, 40) || "Suggestion",
        title: str(it.title, 200) || "Untitled suggestion",
        why: str(it.why, 600),
        saves: str(it.saves, 120),
        act: it.remote === true ? str(it.act, 40) : "",
        page: false,
      }));
    const finishedAt = Number.isFinite(raw.finishedAt) && raw.finishedAt > 0 ? raw.finishedAt : 0;
    return items.length ? { runId: str(raw.runId, 40), count: items.length, finishedAt, items } : null;
  }

  /// Every open suggestion, as the desktop's Insights page groups them,
  /// read as untrusted: each card in the shape insight-card.js draws, or
  /// null when there is nothing to list.
  function remoteSuggestions(raw) {
    const str = (v, max) => (typeof v === "string" ? v.trim().slice(0, max) : "");
    if (!raw || typeof raw !== "object" || !Array.isArray(raw.groups)) return null;
    const card = (c) => {
      const ev = c.evidence && typeof c.evidence === "object" ? c.evidence : {};
      const conf = c.confidence && typeof c.confidence === "object" ? c.confidence : {};
      const act = c.action && typeof c.action === "object" ? c.action : {};
      return {
        identity: c.identity,
        kind: /^[a-z-]{1,20}$/.test(c.kind) ? c.kind : "other",
        kindLabel: str(c.kindLabel, 40) || "Suggestion",
        glyph: str(c.glyph, 4) || "•",
        title: str(c.title, 200) || "Untitled suggestion",
        why: str(c.why, 600),
        saves: str(c.saves, 120),
        evidence: {
          line: str(ev.line, 200),
          about: str(ev.about, 120),
          examples: (Array.isArray(ev.examples) ? ev.examples : []).map((x) => str(x, 300)).filter(Boolean).slice(0, 3),
        },
        confidence: { id: ["high", "medium", "low"].includes(conf.id) ? conf.id : "low", label: str(conf.label, 40) },
        action: { label: str(act.label, 40), does: str(act.does, 300), problem: str(act.problem, 200) || null },
        remote: c.remote === true,
      };
    };
    let left = 40;
    const groups = raw.groups
      .filter((g) => g && typeof g === "object" && Array.isArray(g.cards))
      .map((g) => {
        const cards = g.cards.filter((c) => c && typeof c === "object" && /^[a-z-]{1,20}:[a-z0-9-]{1,60}$/.test(c.identity)).slice(0, Math.max(0, left)).map(card);
        left -= cards.length;
        return { id: str(g.id, 20), label: str(g.label, 60), hint: str(g.hint, 200), cards };
      })
      .filter((g) => g.cards.length);
    if (!groups.length) return null;
    const finishedAt = Number.isFinite(raw.finishedAt) && raw.finishedAt > 0 ? raw.finishedAt : 0;
    return { runId: str(raw.runId, 40), finishedAt, summary: str(raw.summary, 1200), total: groups.reduce((n, g) => n + g.cards.length, 0), groups };
  }

  /// What a screen answer draws, read as untrusted (it comes from another
  /// clash): its bytes and cursor, or null when it is not a screen.
  function screenFrame(view) {
    if (!view || typeof view.ansi !== "string" || !view.ansi) return null;
    let bin;
    try {
      bin = atob(view.ansi);
    } catch {
      return null;
    }
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const at = (v, max) => (Number.isInteger(v) && v >= 0 ? Math.min(v, max) : 0);
    const [row, col] = Array.isArray(view.cursor) ? view.cursor : [];
    return { bytes, row: at(row, 300), col: at(col, 500), hidden: !!view.cursor_hidden };
  }

  /// Another machine's address as typed (`100.64.1.2:7878`, or any URL of
  /// its page) → its origin, or null. Mirrors `parse_origin` in
  /// `application::remote`: no credentials, no other scheme.
  function parseOrigin(text) {
    let t = String(text || "").trim();
    if (!t) return null;
    if (!/^[a-z]+:\/\//i.test(t)) t = `http://${t}`;
    try {
      const u = new URL(t);
      if (u.protocol !== "http:" && u.protocol !== "https:") return null;
      if (u.username || u.password) return null;
      if (!/^[A-Za-z0-9.\-:[\]]+$/.test(u.host)) return null;
      return u.origin;
    } catch (_) {
      return null;
    }
  }

  /// A typed pairing code, as sent: its digits only.
  function pairCode(text) {
    return String(text || "").replace(/\D/g, "");
  }

  /// The six digits as the desktop shows them: `424 242`.
  function showCode(code) {
    const c = pairCode(code);
    return c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c;
  }

  /// The local instance. It has no url and no token: nothing about it goes
  /// over the network.
  function localInstance(name) {
    return { kind: "local", name: name || "This machine", url: "", token: "" };
  }

  /// One key per instance: the local one is unique, remote ones are their origin.
  function instanceKey(inst) {
    return inst && inst.kind === "local" ? "local" : (inst && inst.url) || "";
  }

  /// Add or re-pair a remote instance (same origin = same instance; the new
  /// token wins).
  function addInstance(list, { url, token, name }) {
    const all = list || [];
    const old = all.find((i) => i.kind !== "local" && i.url === url);
    const rest = all.filter((i) => !(i.kind !== "local" && i.url === url));
    let host = url;
    try {
      host = new URL(url).hostname;
    } catch (_) {}
    return [...rest, { kind: "remote", url, token: token || "", name: name || (old && old.name) || host }];
  }

  function removeInstance(list, url) {
    return (list || []).filter((i) => i.kind === "local" || i.url !== url);
  }

  /// Local first, then remote instances by name — "this one" is always on top.
  function orderInstances(list) {
    return [...(list || [])].sort((a, b) => {
      if ((a.kind === "local") !== (b.kind === "local")) return a.kind === "local" ? -1 : 1;
      return String(a.name).localeCompare(String(b.name));
    });
  }

  /// Read the paired remote instances. Storage can be missing or throw
  /// (private mode); an unreadable list is an empty one.
  function loadInstances(storage) {
    try {
      const raw = storage && storage.getItem(REMOTE_STORAGE_KEY);
      const list = raw ? JSON.parse(raw) : [];
      return Array.isArray(list)
        ? list
            .filter((i) => i && typeof i.url === "string" && typeof i.token === "string")
            .map((i) => ({ kind: "remote", url: i.url, token: i.token, name: i.name || i.url }))
        : [];
    } catch (_) {
      return [];
    }
  }

  /// Persist the remote instances only — the local one is never stored.
  function saveInstances(storage, list) {
    try {
      const remote = (list || []).filter((i) => i.kind !== "local");
      if (storage) storage.setItem(REMOTE_STORAGE_KEY, JSON.stringify(remote));
      return true;
    } catch (_) {
      return false;
    }
  }

  /// The record kept per instance: what the last answer was and when.
  function emptyPoll() {
    return { status: null, okAt: 0, failures: 0, unauthorized: false, error: "" };
  }

  /// Fold one poll result into the record. `result` is `{ ok, status }`,
  /// `{ unauthorized: true }` or `{ error }`; `now` is this page's clock.
  /// Is this page older than the clash that served it? `served` is the
  /// version that clash first answered with; a later answer with another
  /// one means clash was updated and the page's code is the old one. The
  /// closed-clash helper answers for another binary: never a reason.
  function pageStale(served, status) {
    if (!served || !status || status.closed) return false;
    return typeof status.version === "string" && status.version !== "" && status.version !== served;
  }

  function recordPoll(poll, result, now) {
    if (result && result.ok && result.status && result.status.app === "clash") {
      return { status: result.status, okAt: now, failures: 0, unauthorized: false, error: "" };
    }
    const p = { ...(poll || emptyPoll()) };
    p.failures += 1;
    p.unauthorized = !!(result && result.unauthorized);
    p.error = (result && result.error) || (p.unauthorized ? "pairing token refused" : "no answer");
    return p;
  }

  const remoteAgo = (at, now) => words().agoWords(at, now);

  function remoteDuration(ms) {
    const min = Math.max(0, Math.floor(ms / 60000));
    if (min < 60) return `${min} min`;
    const h = Math.floor(min / 60);
    if (h < 24) return `${h} h ${min % 60} min`;
    return `${Math.floor(h / 24)} d ${h % 24} h`;
  }

  /// What the page offers for a closed clash: a start (`{ start: true }`)
  /// when the desktop allows actions, else why not (`{ hint }`); null otherwise.
  function startOffer(ind, allow) {
    if (!ind || ind.state !== "closed") return null;
    if (allow && allow.actions) return { start: true };
    return { hint: "Allow actions in clash on that machine (Settings → Remote access) to start it from here." };
  }

  /// The notifications control for the machine this page is served from
  /// (Web Push is per page origin, so only it can notify): `null` for any
  /// other machine, else `{ state, text, action }` where `action` is `on`,
  /// `off` or null. `facts`: `{ here, secure, worker, push, ios, standalone,
  /// permission, server: null | { enabled, subscribed, key } }`.
  function pushView(facts) {
    const f = facts || {};
    if (!f.here) return null;
    const say = (state, text, action = null) => ({ state, text, action });
    if (!f.secure) return say("insecure", "Notifications need this page over https — open it at your tunnel's address.");
    if (f.ios && !f.standalone) return say("install", "To get notifications, add clash to your Home Screen (Share → Add to Home Screen) and open it from there.");
    if (!f.worker || !f.push) return say("unsupported", "This browser can't show notifications from a web page.");
    if (!f.server) return say("checking", "Checking…");
    if (!f.server.enabled) return say("off-mac", "Notifications are off on that machine: Settings → Remote access → Send notifications.");
    if (!f.server.key) return say("no-key", "That machine has no notification key yet — try again in a moment.");
    if (f.permission === "denied") return say("denied", "Notifications are blocked for this page in this device's settings.");
    if (f.server.subscribed) return say("on", "On: this device hears from that machine when a session needs you.", "off");
    return say("off", "Off. Turn them on to hear when a session waits for your answer, errors or finishes.", "on");
  }

  /// A base64url key as the bytes `pushManager.subscribe` wants.
  function keyBytes(b64url) {
    const s = String(b64url || "").replace(/-/g, "+").replace(/_/g, "/");
    const pad = s + "=".repeat((4 - (s.length % 4)) % 4);
    const raw = typeof atob === "function" ? atob(pad) : Buffer.from(pad, "base64").toString("binary");
    return Uint8Array.from(raw, (c) => c.charCodeAt(0));
  }

  /// What a notification's tap opens (`web_push.rs` writes the hash):
  /// `#open=<session>`, `#keeper=<id>` or `#item=<project>/<slug>`, as
  /// `{ kind: "session" | "keeper", id }` or `{ kind: "item", key }`; or null.
  function openFromHash(hash) {
    const h = String(hash || "");
    const m = /(?:^#|&)(open|keeper)=([A-Za-z0-9._:-]{1,128})(?:&|$)/.exec(h);
    if (m) return { kind: m[1] === "open" ? "session" : "keeper", id: m[2] };
    const it = /(?:^#|&)item=([A-Za-z0-9._%-]{1,600}\/[A-Za-z0-9._%-]{1,600})(?:&|$)/.exec(h);
    if (!it) return null;
    try {
      return { kind: "item", key: it[1].split("/").map(decodeURIComponent).join("/") };
    } catch (_) {
      return null;
    }
  }

  /// A tab named by the address (`#tab=<name>`: a home-screen shortcut), or null.
  const APP_TABS = ["inbox", "sessions", "workflows", "keepers", "insights", "new"];
  function tabFromHash(hash) {
    const m = /(?:^#|&)tab=([a-z]{1,16})(?:&|$)/.exec(String(hash || ""));
    return m && APP_TABS.includes(m[1]) ? m[1] : null;
  }

  /// The page as an app: `installed` when it runs from the home screen (or as
  /// an installed desktop app), else how this browser installs it — `offer`
  /// `prompt` (the browser's own install dialog, Chrome and Android), `ios`
  /// (Safari's Share sheet), `dock` (Safari on a Mac) or null — with the words.
  /// `facts`: `{ standalone, ios, macSafari, canPrompt }`.
  function appView(facts) {
    const f = facts || {};
    if (f.standalone) return { installed: true, offer: null, text: "" };
    const say = (offer, text) => ({ installed: false, offer, text });
    if (f.canPrompt) return say("prompt", "Install clash as an app: full screen, its own icon, and notifications on this device.");
    if (f.ios) return say("ios", "Install clash as an app: tap Share, then Add to Home Screen, with Open as Web App on (off, the icon only opens a Safari tab). Open it from its icon and pair it there — the app keeps a pairing of its own.");
    if (f.macSafari) return say("dock", "Install clash as an app: File → Add to Dock.");
    return say(null, "");
  }

  /// What is said about one instance:
  /// - `connected` — the last poll answered;
  /// - `reconnecting` — it answered before, and the last one or two did not;
  /// - `unreachable` — no answer for `REMOTE_LOST_AFTER` polls, or never;
  /// - `unpaired` — it answers but refuses the token (rotated, or wrong);
  /// - `checking` — nothing heard yet.
  /// A count or a timestamp from a peer, as a finite number (else `fallback`):
  /// a peer's JSON is untrusted, and a string here would reach the markup.
  function num(v, fallback = 0) {
    return typeof v === "number" && Number.isFinite(v) ? v : fallback;
  }

  function instanceView(inst, poll, now) {
    const p = poll || emptyPoll();
    const st = p.status;
    let state;
    if (p.unauthorized) state = "unpaired";
    else if (!p.failures && p.okAt) state = "connected";
    else if (!p.failures) state = "checking";
    else if (p.okAt && p.failures < REMOTE_LOST_AFTER) state = "reconnecting";
    else state = "unreachable";
    // The closed-clash helper answered, not clash (`remote_helper`).
    if (state === "connected" && st && st.closed === true) state = "closed";
    const local = inst.kind === "local";
    const name = String((st && st.hostname) || inst.name || inst.url || "").slice(0, 120);
    const facts = [];
    if (st && state !== "unreachable" && state !== "closed") {
      const running = num(st.sessionsRunning);
      facts.push(`v${String(st.version ?? "?").slice(0, 32)}`);
      facts.push(`up ${remoteDuration(num(st.now) - num(st.startedAt))}`);
      facts.push(`${running} session${running === 1 ? "" : "s"} running`);
    }
    const detail = {
      connected: local ? "this clash" : "clash is running",
      closed: "clash is closed — its helper answers",
      checking: "checking…",
      reconnecting: `reconnecting… last answer ${remoteAgo(p.okAt, now)}`,
      unreachable: p.okAt
        ? `unreachable — last seen ${remoteAgo(p.okAt, now)}`
        : "unreachable — never answered",
      unpaired: "not paired — this device was unlinked there: pair it again from that clash's Settings › Remote access",
    }[state];
    return {
      key: instanceKey(inst),
      kind: local ? "local" : "remote",
      url: inst.url,
      name,
      state,
      detail,
      facts,
      needsYou: st && state !== "unreachable" ? num(st.needsYou) : null,
    };
  }

  /// The indicator every screen shows, for the instance being looked at.
  function connectionIndicator(view) {
    if (!view) return { state: "none", text: "No instance paired" };
    if (view.state === "connected")
      return { state: "connected", text: view.kind === "local" ? `${view.name} · this clash` : `Connected to ${view.name}` };
    if (view.state === "closed") return { state: "closed", text: `clash is closed on ${view.name}` };
    if (view.state === "reconnecting" || view.state === "checking")
      return { state: "reconnecting", text: `Reconnecting to ${view.name}…` };
    return { state: "lost", text: `Lost ${view.name}` };
  }

  /// The line under the top bar while the machine does not answer; empty
  /// while it does. `shownAt`: when what is on screen was last answered.
  function connectionBanner(ind, shownAt, now) {
    if (!ind || ind.state === "connected" || ind.state === "none") return "";
    const age = shownAt ? ` Showing what it said ${remoteAgo(shownAt, now)}.` : "";
    if (ind.state === "reconnecting") return `${ind.text}${age}`;
    if (ind.state === "closed") return `${ind.text}.`;
    return `${ind.text} — is it awake and on the network?${age} Retrying…`;
  }

  // ── A session, from the phone (remote.actions) ──────────────────────

  /// The next session blocked on a prompt, after `currentId` in the list's
  /// order (wrapping), so answering several needs no trip back to the list.
  /// `more`: how many others wait besides it.
  function nextNeedingYou(sessions, currentId) {
    const list = Array.isArray(sessions) ? sessions : [];
    const at = list.findIndex((s) => s && s.id === currentId);
    const order = at < 0 ? list : [...list.slice(at + 1), ...list.slice(0, at)];
    const waiting = order.filter((s) => s && s.id !== currentId && s.is_running && s.status === "Prompting" && !s.wild_pid);
    return waiting.length ? { id: waiting[0].id, more: waiting.length - 1 } : null;
  }

  /// How long a tap that needs a second one stays armed.
  const ARM_MS = 3000;

  /// The key bar under the screen. `confirm`: the key answers or interrupts
  /// something (Enter accepts, Esc rejects, ⌃C stops), so it takes a second
  /// tap; moving the selection does not.
  const KEY_BAR = [
    { key: "up", label: "↑", confirm: false },
    { key: "down", label: "↓", confirm: false },
    { key: "shift-tab", label: "⇧⇥", confirm: false },
    { key: "enter", label: "⏎ Enter", confirm: true },
    { key: "esc", label: "Esc", confirm: true },
    { key: "ctrl-c", label: "⌃C", confirm: true },
  ];

  /// The key bar of a session. With typing allowed (`remote.control`) the
  /// device drives the terminal: every key goes at once, and the bar carries
  /// the keys a message cannot type (the composer sends text, then Enter).
  /// Without it, the named keys only, and the ones that answer or interrupt
  /// take a second tap.
  function keyBar(control) {
    if (!control) return KEY_BAR;
    return [
      { key: "esc", label: "Esc" },
      { key: "up", label: "↑" },
      { key: "down", label: "↓" },
      { key: "enter", label: "⏎" },
      { key: "tab", label: "⇥" },
      { key: "shift-tab", label: "⇧⇥" },
      { key: "left", label: "←" },
      { key: "right", label: "→" },
      { key: "backspace", label: "⌫" },
      { key: "ctrl-c", label: "⌃C" },
      { key: "ctrl-d", label: "⌃D" },
      { key: "ctrl-l", label: "⌃L" },
    ].map((k) => ({ ...k, confirm: false }));
  }

  /// One big button per option of the prompt on screen; every one answers,
  /// so every one takes a second tap.
  function choiceButtons(prompt) {
    if (!prompt || !Array.isArray(prompt.choices)) return [];
    return prompt.choices
      .filter((c) => /^[1-9]$/.test(c.key) && c.label)
      // Options without numbers (`walk`) are no key of the terminal's: the
      // desktop moves the cursor to the one this prompt showed.
      .map((c) => ({ key: c.key, label: `${c.key} · ${c.label}`, confirm: true, ...(prompt.walk ? { shown: prompt } : {}) }));
  }

  /// A tap on a button: `send` when it goes now, `arm` when it waits for a
  /// second tap. `armed` is `{ id, at }` of the button armed last, if any.
  function tapButton(button, armed, id, now) {
    if (!button.confirm) return { do: "send", armed: null };
    if (armed && armed.id === id && now - armed.at < ARM_MS) return { do: "send", armed: null };
    return { do: "arm", armed: { id, at: now } };
  }

  // Live typing on the screen (remote.js `wireLiveTyping`): the bytes a key
  // or an input event stands for. Text arrives through `beforeinput`, so
  // the keyboard's autocorrect and suggestions find no word to rewrite.
  const LIVE_KEYS = {
    Enter: "\r",
    Escape: "\x1b",
    Tab: "\t",
    ArrowUp: "\x1b[A",
    ArrowDown: "\x1b[B",
    ArrowRight: "\x1b[C",
    ArrowLeft: "\x1b[D",
    Home: "\x1b[H",
    End: "\x1b[F",
    PageUp: "\x1b[5~",
    PageDown: "\x1b[6~",
  };

  /// A keydown on the live screen: the bytes it types, or null when it is
  /// text (left to `liveInput`) or nothing a terminal knows. Backspace is
  /// `liveInput`'s too: a soft keyboard may send no key for it.
  function liveKey(e) {
    if (!e || e.isComposing || e.metaKey) return null;
    if (e.ctrlKey && !e.altKey && typeof e.key === "string" && /^[a-z]$/i.test(e.key)) {
      return String.fromCharCode(e.key.toLowerCase().charCodeAt(0) - 96);
    }
    if (e.key === "Tab" && e.shiftKey) return "\x1b[Z";
    if (e.key === "Delete") return "\x1b[3~";
    return LIVE_KEYS[e.key] || null;
  }

  /// A `beforeinput` on the live screen: the bytes it types, or null. A
  /// paste goes as one bracketed paste, so its newlines do not submit, and
  /// cannot end that paste early.
  function liveInput(inputType, data) {
    const text = typeof data === "string" ? data : "";
    switch (inputType) {
      case "insertText":
      case "insertReplacementText":
        return text || null;
      case "insertFromPaste":
      case "insertFromDrop":
        return text ? `\x1b[200~${text.split("\x1b[201~").join("")}\x1b[201~` : null;
      case "insertLineBreak":
      case "insertParagraph":
        return "\r";
      case "deleteContentBackward":
        return "\x7f";
      case "deleteWordBackward":
        return "\x17";
      case "deleteSoftLineBackward":
      case "deleteHardLineBackward":
        return "\x15";
      case "deleteContentForward":
        return "\x1b[3~";
      default:
        return null;
    }
  }

  /// `text` in pieces `/input` takes (16 KB a call), never splitting a
  /// character: at most 5000 UTF-16 units, so at most 15 000 bytes.
  function liveChunks(text, max = 5000) {
    const out = [];
    let cur = "";
    for (const ch of Array.from(text || "")) {
      if (cur.length + ch.length > max) {
        out.push(cur);
        cur = "";
      }
      cur += ch;
    }
    if (cur) out.push(cur);
    return out;
  }

  /// What the message box keeps once `sent` has gone: what was typed after
  /// it meanwhile, or everything when the box was edited since.
  function leftToSend(box, sent) {
    return box.startsWith(sent) ? box.slice(sent.length) : box;
  }

  /// What a row of dock buttons (keys, or a prompt's choices) looks like.
  /// The phone rebuilds a row only when this changes: a screen update every
  /// 150 ms would otherwise replace the button under a finger mid-tap, and
  /// the tap lands on nothing. `state` is everything else a button shows or
  /// sends (typing mode, the follow-up's state, the armed button, the question).
  function dockSignature(buttons, state = {}) {
    return JSON.stringify([(buttons || []).map((b) => [b.key, b.label, !!b.confirm]), state]);
  }

  /// What the session view says when an action call fails.
  function actionError(status) {
    if (status === 401) return "This device was unlinked from that clash — pair it again from its Settings › Remote access.";
    if (status === 403) return "Actions are off on that clash: turn on Settings › Remote access › Allow actions.";
    if (status === 404) return "That session is gone.";
    if (status === 502) return "That session isn't running on its clash (stashed or exited).";
    if (status === 429) return "Too many live screens open on that clash — retrying.";
    return status ? `Failed (HTTP ${status}).` : "No answer.";
  }

  /// The rows worth showing: the last `max`, without the trailing blank ones
  /// a terminal keeps below the prompt.
  function screenTail(lines, max = 40) {
    const out = Array.isArray(lines) ? lines.slice() : [];
    while (out.length && !out[out.length - 1].trim()) out.pop();
    return out.slice(-max);
  }

  // ── The desktop's look, on the phone ────────────────────────────────

  /// The CSS custom properties of a pushed look (`set_remote_appearance`),
  /// as [name, value] pairs. Only `--token` names and plain values pass: the
  /// look comes from another machine. The cap is also checked against every
  /// theme's backdrop (app_source.test.js).
  const LOOK_VAR_MAX = 2500;
  function lookVars(look) {
    const vars = (look && look.vars) || {};
    return Object.entries(vars).filter(
      ([k, v]) => /^--[a-z0-9-]+$/.test(k) && typeof v === "string" && v.length < LOOK_VAR_MAX && !/[;{}]/.test(v)
    );
  }

  // The session terminal's size on a phone: fitted to the columns in use,
  // pinched from there (docs/remote.md → Answering a session from your phone).
  const TERM_FIT_MIN_PX = 7.5; // a fit never draws smaller glyphs than this…
  const TERM_FIT_MAX = 1.6; // …nor blows a narrow screen up past this
  const TERM_MIN_PX = 4; // a pinch out stops here, whole grid or not
  const TERM_MAX = 3;

  /// The columns a screen uses: up to its rightmost character that is not a
  /// space or a line/box drawing (Claude Code rules its prompt box across the
  /// whole width), plus one. At least `min` (or every column, if fewer).
  function usedColumns(lines, cols, min = 40) {
    let used = 0;
    for (const line of lines || []) {
      const s = String(line).replace(/[\s\u2500-\u259f]+$/u, "");
      used = Math.max(used, Array.from(s).length);
    }
    return Math.min(cols, Math.max(Math.min(min, cols), used + 1));
  }

  /// A pinch's range: from the whole grid in the box (never below
  /// TERM_MIN_PX glyphs) to TERM_MAX times the desktop's size.
  function zoomBounds({ boxWidth, fullWidth, fontSize }) {
    const fs = fontSize > 0 ? fontSize : 13;
    const all = boxWidth > 0 && fullWidth > 0 ? boxWidth / fullWidth : 1;
    return { min: Math.max(TERM_MIN_PX / fs, Math.min(1, all)), max: TERM_MAX };
  }

  /// The terminal's scale (1 = the desktop's size). `zoom` null fits the used
  /// width to the box, kept readable; a number is a pinch, kept in bounds.
  /// Wider than the box scrolls sideways.
  function termScale({ boxWidth, fullWidth, usedWidth, fontSize, zoom }) {
    if (!(boxWidth > 0) || !(fullWidth > 0)) return 1;
    const fs = fontSize > 0 ? fontSize : 13;
    if (typeof zoom === "number" && zoom > 0) {
      const b = zoomBounds({ boxWidth, fullWidth, fontSize: fs });
      return Math.min(b.max, Math.max(b.min, zoom));
    }
    const fit = boxWidth / Math.max(1, Math.min(fullWidth, usedWidth > 0 ? usedWidth : fullWidth));
    return Math.min(TERM_FIT_MAX, Math.max(TERM_FIT_MIN_PX / fs, fit));
  }

  // ── The scrollback above the screen (docs/remote.md → Its screen, live) ──

  const HISTORY_PAGE = 500;
  /// The most rows a machine keeps above a screen (`daemon::history`).
  const HISTORY_MAX_ROWS = 10000;
  /// How often the scrollback follows a screen that keeps moving.
  const HISTORY_EVERY_MS = 2000;

  /// A `GET …/history` answer, bounded: xterm allocates every row it is given.
  function historyView(body) {
    const count = (v) => (Number.isInteger(v) && v > 0 ? Math.min(v, HISTORY_MAX_ROWS) : 0);
    const ansi = body && typeof body.ansi === "string" ? body.ansi : "";
    const rows = ansi ? count(body.rows) : 0;
    return { ansi, rows, total: Math.max(rows, count(body && body.total)), cols: termSize({ cols: body && body.cols }).cols };
  }

  /// What to ask for next, as `{ rows, inMs }`, or null. `h` is what the page
  /// holds (`{ want, rows, total, at, stale, busy, gone }`, null before the
  /// first answer): the first page; twice as many rows once the view nears
  /// the top of what is loaded and more exists; the same again when the
  /// screen moved on, at most every HISTORY_EVERY_MS, while the view is
  /// within a screen of the latest line — the rows scrolled off meanwhile
  /// land there, and a reader further up would see them push the text away.
  function historyAsk(h, { now, nearLatest, nearTop }) {
    if (!h) return { rows: HISTORY_PAGE, inMs: 0 };
    if (h.busy || h.gone) return null;
    if (nearTop && h.total > h.rows) return { rows: Math.min(HISTORY_MAX_ROWS, Math.max(HISTORY_PAGE, h.want * 2)), inMs: 0 };
    if (h.stale && nearLatest) return { rows: h.want, inMs: Math.max(0, h.at + HISTORY_EVERY_MS - now) };
    return null;
  }

  // ── Starting a team (docs/remote.md) ────────────────────────────────
  // This reads what another machine answered: untrusted, so
  // every field is coerced and capped before the page builds a node from it.

  const text = (v, max) => (typeof v === "string" ? v.slice(0, max) : "");

  /// The team presets a machine offers (`GET /api/teams`).
  function teamCards(body) {
    const list = body && Array.isArray(body.presets) ? body.presets : [];
    return {
      enabled: !!(body && body.enabled),
      presets: list
        .filter((p) => p && typeof p.id === "string" && /^[A-Za-z0-9._-]{1,100}$/.test(p.id))
        .slice(0, 50)
        .map((p) => ({
          id: p.id,
          name: text(p.name, 120) || p.id,
          about: text(p.about, 600),
          project: text(p.project, 1024),
          roles: (Array.isArray(p.roles) ? p.roles : []).map((r) => text(r, 80)).filter(Boolean).slice(0, 10),
          prompts: (Array.isArray(p.prompts) ? p.prompts : [])
            .filter((q) => q && typeof q.id === "string" && q.id)
            .slice(0, 12)
            .map((q) => ({ id: text(q.id, 100), label: text(q.label, 80) || text(q.id, 100), text: text(q.text, 8000) })),
        })),
    };
  }

  /// What a team costs, in the desktop dialog's words.
  function teamCostLine(n) {
    const mates = Math.max(0, Math.floor(Number(n) || 0));
    return `${mates} teammate${mates === 1 ? "" : "s"} and the lead: each is a full agent session, so this costs about ${mates + 1}× one session.`;
  }

  /// The body of `POST /api/teams/{id}/start`. The prompt's text is sent only
  /// when it was edited: unedited, the machine uses its own copy.
  function teamStartBody(preset, { promptId, text: typed, cwd } = {}) {
    const body = {};
    const prompt = ((preset && preset.prompts) || []).find((q) => q.id === promptId);
    if (prompt) body.promptId = prompt.id;
    const said = String(typed || "").trim();
    if (said && (!prompt || said !== prompt.text.trim())) body.text = said;
    const dir = String(cwd || "").trim();
    if (dir) body.cwd = dir;
    return body;
  }


  // ── A session's two faces on a device (docs/remote.md → Conversation) ──

  const REMOTE_FACE_KEY = "clash-remote-face";

  /// What a session's screen shows on this device: its conversation unless
  /// the device chose the terminal. `stored` is what the device kept. A
  /// session clash does not own, or a machine with actions off, has no
  /// conversation routes to read.
  function remoteFace(stored, { actions, wild } = {}) {
    if (!actions || wild) return "term";
    return stored === "term" ? "term" : "conv";
  }

  const convQuery = (pairs) => {
    const q = pairs.filter(([, v]) => v !== null && v !== undefined && v !== "").map(([k, v]) => `${k}=${encodeURIComponent(v)}`);
    return q.length ? `?${q.join("&")}` : "";
  };

  /// The Conversation view's backend commands as a machine's session routes:
  /// `{ path, body }` (no body is a GET), or `{ value }` for a command a
  /// device has no route for and what it answers instead.
  const CONV_ROUTES = {
    get_session_turns: (a) => ({ path: `turns${convQuery([["count", a.count], ["stamp", a.stamp], ["agent", a.agentId], ["wait", a.waitMs]])}` }),
    get_session_image: (a) => ({ path: `image${convQuery([["image", a.image], ["agent", a.agentId]])}` }),
    conversation_send: (a) => ({ path: "say", body: { text: a.text, when: a.when || "auto" } }),
    conversation_key: (a) => ({ path: "conv-key", body: a.shown ? { key: a.key, shown: a.shown } : { key: a.key } }),
    conversation_mode: (a) => ({ path: "conv-mode", body: { mode: a.mode } }),
    conversation_dialog: (a) => ({ path: "conv-dialog", body: a.shown ? { op: a.op, shown: a.shown } : { op: a.op } }),
    conversation_commands: () => ({ path: "commands" }),
    edit_saved_prompt: (a) => ({ path: "prompts", body: { was: a.was, prompt: a.prompt } }),
    conversation_models: () => ({ path: "models" }),
    conversation_screen: (a) => ({ path: `question${convQuery([["after", a.after], ["wait", a.waitSecs], ["above", a.above ? 1 : null]])}` }),
    resume_after_limit: () => ({ path: "resume-later", body: {} }),
    cancel_queued_prompt: (a) => ({ path: "queued/cancel", body: { index: a.index } }),
    get_subagent_cards: () => ({ path: "subagents" }),
    explorer_find: () => ({ value: { matches: [], capped: false } }),
  };
  function convRequest(cmd, args) {
    const route = CONV_ROUTES[cmd];
    return route ? route(args || {}) : null;
  }

  /// Where the page sits with the phone keyboard up: `{ top, height, bottom }`
  /// in layout pixels, or null with it down. `vv` is `window.visualViewport`,
  /// `full` the height without a keyboard, `typing` whether a field has the
  /// focus: iOS can report a stale, shorter viewport with the keyboard down.
  /// A zoom shrinks `vv` too, so its height is read back at scale 1, and the
  /// zoomed page stays at the top for the finger to pan over.
  const KEYBOARD_MIN = 120;
  const visibleHeight = (vv) => vv.height * (vv.scale || 1);
  function keyboardFrame(vv, full, typing) {
    const height = visibleHeight(vv);
    if (!typing || full - height <= KEYBOARD_MIN) return null;
    const zoomed = (vv.scale || 1) >= 1.01;
    const top = zoomed ? 0 : Math.round(vv.offsetTop);
    return { top, height: Math.round(height), bottom: top + Math.round(height) };
  }

  /// Whether a finger moving by `dy` (down is above 0) scrolls one of
  /// `boxes`, the scrollable boxes under it: `{ top, height, full }`, their
  /// scrollTop, clientHeight and scrollHeight. When none can move, iOS slides
  /// the whole page instead, its header out of the screen.
  function scrollsInside(boxes, dy) {
    return (boxes || []).some((b) => (dy > 0 ? b.top > 0 : b.top + b.height < b.full - 1));
  }

  // A bottom sheet dragged down: past a third of its height, or flicked, it
  // closes; otherwise it springs back.
  const SHEET_FLICK = 0.5; // px per ms
  function sheetDragCloses(dy, ms, height) {
    if (dy <= 0) return false;
    if (dy >= Math.min(140, height / 3)) return true;
    return dy >= 24 && dy / Math.max(1, ms) >= SHEET_FLICK;
  }

  /// The desktop workspace a session started here is filed in: the one picked
  /// in the session list (`pick`; null: the desktop's active one), by name;
  /// null with "All" picked or no workspaces.
  function pickedWorkspace(workspaces, pick) {
    const list = (workspaces && Array.isArray(workspaces.list) && workspaces.list) || [];
    const at = pick == null ? Number(workspaces && workspaces.active) || 0 : pick;
    const w = at >= 0 ? list[at] : null;
    const name = w && typeof w.name === "string" ? w.name.trim() : "";
    return name ? name.slice(0, 200) : null;
  }

  /// What a typed folder path starts from: `dir`, ready for the next name.
  function folderPrefix(dir) {
    const at = String(dir || "").trim().replace(/\/+$/, "");
    return at ? `${at}/` : "";
  }

  /// The workspace a new session in `cwd` goes to: the one that owns most of
  /// the sessions already there (its index in `workspaces.list`), else null.
  function folderWorkspace(workspaces, sessions, cwd) {
    const list = (workspaces && Array.isArray(workspaces.list) && workspaces.list) || [];
    const trim = (d) => String(d || "").trim().replace(/\/+$/, "");
    const dir = trim(cwd);
    if (!dir || list.length < 2) return null;
    const here = new Set((sessions || []).filter((s) => trim(s.cwd || s.project_path) === dir).map((s) => s.id));
    let best = null;
    let most = 0;
    list.forEach((w, i) => {
      const n = (w.sessions || []).filter((id) => here.has(id)).length;
      if (n > most) [best, most] = [i, n];
    });
    return best;
  }

  /// What the agent can do, as this device may use it: writing into a turn
  /// in progress is free typing, so without it a message only ever queues.
  function deviceCaps(caps, control) {
    if (!caps || control) return caps || null;
    return { ...caps, interject: false, interjectVia: null };
  }

  const api = {
    remoteInsights,
    remoteSuggestions,
    REMOTE_FACE_KEY,
    remoteFace,
    scrollsInside,
    CONV_ROUTES,
    convRequest,
    deviceCaps,
    pickedWorkspace,
    folderPrefix,
    folderWorkspace,
    teamCards,
    teamCostLine,
    teamStartBody,
    lookVars,
    LOOK_VAR_MAX,
    usedColumns,
    termScale,
    ARM_MS,
    KEY_BAR,
    choiceButtons,
    keyBar,
    dockSignature,
    tapButton,
    liveKey,
    liveInput,
    liveChunks,
    actionError,
    screenTail,
    REMOTE_POLL_MS,
    REMOTE_LOST_AFTER,
    REMOTE_STORAGE_KEY,
    termSize,
    screenFrame,
    HISTORY_PAGE,
    historyView,
    historyAsk,
    reachOf,
    parseOrigin,
    pairCode,
    showCode,
    localInstance,
    instanceKey,
    addInstance,
    removeInstance,
    orderInstances,
    loadInstances,
    saveInstances,
    emptyPoll,
    recordPoll,
    pageStale,
    instanceView,
    connectionIndicator,
    connectionBanner,
    nextNeedingYou,
    remoteAgo,
    remoteDuration,
    pushView,
    startOffer,
    keyBytes,
    openFromHash,
    APP_TABS,
    tabFromHash,
    appView,
    sheetDragCloses,
    leftToSend,
    keyboardFrame,
    visibleHeight,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
