// The briefing: what happened while you were away, told as a few sentences
// instead of a list — the pure half. It reads the inbox's rows (attention.js)
// and the sessions still working, measured from your last visit.
(function () {
  "use strict";
  const att = () => (typeof module !== "undefined" && module.exports ? require("./attention.js") : window);

  const MAX_NOW = 3; // sentences about things blocked on you, before "and N more"
  const MAX_NAMES = 3; // names in one sentence, before "and N others"

  /// "4 min", "2 h 10 min", "3 days".
  function awayWords(ms) {
    const min = Math.max(0, Math.round(ms / 60000));
    if (min < 1) return "a moment";
    if (min < 60) return `${min} min`;
    const h = Math.floor(min / 60);
    if (h < 24) return min % 60 ? `${h} h ${min % 60} min` : `${h} h`;
    const d = Math.round(h / 24);
    return `${d} day${d === 1 ? "" : "s"}`;
  }

  const refOf = (r) =>
    r.kind === "session"
      ? { kind: "session", id: r.sessionId }
      : r.kind === "keeper"
        ? { kind: "keeper", id: r.keeperId }
        : r.kind === "workflow"
          ? { kind: "item", key: `${r.project}/${r.slug}` }
          : null;
  const named = (r) => ({ text: r.title, ref: refOf(r) });

  /// `items` as words joined by commas and "and", capped at MAX_NAMES.
  function list(items) {
    const shown = items.slice(0, MAX_NAMES);
    const rest = items.length - shown.length;
    const out = [];
    shown.forEach((it, i) => {
      if (i > 0) out.push(i === shown.length - 1 && !rest ? " and " : ", ");
      out.push(it);
    });
    if (rest) out.push(` and ${rest} other${rest === 1 ? "" : "s"}`);
    return out;
  }

  /// One sentence about a row blocked on you. Its name opens it; an action is
  /// added only where it says what to do there.
  function blockedLine(r, B) {
    const who = named(r);
    if (r.kind === "session" && r.band === B.prompting) return { tone: "now", parts: [who, " is asking for your approval."], act: { label: "Answer", ref: who.ref } };
    if (r.kind === "session" && r.limited) return { tone: "now", parts: [who, " stopped on its usage limit."] };
    if (r.kind === "session") return { tone: "now", parts: [who, " errored."] };
    if (r.kind === "keeper") return { tone: "now", parts: [who, ` needs you: ${r.reasons[0] || "a result is waiting"}.`] };
    return { tone: "now", parts: [who, `: ${r.reasons[0]}.`] };
  }

  /// The briefing. `rows`: attentionRows; `sessions`: the machine's sessions;
  /// `since`: when you last looked (ms; 0 when never); `now`: ms.
  /// Answers `{ lead, mood, lines }`; a line is `{ tone, parts, act? }`, a part
  /// a string or `{ text, ref }` (`ref`: `{ kind: session|item|keeper, … }`).
  function briefingView({ rows = [], sessions = [], since = 0, now = Date.now() } = {}) {
    const B = att().BAND;
    const away = since > 0 ? now - since : 0;
    const lead = !since ? "Where things stand" : away < 15 * 60000 ? `Since you looked, ${awayWords(away)} ago` : `While you were away · ${awayWords(away)}`;
    const lines = [];

    const blocked = rows.filter((r) => r.band <= B.errored || (r.kind === "keeper" && r.band <= B.decision));
    blocked.slice(0, MAX_NOW).forEach((r) => lines.push(blockedLine(r, B)));
    if (blocked.length > MAX_NOW) lines.push({ tone: "now", parts: [`And ${blocked.length - MAX_NOW} more ${blocked.length - MAX_NOW === 1 ? "needs" : "need"} you — they are in the list below.`] });

    const decisions = rows.filter((r) => r.kind === "workflow" && r.band === B.decision);
    if (decisions.length === 1) {
      const d = decisions[0];
      lines.push({ tone: "decide", parts: [named(d), ` is waiting on your decision: ${d.reasons[0]}.`], act: { label: "Decide", ref: refOf(d) } });
    } else if (decisions.length > 1) lines.push({ tone: "decide", parts: [...list(decisions.map(named)), " are waiting on your decision."] });

    const prs = rows.filter((r) => r.kind === "workflow" && (r.band === B.ciFailing || r.band === B.prComments));
    for (const r of prs.slice(0, 2)) lines.push({ tone: "pr", parts: [named(r), `: ${r.reasons[0]}.`] });

    // Finished turns: those since your last visit are news; older ones are a count.
    const done = rows.filter((r) => r.kind === "session" && r.band === B.waiting);
    const fresh = since ? done.filter((r) => r.since >= since) : done;
    const stale = done.length - fresh.length;
    if (fresh.length) {
      const names = list(fresh.map(named));
      const parts = !since
        ? [...names, fresh.length === 1 ? " is waiting for your next message." : " are waiting for your next message."]
        : fresh.length === 1
          ? [...names, " finished."]
          : [`${fresh.length} sessions finished: `, ...names, "."];
      lines.push({ tone: "done", parts });
    }
    if (stale) lines.push({ tone: "quiet", parts: [`${stale} older finished turn${stale === 1 ? " waits" : "s wait"} in the list below.`] });

    const working = sessions.filter((s) => s.is_running && (s.status === "Thinking" || s.status === "Running" || s.status === "Starting"));
    if (working.length) {
      const names = working.map((s) => ({ text: s.name || s.summary || String(s.id).slice(0, 8), ref: { kind: "session", id: s.id } }));
      lines.push({ tone: "work", parts: [...list(names), working.length === 1 ? " is still working." : " are still working."] });
    }

    if (!lines.length) lines.push({ tone: "calm", parts: [since ? "Nothing moved, and nothing needs you." : "Nothing needs you, and nothing is running."] });
    const mood = blocked.length ? "blocked" : decisions.length || prs.length || fresh.length ? "needs" : "calm";
    return { lead, mood, lines };
  }

  const api = { briefingView, awayWords };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
