// The stream: the phone's home — what happened since you looked, as cards you
// answer in place. The pure half: which cards, in what order, with which
// actions. It reads the inbox's rows (attention.js), the briefing's sentences
// (briefing.js) and the workflow decisions (wf-decisions.js).
(function () {
  "use strict";
  const node = typeof module !== "undefined" && module.exports;
  const att = () => (node ? require("./attention.js") : window);
  const brief = () => (node ? require("./briefing.js") : window);
  const dec = () => (node ? require("./wf-decisions.js") : window);
  const words = () => (node ? require("./status-info.js") : window);

  const MAX_CARDS = 8; // cards before "and N more", which opens the list

  const nameOf = (s) => s.name || s.summary || String(s.id || "").slice(0, 8);

  /// Their move: every session an agent is on (`moveOf`), with its tone and
  /// what it is doing in a word, the one at it longest first. Outside
  /// processes are nobody's move here.
  function theirMove(sessions, now = Date.now()) {
    const w = words();
    return sessions
      .filter((s) => s.is_running && s.source !== "Wild" && w.moveOf(s, now) === "them")
      .map((s) => {
        const line = w.sessionLine(s, now);
        return { id: s.id, name: nameOf(s), tone: line.tone, doing: line.say, since: w.stampOf(s.last_modified) };
      })
      .sort((a, b) => (a.since || Infinity) - (b.since || Infinity) || a.name.localeCompare(b.name));
  }

  const refOf = (r) =>
    r.kind === "session"
      ? { kind: "session", id: r.sessionId }
      : r.kind === "keeper"
        ? { kind: "keeper", id: r.keeperId }
        : r.kind === "workflow"
          ? { kind: "item", key: `${r.project}/${r.slug}` }
          : r.kind === "proposal"
            ? { kind: "proposal", id: r.proposalId }
            : r.kind === "insights" && r.suggestion.page
              ? { kind: "insights" }
              : null;
  const OPEN = { label: "Open", op: { op: "open" } };

  /// A question the card can answer with one tap: numbered options only — no
  /// checkboxes, typed answers or several steps, which the conversation's
  /// question card handles.
  function simplePrompt(p) {
    return !!(p && p.choices && p.choices.length && !p.steps && !p.action && p.choices.every((c) => c.checked == null && !c.typed));
  }

  /// One card for an inbox row. `ctx`: `prompts` (session id → the question
  /// on its screen; absent while unread, null when none), `answers` (session
  /// id → its last answer), `sessions`, `workflows`, `actions` (the machine
  /// allows actions).
  function cardOf(r, ctx) {
    const B = att().BAND;
    const base = { key: r.key, title: r.title, since: r.since || 0, ref: refOf(r), why: r.reasons[0] || "" };
    const can = ctx.actions;
    if (r.kind === "session") {
      const s = ctx.sessions.find((x) => x.id === r.sessionId) || {};
      const id = r.sessionId;
      if (r.band === B.prompting) {
        const read = ctx.prompts.has(id);
        const p = ctx.prompts.get(id);
        const one = can && simplePrompt(p);
        const choices = one ? p.choices.map((c) => ({ label: c.label, detail: c.detail || "", op: { op: "key", key: c.key, shown: p } })) : [];
        return {
          ...base,
          kind: "ask",
          tone: "ask",
          sessionId: id,
          text: (p && p.question) || "is asking for your approval.",
          about: (p && p.about) || "",
          loading: can && !read,
          // A question buttons cannot answer: the host's question card, where it has one.
          rich: can && !!p && !one,
          choices,
          acts: one ? [OPEN] : [{ ...OPEN, label: "Answer it" }],
          primary: one ? choices[0] : { ...OPEN, label: "Answer it" },
        };
      }
      if (r.band === B.errored && r.limited && can && words().limitHold(s, ctx.now)) {
        const later = { label: "Continue when it resets", op: { op: "session", what: "resume-later" } };
        return { ...base, kind: "error", tone: "err", sessionId: id, text: `stopped on its usage limit until ${words().clockWords(s.limit.resetsAt, ctx.now)}.`, acts: [later, OPEN], primary: later };
      }
      if (r.band === B.errored) {
        if (r.limited || !can) return { ...base, kind: "open", tone: "err", sessionId: id, text: r.limited ? "stopped on its usage limit." : "errored.", acts: [OPEN], primary: OPEN };
        const resume = s.is_running ? { label: "Reload", op: { op: "session", what: "reload" } } : { label: "Resume", op: { op: "session", what: "start" } };
        const acts = [resume];
        if (s.is_running) acts.push({ label: "Stash it", op: { op: "session", what: "stash" } });
        acts.push(OPEN);
        return { ...base, kind: "error", tone: "err", sessionId: id, text: "errored.", acts, primary: resume };
      }
      if (r.band === B.waiting) {
        const said = ctx.answers.get(id);
        return { ...base, kind: "reply", tone: "done", sessionId: id, text: "finished its turn.", quote: said || "", reply: can, acts: [OPEN], primary: OPEN };
      }
      return { ...base, kind: "open", tone: "ask", sessionId: id, text: `${base.why || "needs you"}.`, acts: [OPEN], primary: OPEN };
    }
    if (r.kind === "workflow") {
      const item = ctx.workflows.find((i) => i.project === r.project && i.slug === r.slug);
      const open = item ? dec().openDecisions(item) : [];
      const d = open[0];
      if (d && can) {
        const options = (d.options || []).map((o) => ({
          label: o.text,
          key: o.key,
          recommended: !!d.recommended && o.key === d.recommended,
          op: { op: "decide", project: r.project, slug: r.slug, id: d.id, answer: dec().optionAnswer(o) },
        }));
        const rec = options.find((o) => o.recommended);
        return {
          ...base,
          kind: "decide",
          tone: "wf",
          text: open.length > 1 ? `has ${open.length} questions for you. The first:` : "has a question for you:",
          quote: d.text,
          // The item's more pressing reason, when one outranks the decision.
          note: r.band < B.decision ? `Also: ${base.why}.` : "",
          options,
          acts: [{ label: "Let the agent decide", op: { op: "decide", project: r.project, slug: r.slug, id: d.id, answer: dec().AGENT_DECIDES } }, OPEN],
          primary: rec ? { label: rec.label, op: rec.op } : OPEN,
        };
      }
    }
    if (r.kind === "insights") {
      const g = r.suggestion;
      const op = (what) => ({ op: "insight", what, identity: r.identity });
      const go = can && g.act ? { label: g.act, op: op("act") } : null;
      const acts = can ? [{ label: "Done already", op: op("done") }, { label: "Dismiss", op: op("dismiss") }] : [];
      if (base.ref) acts.push(OPEN);
      return {
        ...base,
        kind: "suggest",
        tone: "quiet",
        text: `${g.kindLabel} suggested by Insights.`,
        quote: g.why,
        note: g.saves ? `Saves ${g.saves}.` : "",
        acts: go ? [go, ...acts] : acts,
        primary: go || (base.ref ? OPEN : null),
      };
    }
    const tone = r.kind === "keeper" ? "keeper" : r.band === B.ciFailing || r.band === B.prComments ? "pr" : r.band === B.suggestions ? "quiet" : "wf";
    return { ...base, kind: "open", tone, text: `${base.why || "needs you"}.`, acts: base.ref ? [OPEN] : [], primary: base.ref ? OPEN : null };
  }

  /// The headline: how many things are on you, by what they need.
  function headline(rows) {
    const B = att().BAND;
    const n = (f) => rows.filter(f).length;
    const stuck = n((r) => r.band <= B.errored);
    const decide = n((r) => r.band === B.decision);
    const done = n((r) => r.band === B.waiting);
    const parts = [];
    if (stuck) parts.push(`${stuck} ${stuck === 1 ? "thing is" : "things are"} stuck on you`);
    if (decide) parts.push(`${decide} ${decide === 1 ? "decision waits" : "decisions wait"}`);
    if (done) parts.push(`${done} ${done === 1 ? "session" : "sessions"} finished`);
    const rest = rows.length - stuck - decide - done;
    if (rest > 0) parts.push(`${rest} more to look at`);
    if (!parts.length) return "Nothing needs you.";
    const words = parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
    return `${words[0].toUpperCase()}${words.slice(1)}.`;
  }

  /// The stream. `rows`: attentionRows; `later`: the rows put off
  /// (attention.js snoozes, by row key); `record`: what you did this visit
  /// (`{ tone, parts }`, newest last), shown as it is. See `cardOf` for the rest.
  /// Answers `{ eyebrow, headline, mood, oldest, them, cards, more, later, record }`
  /// (`oldest`: since when the longest wait on you runs, epoch millis or 0).
  function streamView({ rows = [], sessions = [], workflows = [], since = 0, now = Date.now(), later = {}, record = [], prompts = new Map(), answers = new Map(), actions = true } = {}) {
    const { active, snoozed } = att().splitSnoozed(rows, later, now);
    const b = brief().briefingView({ rows: active, sessions, since, now });
    const ctx = { prompts, answers, sessions, workflows, actions, now };
    const cards = active.slice(0, MAX_CARDS).map((r) => cardOf(r, ctx));
    const oldest = active.reduce((m, r) => (r.since && (!m || r.since < m) ? r.since : m), 0);
    return {
      eyebrow: b.lead,
      headline: headline(active),
      mood: b.mood,
      oldest,
      them: theirMove(sessions, now),
      cards,
      more: active.length - cards.length,
      later: snoozed.map((r) => ({ key: r.key, title: r.title })),
      record,
    };
  }

  const api = { streamView, theirMove, simplePrompt, MAX_CARDS };
  if (node) module.exports = api;
  else Object.assign(window, api);
})();
