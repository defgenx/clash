// Pure model of the Insights page: a card per suggestion, their order, the
// status line, the workflow item a workflow or clash-feature suggestion
// starts, a keeper draft as the keeper editor's input, and whether a draft is
// usable. No DOM:
// app.js renders it, gui/tests/insights.test.js exercises it. The contract is
// docs/insights.md.
(function () {
  "use strict";
  const reg = () => (typeof module !== "undefined" && module.exports ? require("./agents.js") : window);
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);

  /// The five kinds, in the order cards are listed. `draft` names the field
  /// holding the kind's draft; `does` is the one sentence under the action.
  const INSIGHT_KINDS = [
    {
      id: "keeper",
      draft: "keeper",
      label: "Keeper",
      glyph: "◉",
      action: "Create keeper…",
      does: "Opens the keeper editor filled in. Nothing is saved until you save it there.",
    },
    {
      id: "workflow",
      draft: "workflow",
      label: "Workflow item",
      glyph: "⧉",
      action: "Start planning",
      does: "Creates the workflow item and starts its planning agent now. The plan comes back to you for review before any code is written.",
    },
    {
      id: "skill",
      draft: "skill",
      label: "Skill",
      glyph: "☰",
      action: "Install skill…",
      does: "Shows the skill first. Installing adds it to your agent's skills folder.",
    },
    {
      id: "instruction",
      draft: "instruction",
      label: "Instruction",
      glyph: "✎",
      action: "Add to CLAUDE.md…",
      does: "Shows the line and the file it goes into. Confirming appends it.",
    },
    {
      id: "clash-feature",
      draft: "feature",
      label: "Idea for clash",
      glyph: "✦",
      action: "Build it",
      does: "Creates a workflow item in your clash checkout and starts its planning agent now. The plan comes back to you for review, then the agent implements it.",
    },
  ];

  const CONFIDENCE = [
    { id: "high", label: "High confidence", group: "Clear patterns", hint: "seen often, on several days" },
    { id: "medium", label: "Medium confidence", group: "Likely patterns", hint: "worth a look" },
    { id: "low", label: "Low confidence", group: "Weaker signals", hint: "a hunch from a few occurrences" },
  ];

  /// What each digest list is about, for the card's evidence line
  /// (`evidence.signal` is `<list>:<cluster id>`).
  const SIGNALS = {
    repeated: "a request you repeat",
    restated: "a rule you keep restating",
    openers: "context you give at the start of sessions",
    short: "a short message you send often",
    commands: "a command agents run for you",
    pairs: "commands that run together",
    skills: "a skill or slash command you use",
    interrupts: "turns you interrupt",
    change_requests: "change requests you write",
  };

  /// Settings → Insights → *Analyze automatically*: `insights.every_days`.
  const EVERY_CHOICES = [
    { value: 0, label: "Only when I ask" },
    { value: 1, label: "Every day" },
    { value: 3, label: "Every 3 days" },
    { value: 7, label: "Every week" },
    { value: 14, label: "Every 2 weeks" },
    { value: 30, label: "Every 30 days" },
  ];
  const DAYS_MIN = 3;
  const DAYS_MAX = 60;

  const str = (v) => (typeof v === "string" ? v.trim() : "");
  const kindOf = (kind) => INSIGHT_KINDS.find((k) => k.id === kind) || null;

  /// The draft a suggestion carries for its kind, or null.
  function draftOf(s) {
    const k = s && kindOf(s.kind);
    const d = k && s[k.draft];
    return d && typeof d === "object" && !Array.isArray(d) ? d : null;
  }

  function confidenceOf(c) {
    return CONFIDENCE.find((x) => x.id === c) || CONFIDENCE[2];
  }

  // ── Words ─────────────────────────────────────────────────────

  /// "7 times on 2 days"; "" when nothing was counted.
  function evidenceLine(ev) {
    const n = Number(ev && ev.count);
    const d = Number(ev && ev.days);
    const times = Number.isInteger(n) && n > 0 ? (n === 1 ? "once" : `${n} times`) : "";
    const days = Number.isInteger(d) && d > 0 ? `on ${d} day${d === 1 ? "" : "s"}` : "";
    return [times, days].filter(Boolean).join(" ");
  }

  /// What the evidence is about, from its signal; "" when unknown.
  function signalLabel(signal) {
    const list = String(signal || "").split(":")[0];
    return SIGNALS[list] || "";
  }

  const agoWords = (ms, now) => words().agoWords(ms, now);

  /// "in 4 days", "tomorrow", "in 3 h", "in 10 min", "due now".
  function untilWords(ms, now) {
    const s = Math.floor((ms - now) / 1000);
    if (s <= 0) return "due now";
    if (s < 3600) return `in ${Math.max(1, Math.ceil(s / 60))} min`;
    if (s < 86400) return `in ${Math.round(s / 3600)} h`;
    const d = Math.round(s / 86400);
    return d === 1 ? "tomorrow" : `in ${d} days`;
  }

  /// The page's status line: `{ tone, text }`, tone one of loading | off |
  /// running | blocked | failed | idle. `sessions` is the session list: an
  /// analyst held at a permission prompt is waiting for you, not analyzing.
  function insightsStatusLine(status, now, sessions) {
    if (!status) return { tone: "loading", text: "Loading…" };
    if (!status.enabled) return { tone: "off", text: "Insights is off" };
    const next = status.nextRunAt ? `next ${untilWords(status.nextRunAt, now)}` : "runs only when you ask";
    if (status.running) {
      const at = status.running.startedAt;
      const s = (sessions || []).find((x) => x && x.id === status.running.sessionId);
      if (s && s.status === "Prompting") return { tone: "blocked", text: "The analysis waits for your answer — Open session" };
      return { tone: "running", text: at ? `Analyzing — started ${agoWords(at, now)}` : "Analyzing…" };
    }
    if (str(status.lastError)) {
      const when = status.lastRunAt ? ` (${agoWords(status.lastRunAt, now)})` : "";
      return { tone: "failed", text: `The last analysis failed${when}: ${str(status.lastError)}` };
    }
    if (!status.lastRunAt) {
      return { tone: "idle", text: `No analysis yet · ${status.nextRunAt ? `the first runs ${untilWords(status.nextRunAt, now)}` : "runs only when you ask"}` };
    }
    return { tone: "idle", text: `Last analysis ${agoWords(status.lastRunAt, now)} · ${next}` };
  }

  const DECIDED = { acted: "acted on", done: "done already", dismissed: "dismissed" };

  /// The page's history: each past analysis and how it ended, and what
  /// became of the suggestions you decided on — `{ runs, decided, tally }`,
  /// newest first. `tally` counts the decisions by what they were.
  function insightsHistory(status, now) {
    const runs = ((status && status.runs) || [])
      .filter((r) => r && r.status !== "running")
      .map((r) => {
        const n = Number(r.suggestions) || 0;
        const failed = r.status === "failed";
        const took = r.finishedAt > r.startedAt ? Math.max(1, Math.round((r.finishedAt - r.startedAt) / 60000)) : 0;
        return {
          runId: str(r.runId),
          sessionId: str(r.sessionId),
          tone: failed ? "failed" : "ok",
          when: agoWords(r.startedAt, now),
          text: failed
            ? `failed: ${str(r.note) || "no reason recorded"}`
            : `${n ? `${n} suggestion${n === 1 ? "" : "s"}` : "nothing worth suggesting"}${took ? ` · took ${took} min` : ""}${str(r.note) ? ` · ${str(r.note)}` : ""}`,
        };
      });
    const tally = { acted: 0, done: 0, dismissed: 0 };
    const decided = ((status && status.decided) || []).map((o) => {
      const what = DECIDED[o.outcome] ? o.outcome : "dismissed";
      tally[what] += 1;
      const k = kindOf(o.kind);
      return {
        id: str(o.id),
        title: str(o.title) || str(o.key),
        kind: k ? k.label : "",
        what,
        label: DECIDED[what],
        reason: str(o.reason),
        when: agoWords(o.at, now),
      };
    });
    return { runs, decided, tally };
  }

  /// "3 acted on, 2 dismissed"; "" when nothing was decided.
  function tallyWords(tally) {
    return ["acted", "done", "dismissed"]
      .filter((k) => tally[k])
      .map((k) => `${tally[k]} ${DECIDED[k]}`)
      .join(", ");
  }

  /// The session of the run in flight, else of the latest run that has one.
  function insightsRunSession(status) {
    if (!status) return null;
    if (status.running && status.running.sessionId) return status.running.sessionId;
    const runs = (status.runs || []).filter((r) => r && r.sessionId);
    runs.sort((a, b) => (b.startedAt || 0) - (a.startedAt || 0));
    return runs.length ? runs[0].sessionId : null;
  }

  /// What *Open session* may do — it never starts an analyst. `attach`:
  /// this process's daemon runs it (`status.running.here`: listed or not
  /// yet); `resume`: a finished run's stopped analyst, reopened to discuss
  /// the run; `elsewhere`: another process holds the run (`clash insights
  /// run` in a terminal), so opening it here would start a second analyst;
  /// `none`: no session is listed.
  function insightsSessionAction(status, sessions) {
    const sid = insightsRunSession(status);
    if (!sid) return { kind: "none", sid: null };
    const inFlight = !!(status.running && status.running.sessionId === sid);
    const s = (sessions || []).find((x) => x && x.id === sid);
    if (s && s.is_running) return { kind: s.source === "Daemon" ? "attach" : "elsewhere", sid };
    if (inFlight) return { kind: status.running.here ? "attach" : "elsewhere", sid };
    return { kind: s ? "resume" : "none", sid };
  }

  // ── Drafts ────────────────────────────────────────────────────

  const SKILL_NAME = /^[a-z0-9][a-z0-9-]{0,63}$/;

  /// Why a suggestion's action cannot be offered, or null when it can.
  function draftProblem(s) {
    if (!s || !kindOf(s.kind)) return "clash does not know this kind of suggestion";
    const d = draftOf(s);
    if (!d) return "its draft is missing";
    switch (s.kind) {
      case "keeper":
        return d.wakes !== undefined && !Array.isArray(d.wakes) ? "its keeper draft has unreadable wakes" : null;
      case "workflow":
        return str(d.title) || str(s.title) ? null : "its workflow item has no title";
      case "skill":
        if (!SKILL_NAME.test(str(d.name))) return "its skill has no usable name (lowercase letters, digits and dashes)";
        return str(d.body) ? null : "its skill has no SKILL.md text";
      case "instruction":
        if (!str(d.text)) return "its instruction is empty";
        if (d.scope === "project" && !str(d.project)) return "it names no project for the instruction";
        return null;
      default:
        return str(d.problem) || str(d.proposal) ? null : "its proposal is empty";
    }
  }

  // ── Cards and order ───────────────────────────────────────────

  /// One card: what the page draws for a suggestion.
  function insightCard(s) {
    const k = kindOf(s.kind) || { id: s.kind, label: s.kind, glyph: "•", action: "", does: "" };
    const ev = s.evidence || {};
    const problem = draftProblem(s);
    return {
      identity: s.identity || `${s.kind}:${s.key}`,
      kind: k.id,
      kindLabel: k.label,
      glyph: k.glyph,
      title: str(s.title) || "Untitled suggestion",
      why: str(s.why),
      saves: str(s.saves),
      evidence: {
        line: evidenceLine(ev),
        about: signalLabel(ev.signal),
        examples: (Array.isArray(ev.examples) ? ev.examples : []).map(str).filter(Boolean).slice(0, 3),
      },
      confidence: confidenceOf(s.confidence),
      action: { label: k.action, does: k.does, problem },
    };
  }

  function orderKey(s) {
    const c = CONFIDENCE.indexOf(confidenceOf(s.confidence));
    const k = INSIGHT_KINDS.findIndex((x) => x.id === s.kind);
    return [c, k < 0 ? INSIGHT_KINDS.length : k, str(s.title).toLowerCase()];
  }

  /// The page's cards, grouped by confidence (empty groups left out), each
  /// group in kind order, then by title.
  function insightsView(list) {
    const all = ((list && list.suggestions) || []).filter((s) => s && typeof s === "object");
    const sorted = [...all].sort((a, b) => {
      const x = orderKey(a);
      const y = orderKey(b);
      return x[0] - y[0] || x[1] - y[1] || x[2].localeCompare(y[2]);
    });
    const groups = CONFIDENCE.map((c) => ({
      id: c.id,
      label: c.group,
      hint: c.hint,
      cards: sorted.filter((s) => confidenceOf(s.confidence) === c).map((s) => ({ s, card: insightCard(s) })),
    })).filter((g) => g.cards.length);
    return { total: sorted.length, groups };
  }

  /// The inbox's news: the latest run's suggestions, until its page is seen.
  /// `items`: one per suggestion, in the page's order, as an inbox row and a
  /// stream card read it (`act`: its action's label, "" when it has none).
  function insightsNews(list, seenRun, status) {
    if (!status || !status.enabled || !list || !list.runId || list.runId === seenRun) return null;
    const items = insightsView(list).groups.flatMap((g) =>
      g.cards.map(({ card }) => ({
        identity: card.identity,
        kind: card.kind,
        kindLabel: card.kindLabel,
        title: card.title,
        why: card.why,
        saves: card.saves,
        act: card.action.problem ? "" : card.action.label,
        page: true,
      }))
    );
    return items.length ? { runId: list.runId, count: items.length, finishedAt: list.finishedAt || 0, items } : null;
  }

  // ── workflow and clash-feature: the item started ─────────────

  /// The item a workflow suggestion starts: `{ title, description, repoPath }`
  /// (`repoPath` "" when the draft names none — the workspace then).
  function workflowItemDraft(s) {
    const d = draftOf(s) || {};
    return {
      title: (str(d.title) || str(s && s.title)).slice(0, 200),
      description: str(d.description),
      repoPath: str(d.repo_path) || str(d.repoPath),
    };
  }

  /// The item an *Idea for clash* starts in clash's checkout: its title, and
  /// a description the planning agent reads first — the problem, the
  /// proposal, why Insights suggested it and what it saw.
  function featureItemDraft(s) {
    const f = (s && s.feature) || {};
    const title = (str(f.title) || str(s && s.title)).slice(0, 200);
    const parts = [];
    if (str(f.problem)) parts.push(`## Problem\n\n${str(f.problem)}`);
    if (str(f.proposal)) parts.push(`## Proposal\n\n${str(f.proposal)}`);
    const why = [str(s && s.why), evidenceLine(s && s.evidence) ? `Seen ${evidenceLine(s.evidence)}.` : ""]
      .filter(Boolean)
      .join(" ");
    if (why) parts.push(`## Why\n\n${why}`);
    const ex = (Array.isArray(s && s.evidence && s.evidence.examples) ? s.evidence.examples : []).map(str).filter(Boolean).slice(0, 3);
    if (ex.length) parts.push(`## What it saw\n\n${ex.map((x) => `- ${x}`).join("\n")}`);
    parts.push("_Suggested by clash Insights from how I use clash._");
    return { title, description: parts.join("\n\n") };
  }

  // ── keeper: the editor's input ────────────────────────────────

  const KEEPER_DAY_NAMES = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
  const WAKE_KINDS = ["daily", "every", "signal", "hook", "github", "github-notifications", "tracker", "slack", "webhook"];
  /// Safest first; an analyst's draft is capped at `auto`, never `full`.
  const AUTONOMY = ["look", "ask", "edits", "auto"];

  /// A day as the keeper stores it (`mon`…`sun`): names and numbers both read
  /// (1–7 Monday first, 0 also Sunday); anything else is null.
  function dayName(d) {
    if (typeof d === "number") {
      if (!Number.isInteger(d)) return null;
      if (d === 0) return "sun";
      return d >= 1 && d <= 7 ? KEEPER_DAY_NAMES[d - 1] : null;
    }
    const s = String(d || "").trim().toLowerCase().slice(0, 3);
    return KEEPER_DAY_NAMES.includes(s) ? s : null;
  }

  function cleanSkillName(x) {
    const s = str(x).replace(/^\/+/, "");
    return /^[A-Za-z0-9._:-]{1,80}$/.test(s) ? s : "";
  }

  /// A drafted wake as keeper.json stores it, or null when its kind is unknown.
  function draftWake(w) {
    const on = (w && w.on) || {};
    if (!WAKE_KINDS.includes(on.kind)) return null;
    const out = { ...on };
    if (on.kind === "daily") {
      const at = str(on.at);
      out.at = /^([01]?\d|2[0-3]):[0-5]\d$/.test(at) ? at : "09:00";
      const days = new Set((Array.isArray(on.days) ? on.days : []).map(dayName).filter(Boolean));
      out.days = KEEPER_DAY_NAMES.filter((d) => days.has(d));
    } else if (on.kind === "every") {
      const m = Math.round(Number(on.minutes));
      out.minutes = Number.isFinite(m) ? Math.min(1440, Math.max(5, m)) : 60;
    }
    return { id: "", on: out, prompt: str(w.prompt), skill: cleanSkillName(w.skill), enabled: true };
  }

  /// The keeper editor's `view` for a keeper suggestion: every field the
  /// editor reads, unknown values dropped to the editor's own defaults.
  function insightsKeeperView(s) {
    const d = draftOf(s) || {};
    const list = (v, allowed) => (Array.isArray(v) ? v.filter((x) => allowed.includes(x)) : []);
    const starts = Math.round(Number(d.parallelStarts));
    return {
      keeper: {
        id: "",
        name: (str(d.name) || str(s.title)).slice(0, 60),
        agent: reg().agentInfo(d.agent) ? d.agent : "",
        cwd: str(d.cwd),
        model: str(d.model),
        autonomy: AUTONOMY.includes(d.autonomy) ? d.autonomy : d.autonomy === "full" ? "auto" : "look",
        report: str(d.report),
        propose: d.propose === true,
        about: (str(d.about) || str(s.why)).slice(0, 200),
        accepts: list(d.accepts, ["sessions", "workflow", "keepers"]),
        tell: ["callers", "any"].includes(d.tell) ? d.tell : "",
        mayStart: d.mayStart === true,
        mayReview: d.mayReview === true,
        parallelStarts: Number.isFinite(starts) ? Math.min(10, Math.max(0, starts)) : 0,
        skill: cleanSkillName(d.skill),
        wakes: (Array.isArray(d.wakes) ? d.wakes : []).map(draftWake).filter(Boolean),
      },
    };
  }

  // ── instruction and skill ─────────────────────────────────────

  /// The CLAUDE.md an instruction is appended to, as the dialog names it;
  /// null when a project scope has no project.
  function instructionTarget(scope, project) {
    if (scope !== "project") return "~/.claude/CLAUDE.md";
    const p = str(project).replace(/\/+$/, "");
    return p ? `${p}/CLAUDE.md` : null;
  }

  /// The skill dialog's agent choices: the installed ones (from
  /// `keeper_harness_options`, all of them when that is unknown) and the
  /// one picked first — `preferred` when installed.
  function insightsAgentChoices(harness, preferred) {
    const known = Array.isArray(harness) && harness.length ? harness : null;
    const items = reg().agentList().map((a) => {
      const h = known && known.find((x) => x.agent === a.id);
      const installed = known ? !!(h && h.installed) : true;
      return {
        id: a.id,
        label: (h && h.label) || a.label,
        disabled: !installed,
        title: installed ? "" : `${(h && h.label) || a.label} is not installed on this machine`,
      };
    });
    const usable = items.filter((i) => !i.disabled);
    const value = (usable.find((i) => i.id === preferred) || usable[0] || items[0]).id;
    return { items, value };
  }

  // ── Settings ──────────────────────────────────────────────────

  /// *Analyze automatically*'s options, with the stored value when it is not
  /// one of the presets.
  function everyChoices(current) {
    const n = Number(current);
    if (!Number.isInteger(n) || n < 0 || EVERY_CHOICES.some((c) => c.value === n)) return EVERY_CHOICES;
    return [...EVERY_CHOICES, { value: n, label: `Every ${n} days` }].sort((a, b) => a.value - b.value);
  }

  /// A typed number of days, or null when out of range.
  function cleanDays(v) {
    const n = Number(v);
    return Number.isInteger(n) && n >= DAYS_MIN && n <= DAYS_MAX ? n : null;
  }

  const api = {
    INSIGHT_KINDS,
    EVERY_CHOICES,
    evidenceLine,
    signalLabel,
    untilWords,
    insightsStatusLine,
    insightsHistory,
    tallyWords,
    insightsRunSession,
    insightsSessionAction,
    draftProblem,
    insightCard,
    insightsView,
    insightsNews,
    workflowItemDraft,
    featureItemDraft,
    dayName,
    insightsKeeperView,
    instructionTarget,
    insightsAgentChoices,
    everyChoices,
    cleanDays,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
