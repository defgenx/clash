// The stream's view: the Inbox told as cards you answer where they stand.
// Shared by the desktop (its Inbox tab and its empty pane) and the phone's
// Inbox. stream.js decides every card; this paints them and runs what they
// do through the host given to `create` — `StreamView.HOST` names what a
// host must give, and a test pins both pages to it.
(function () {
  "use strict";

  /// The host. `invoke(cmd, args)` runs a conversation command
  /// (`conversation_screen`, `get_session_turns`, `conversation_key`,
  /// `conversation_send`); `decide(op)` answers a workflow decision;
  /// `session(what, id)` starts, reloads or stashes a session; `open(ref,
  /// row)` opens what a card is about; `newSession(text)` starts a session
  /// with a first message; `putOff(row)` / `bringBack(key)` keep and drop a
  /// snooze; `actionsOn()`; `talkHint()` (the talk box's placeholder);
  /// `flash(text)`; `repaint()` paints again from the host's data;
  /// `refresh()` fetches it again after an action.
  const HOST = ["invoke", "decide", "session", "open", "newSession", "putOff", "bringBack", "actionsOn", "talkHint", "flash", "repaint", "refresh"];
  /// Optional: `question(sessionId, page)` — a card for a question buttons
  /// cannot answer, or null; `option(label, cls, run)` — a decision's answer
  /// button (default: one click); `buzz(ms)`; `step(sessionId)` — the step a
  /// working session is on, in words, when the host already reads it (else
  /// the view reads it through `invoke`); `insight(what, identity)` — act on
  /// (`act`), dismiss or mark done an Insights suggestion, answering whether
  /// it was decided.

  const SWIPE_PX = 90;
  const STEP_EVERY_MS = 5000; // how often a working session's step is read again

  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  function button(label, cls, onclick) {
    const b = el("button", cls, label);
    b.type = "button";
    if (onclick) b.onclick = onclick;
    return b;
  }
  const ago = (t) => (typeof window.agoWords === "function" ? window.agoWords(t) : "");

  function create(host) {
    for (const k of HOST) if (typeof host[k] !== "function") throw new Error(`StreamView host lacks ${k}`);
    const sig = (r) => window.rowSignature(r);
    // What the cards quote, read once per row state: the question on a
    // session's screen, a finished turn's answer.
    const prompts = new Map(); // session id → { sig, prompt }
    const answers = new Map(); // session id → { sig, text }
    const reading = new Set();
    // A card you answered stays gone until its row moves (the next refresh).
    const handled = new Map(); // row key → its signature when you handled it
    let record = []; // what you did this visit, newest last
    let sessionsSeen = [];
    const steps = new Map(); // session id → { stamp, text, at, reading }: their move's live step

    const note = (parts) => {
      record = [...record, { parts }].slice(-5);
    };

    function read(rows) {
      const B = window.BAND;
      for (const r of rows) {
        if (r.kind !== "session") continue;
        const want = r.band === B.prompting ? prompts : r.band === B.waiting ? answers : null;
        const id = r.sessionId;
        const s = sig(r);
        if (!want || (want.get(id) && want.get(id).sig === s) || reading.has(`${id}:${s}`)) continue;
        reading.add(`${id}:${s}`);
        const got =
          want === prompts
            ? host.invoke("conversation_screen", { sessionId: id }).then((b) => ({ sig: s, prompt: (b && b.prompt) || null }))
            : host.invoke("get_session_turns", { project: (sessionsSeen.find((x) => x.id === id) || {}).project || "", sessionId: id, count: 1 }).then((b) => {
                const turns = (b && b.turns) || [];
                return { sig: s, text: (turns.length && turns[turns.length - 1].answer) || "" };
              });
        got
          .catch(() => (want === prompts ? { sig: s, prompt: null } : { sig: s, text: "" }))
          .then((v) => {
            reading.delete(`${id}:${s}`);
            want.set(id, v);
            host.repaint();
          });
      }
    }

    /// The step a working session is on, in words; "" while unknown. Read
    /// through the host when it reads steps itself, else here, at most every
    /// `STEP_EVERY_MS` (`get_session_turns` with the last stamp answers
    /// without turns while the transcript has not moved).
    function stepOf(id) {
      if (host.step) return host.step(id) || "";
      const e = steps.get(id);
      return (e && e.text) || "";
    }
    function readSteps(them) {
      if (host.step) return;
      const now = Date.now();
      const ids = new Set(them.map((o) => o.id));
      for (const id of [...steps.keys()]) if (!ids.has(id)) steps.delete(id);
      for (const o of them) {
        const had = steps.get(o.id);
        if (had && (had.reading || now - had.at < STEP_EVERY_MS)) continue;
        const e = { ...(had || { stamp: null, text: "" }), at: now, reading: true };
        steps.set(o.id, e);
        const s = sessionsSeen.find((x) => x.id === o.id) || {};
        host
          .invoke("get_session_turns", { project: s.project || "", sessionId: o.id, count: 1, stamp: e.stamp })
          .then((t) => {
            if (!t || !Array.isArray(t.turns)) return;
            const turn = t.turns[t.turns.length - 1];
            const list = (turn && turn.steps) || [];
            e.text = window.stepLine(list[list.length - 1], !!turn && turn.end === "working");
            e.stamp = t.stamp || null;
          })
          .catch(() => {})
          .finally(() => {
            e.reading = false;
            host.repaint();
          });
      }
    }

    /// Mount a stream in `root`. `limit`: cards shown; `talk`: the talk box;
    /// `page`: names this mount to `host.question`; `more(n)`: what "and n
    /// more" does. Answers the mount, which `paint` takes.
    function mount(root, { limit = window.MAX_CARDS, talk = true, page = "stream", more = null } = {}) {
      root.classList.add("sv-root");
      // The court: your move, the net with the ball, their move.
      const court = el("div", "sv-court");
      const body = el("div", "sv-stream");
      const net = el("div", "sv-net");
      const ball = el("span", "sv-ball");
      net.append(ball);
      const them = el("aside", "sv-them");
      court.append(body, net, them);
      root.append(court);
      const m = { root, court, them, body, ball, limit, page, more, last: "", cards: [], sel: -1 };
      if (talk) {
        m.talk = talkBox();
        root.append(m.talk.box);
      }
      root.addEventListener("keydown", (e) => keys(e, m));
      return m;
    }

    /// Paint `m` from the host's data: `rows` (attentionRows), `sessions`,
    /// `workflows`, `since` (when you last looked, ms), `later` (snoozes).
    function paint(m, { rows, sessions, workflows, since = 0, later = {} }) {
      const now = Date.now();
      const all = rows.filter((r) => handled.get(r.key) !== sig(r));
      const fresh = (cache) => new Map([...cache].filter(([id, x]) => all.some((r) => r.sessionId === id && sig(r) === x.sig)).map(([id, x]) => [id, "prompt" in x ? x.prompt : x.text]));
      const v = window.streamView({ rows: all, sessions, workflows, since, now, later, record, prompts: fresh(prompts), answers: fresh(answers), actions: host.actionsOn() });
      const shown = v.cards.slice(0, m.limit);
      const more = v.more + v.cards.length - shown.length;
      sessionsSeen = sessions;
      read(all.filter((r) => !window.isSnoozed(later, r, now)).slice(0, m.limit));
      readSteps(v.them);
      if (m.talk) m.talk.sync();
      // A reply being typed is never repainted away; the next refresh paints.
      const f = document.activeElement;
      if (f && m.body.contains(f) && (f.tagName === "INPUT" || f.tagName === "TEXTAREA")) return;
      const live = v.them.map((o) => stepOf(o.id));
      const key = JSON.stringify([v, live, shown.length, Math.floor(now / 60000)]);
      if (key === m.last) return;
      m.last = key;
      // The ball: yours while a card waits, theirs while an agent works,
      // at rest when neither.
      m.court.classList.toggle("free", !shown.length && v.them.length > 0);
      m.court.classList.toggle("rest", !shown.length && !v.them.length);
      // A card arriving or leaving makes the ball pulse where it sits.
      const had = m.count;
      m.count = shown.length;
      if (had !== undefined && had !== shown.length) hit(m.ball);
      paintThem(m, v.them, live, shown.length);
      paintBody(m, v, shown, more, all);
    }

    /// Pulse the ball once, on the net.
    function hit(ball) {
      if (!ball) return;
      ball.classList.remove("hit");
      // Reading the box restarts an animation already running.
      void ball.offsetWidth;
      ball.classList.add("hit");
      ball.addEventListener("animationend", () => ball.classList.remove("hit"), { once: true });
    }

    /// Their move: each session an agent is on, what it is doing right now,
    /// and for how long.
    function paintThem(m, them, live, cards) {
      const box = m.them;
      box.replaceChildren();
      box.append(el("div", "sv-side them", "Their move"));
      box.append(el("div", "sv-them-lead", them.length ? `${them.length} working${cards ? "" : " — nothing waits on you"}.` : "No agent is working."));
      them.forEach((o, i) => {
        const b = button("", `sv-live tone-${o.tone}`, () => host.open({ kind: "session", id: o.id }, null));
        const head = el("span", "sv-live-head");
        head.append(el("span", "sv-dot"), el("b", "sv-live-name", o.name), el("span", "sv-ago", window.shortAgo ? window.shortAgo(o.since) : ""));
        const now = el("span", "sv-live-now");
        now.append(el("span", "sv-live-verb", live[i] ? `${o.doing.toLowerCase()} · ` : o.doing.toLowerCase()), document.createTextNode(live[i] || ""));
        b.append(head, now);
        b.title = `${o.name} — open it`;
        box.append(b);
      });
    }

    /// The sentence parts the briefing writes (strings and named refs).
    function words(parts) {
      const p = el("span");
      for (const part of parts) {
        if (typeof part === "string") p.append(document.createTextNode(part));
        else if (part.ref) p.append(button(part.text, "sv-name", () => host.open(part.ref, null)));
        else p.append(el("b", null, part.text));
      }
      return p;
    }

    function paintBody(m, v, shown, more, all) {
      const box = m.body;
      box.replaceChildren();
      const head = el("div", `sv-head mood-${v.mood}`);
      const side = el("div", "sv-side you", "Your move");
      if (v.oldest) side.append(el("span", "sv-oldest", `oldest waits ${window.shortAgo ? window.shortAgo(v.oldest) : ""}`));
      side.append(el("span", "sv-eyebrow", v.eyebrow));
      head.append(side, el("div", "sv-lead", v.headline));
      box.append(head);
      const selKey = m.sel >= 0 && m.cards[m.sel] ? m.cards[m.sel].c.key : null;
      m.cards = [];
      for (const c of shown) {
        const row = all.find((r) => r.key === c.key) || null;
        const entry = paintCard(m, c, row);
        m.cards.push(entry);
        box.append(entry.card);
      }
      m.sel = selKey ? m.cards.findIndex((x) => x.c.key === selKey) : -1;
      if (m.sel >= 0) m.cards[m.sel].card.classList.add("selected");
      if (more > 0 && m.more) box.append(button(`And ${more} more — see them all`, "sv-more", () => m.more(more)));
      for (const line of v.record) {
        const d = el("div", "sv-done");
        d.append(words(line.parts));
        box.append(d);
      }
      if (v.later.length) {
        const d = el("div", "sv-later");
        d.append(document.createTextNode("Marked as read: "));
        v.later.forEach((l, i) => {
          if (i) d.append(document.createTextNode(", "));
          d.append(button(l.title, "sv-name", () => {
            if (host.buzz) host.buzz(4);
            host.bringBack(l.key);
          }));
        });
        d.append(document.createTextNode(" — pick one to bring it back."));
        box.append(d);
      }
    }

    /// The "Marked as read" line lists it, so no record line.
    function putOff(row) {
      host.putOff(row);
    }

    /// Run what a card's button (or its swipe) does. Answers true when done.
    async function run(c, a, row) {
      const op = a.op;
      if (op.op === "open") {
        host.open(c.ref, row);
        return false;
      }
      try {
        if (op.op === "key") {
          await host.invoke("conversation_key", { sessionId: c.sessionId, key: op.key, shown: op.shown });
          note(["You answered ", { text: c.title, ref: c.ref }, `: “${a.label}”.`]);
        } else if (op.op === "decide") {
          await host.decide(op);
          note(["You answered ", { text: c.title, ref: c.ref }, ` ${op.id}: “${a.label}”.`]);
        } else if (op.op === "session") {
          await host.session(op.what, c.sessionId);
          const did = { start: "You resumed ", reload: "You reloaded ", stash: "You stashed " }[op.what];
          note([did, { text: c.title, ref: c.ref }, "."]);
        } else if (op.op === "say") {
          const r = await host.invoke("conversation_send", { sessionId: c.sessionId, text: op.text, when: "auto" });
          const queued = r && (r.outcome === "queued" || r.outcome === "started");
          note(["You told ", { text: c.title, ref: c.ref }, `: “${op.text}”${queued ? " — it waits for its turn." : "."}`]);
        } else if (op.op === "insight") {
          if (!host.insight || !(await host.insight(op.what, op.identity))) return false;
          const did = { act: "You acted on ", done: "You marked done ", dismiss: "You dismissed " }[op.what];
          note([did, { text: c.title, ref: c.ref }, "."]);
        }
      } catch (e) {
        host.flash(String(e).replace(/^[a-z-]+:\s*/, "") || "That did not go through.");
        return false;
      }
      if (host.buzz) host.buzz(15);
      await host.refresh();
      return true;
    }

    /// One card. A swipe right (or Enter) does its primary action, left (or z)
    /// puts it off.
    function paintCard(m, c, row) {
      const card = el("article", `sv-card tone-${c.tone}`);
      if (window.heatOf) card.style.setProperty("--heat", window.heatOf(c.since));
      const who = el("div", "sv-who");
      const opens = c.ref || (row && c.kind !== "suggest");
      who.append(el("span", "sv-dot"), opens ? button(c.title, "sv-title", () => host.open(c.ref, row)) : el("b", "sv-title", c.title), el("span", "sv-ago", ago(c.since)));
      card.append(who, el("div", "sv-msg", c.text));
      if (c.about) card.append(el("pre", "sv-cmd", c.about));
      if (c.quote) card.append(el("div", "sv-quote", c.quote));
      if (c.loading) card.append(el("div", "sv-msg dim", "Reading the question…"));
      if (c.note) card.append(el("div", "sv-msg dim", c.note));
      const q = c.rich && host.question ? host.question(c.sessionId, m.page) : null;
      if (q) card.append(q);
      const later = () => {
        if (!row) return;
        card.classList.add("gone-left");
        setTimeout(() => putOff(row), 200);
      };
      const act = async (a, b) => {
        if (b) b.disabled = true;
        card.classList.add("gone-right");
        if (await run(c, a, row)) {
          if (row) handled.set(row.key, sig(row));
          host.repaint();
        } else {
          card.classList.remove("gone-right");
          if (b) b.disabled = false;
        }
      };
      const keyed = []; // what 1–9 answer, in order
      // A prompt's choices and a decision's options read alike: one row
      // each, with the key that answers it.
      const answers = (list, make) => {
        if (!list || !list.length) return;
        const opts = el("div", "sv-opts");
        for (const o of list) {
          const b = make(o, () => act(o, b));
          if (keyed.length < 9) b.prepend(el("span", "sv-key", String(keyed.length + 1)));
          keyed.push(() => act(o, b));
          opts.append(b);
        }
        card.append(opts);
      };
      answers(c.choices, (ch, go) => {
        const b = button(ch.label, "sv-opt", go);
        if (ch.detail) b.title = ch.detail;
        return b;
      });
      answers(c.options, (o, go) => {
        const cls = `sv-opt${o.recommended ? " rec" : ""}`;
        return host.option ? host.option(o.label, cls, go) : button(o.label, cls, go);
      });
      // The reply and the buttons sit at the card's foot, whatever is above.
      const foot = el("div", "sv-foot");
      let reply = null;
      if (c.reply) {
        const form = el("form", "sv-reply");
        reply = el("input");
        reply.type = "text";
        reply.enterKeyHint = "send";
        reply.placeholder = `Reply to ${c.title}…`;
        const send = button("↑", "sv-send", null);
        send.type = "submit";
        send.setAttribute("aria-label", "Send");
        form.append(reply, send);
        form.onsubmit = (e) => {
          e.preventDefault();
          const text = reply.value.trim();
          if (text) act({ label: text, op: { op: "say", text } }, send);
        };
        reply.addEventListener("keydown", (e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            reply.blur();
            card.focus();
          }
        });
        foot.append(form);
      }
      const acts = el("div", "sv-acts");
      for (const a of c.acts) acts.append(button(a.label, a.op.op === "open" ? "sv-btn" : "sv-btn strong", (e) => act(a, e.currentTarget)));
      // Read, nothing more to do: the same put-off as a swipe left, for a
      // pointer that cannot swipe.
      if (row) {
        const done = button("Mark as read", "sv-btn sv-read", later);
        done.title = "Nothing more to do (z)";
        acts.append(done);
      }
      if (acts.children.length) foot.append(acts);
      if (foot.children.length) card.append(foot);
      if (row) {
        const short = (t) => (t.length > 18 ? `${t.slice(0, 17).trimEnd()}…` : t);
        const right = el("div", "sv-hint right", c.primary ? `${short(c.primary.label)} →` : "");
        const left = el("div", "sv-hint left", "← Later");
        right.setAttribute("aria-hidden", "true");
        left.setAttribute("aria-hidden", "true");
        card.append(right, left);
        swipe(card, { right: c.primary ? () => act(c.primary) : null, left: later, hints: [right, left] });
      }
      card.tabIndex = -1;
      return { card, c, row, primary: c.primary ? () => act(c.primary) : null, keyed, later, reply };
    }

    /// Keys, while a stream has focus: ↓/↑ or j/k pick a card, Enter does its
    /// primary action, 1–9 its nth answer, r reply, z put it off, t talk.
    function keys(e, m) {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const t = e.target;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
      const cur = m.cards[m.sel];
      const move = { ArrowDown: 1, j: 1, ArrowUp: -1, k: -1 }[e.key];
      if (move) {
        if (!m.cards.length) return;
        if (cur) cur.card.classList.remove("selected");
        m.sel = Math.max(0, Math.min(m.cards.length - 1, m.sel < 0 ? 0 : m.sel + move));
        const next = m.cards[m.sel];
        next.card.classList.add("selected");
        next.card.focus({ preventScroll: true });
        next.card.scrollIntoView({ block: "nearest" });
      } else if (e.key === "Enter" && cur) {
        if (cur.primary) cur.primary();
        else host.open(cur.c.ref, cur.row);
      } else if (keyDigit(e) >= "1" && cur && cur.keyed[Number(keyDigit(e)) - 1]) {
        cur.keyed[Number(keyDigit(e)) - 1]();
      } else if (e.key === "r" && cur && cur.reply) {
        cur.reply.focus();
      } else if ((e.key === "z" || e.key === "l") && cur) {
        cur.later();
      } else if (e.key === "t" && m.talk) {
        m.talk.input.focus();
      } else {
        return;
      }
      e.preventDefault();
      e.stopPropagation();
    }

    /// Horizontal swipe on a card: past SWIPE_PX it commits; a vertical move
    /// scrolls the stream instead.
    function swipe(card, { right, left, hints }) {
      let x0 = null;
      let y0 = 0;
      let dx = 0;
      let dragging = false;
      const reset = () => {
        card.classList.remove("dragging");
        card.style.transform = "";
        for (const h of hints) h.style.opacity = "";
      };
      card.addEventListener("pointerdown", (e) => {
        if (e.button > 0 || e.target.closest("button, input, textarea, a, pre, .conv-question")) return;
        x0 = e.clientX;
        y0 = e.clientY;
        dx = 0;
        dragging = false;
      });
      card.addEventListener("pointermove", (e) => {
        if (x0 == null) return;
        dx = e.clientX - x0;
        if (!dragging) {
          if (Math.abs(e.clientY - y0) > 12 && Math.abs(e.clientY - y0) > Math.abs(dx)) {
            x0 = null;
            return;
          }
          if (Math.abs(dx) < 10) return;
          dragging = true;
          card.classList.add("dragging");
          // A mouse drag starts a text selection before it reads as a swipe.
          window.getSelection().removeAllRanges();
          card.setPointerCapture(e.pointerId);
        }
        if (dx > 0 && !right) dx = Math.min(dx, 24);
        card.style.transform = `translateX(${dx}px) rotate(${dx / 50}deg)`;
        hints[0].style.opacity = String(Math.max(0, Math.min(1, dx / SWIPE_PX)));
        hints[1].style.opacity = String(Math.max(0, Math.min(1, -dx / SWIPE_PX)));
      });
      const end = () => {
        if (x0 == null) return;
        x0 = null;
        const was = dragging ? dx : 0;
        dragging = false;
        reset();
        if (was > SWIPE_PX && right) right();
        else if (was < -SWIPE_PX) left();
      };
      card.addEventListener("pointerup", end);
      card.addEventListener("pointercancel", () => {
        x0 = null;
        dragging = false;
        reset();
      });
    }

    /// The one box at the bottom: what you type starts a new session, as
    /// its first message.
    function talkBox() {
      const box = el("form", "sv-talk");
      const line = el("div", "sv-talk-row");
      const input = el("input");
      input.type = "text";
      input.enterKeyHint = "send";
      input.autocomplete = "off";
      input.spellcheck = true;
      const send = button("↑", "sv-send", null);
      send.type = "submit";
      send.setAttribute("aria-label", "Start a new session");
      line.append(input, send);
      box.append(line);
      const sync = () => {
        input.placeholder = host.talkHint();
      };
      input.addEventListener("keydown", (e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          input.blur();
        }
      });
      box.onsubmit = (e) => {
        e.preventDefault();
        const text = input.value.trim();
        if (!text) return;
        if (!host.actionsOn()) {
          host.flash("Actions are off on that machine: turn on Settings › Remote access › Allow actions.");
          return;
        }
        input.value = "";
        host.newSession(text);
      };
      sync();
      return { box, sync, input };
    }

    return { mount, paint };
  }

  window.StreamView = { create, HOST };
})();
