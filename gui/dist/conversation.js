// Pure model of the Conversation and Subagents views (the Inspector's
// 🗨 Conversation / ⛭ Subagents tabs): a turn's blocks — what the agent wrote,
// its tool calls grouped between two texts, its questions — the header's
// figures, the outline, search, and the subagent cards. No DOM and no IO:
// app.js renders it (*Conversation view* section), gui/tests/conversation.test.js
// exercises it. Turns are `domain::activity::Run`s read by `get_session_turns`.
(function () {
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);

  /// Turns asked for at first, and added each time the reader nears the first one.
  const CONV_PAGE = 30;
  /// Every turn of a conversation, for a search (`MAX_TURNS` in
  /// src/application/remote.rs).
  const CONV_ALL = 5000;
  /// How often an open, live conversation is read again.
  const CONV_POLL_MS = 2500;
  /// How often the subagent cards are read again while one works and the
  /// transcript itself stands still.
  const CARDS_EVERY_MS = 3000;
  /// A prompt past this many characters or lines opens folded.
  const PROMPT_FOLD_CHARS = 700;
  const PROMPT_FOLD_LINES = 10;
  /// The prompt of a turn that began before what was read
  /// (`EARLIER_PROMPT` in src/application/activity.rs).
  const EARLIER_PROMPT = "(an earlier prompt)";

  const TURN_LOOK = {
    working: { glyph: "◐", label: "Working" },
    finished: { glyph: "✓", label: "Finished" },
    failed: { glyph: "✗", label: "Failed" },
    stopped: { glyph: "■", label: "Stopped" },
  };

  /// A turn's standing; a working turn whose agent is gone has stopped
  /// (`run_status` in src/application/activity.rs).
  function turnStatus(run, live) {
    const end = (run && run.end) || "working";
    if (end === "working") return live ? "working" : "stopped";
    return TURN_LOOK[end] ? end : "stopped";
  }

  // What each kind of tool call counts as, by its past-tense verb.
  const TOOL_KINDS = [
    { done: ["Read"], one: "read 1 file", many: (n) => `read ${n} files` },
    { done: ["Edited", "Wrote", "Updated its notebook"], one: "changed 1 file", many: (n) => `changed ${n} files` },
    { done: ["Ran"], one: "ran 1 command", many: (n) => `ran ${n} commands` },
    { done: ["Searched for", "Listed", "Searched the web for"], one: "searched once", many: (n) => `searched ${n} times` },
    { done: ["Fetched"], one: "fetched 1 page", many: (n) => `fetched ${n} pages` },
    { done: ["Called"], one: "called 1 connector tool", many: (n) => `called ${n} connector tools` },
  ];

  /// `Read 3 files · ran 2 commands`: a group of tool calls in a line, the
  /// kinds in the order they first appear.
  function toolSummary(steps) {
    const counts = new Map();
    let plan = false;
    for (const st of steps || []) {
      if (st.done === "Updated" && st.what === "its plan") {
        plan = true;
        continue;
      }
      const kind = TOOL_KINDS.find((k) => k.done.includes(st.done)) || null;
      const key = kind ? kind.one : "other";
      counts.set(key, (counts.get(key) || 0) + 1);
    }
    const parts = [];
    for (const [key, n] of counts) {
      if (key === "other") parts.push(n === 1 ? "used 1 tool" : `used ${n} tools`);
      else {
        const kind = TOOL_KINDS.find((k) => k.one === key);
        parts.push(n === 1 ? kind.one : kind.many(n));
      }
    }
    if (plan) parts.push("updated its plan");
    const line = parts.join(" · ");
    return line ? line[0].toUpperCase() + line.slice(1) : "";
  }

  /// A step as the turn lists it: its line, what goes beside it, and whether
  /// it started a subagent (the call's id names it in the subagent's meta).
  function stepView(st, startedAt, current) {
    const w = words();
    return {
      text: w.stepLine(st, current),
      // Shown as code, so a command loses the backticks that mark it.
      aside: w.stepAside(st).replace(/^`([^`]*)`$/, "$1"),
      failed: !!st.failed,
      current,
      offset: startedAt && st.at ? `+${w.runDuration(st.at - startedAt)}` : "",
      agent: isAgentStep(st),
      id: st.id || "",
      what: st.what || "",
    };
  }

  /// A call that handed work to a subagent (the Task / Agent tool).
  const isAgentStep = (st) => !!st && st.done === "Asked a subagent to";

  /// A turn's steps as blocks, in order: each text the agent wrote (`say`),
  /// each question it asked you (`ask`), each message you sent while it worked
  /// (`you`), the subagents it started (`agents`, never folded: they are work
  /// under way) and the tool calls between them (`tools`, one group). The
  /// last text of a finished turn is its answer.
  function turnBlocks(run, status) {
    const steps = (run && run.steps) || [];
    const blocks = [];
    let group = null;
    let crew = null;
    steps.forEach((st, i) => {
      const current = status === "working" && i === steps.length - 1;
      if (!isAgentStep(st)) crew = null;
      if (isAgentStep(st)) {
        group = null;
        if (!crew) {
          crew = { kind: "agents", agents: [], current: false, at: st.at || 0 };
          blocks.push(crew);
        }
        crew.agents.push(stepView(st, run.startedAt, current));
        if (current) crew.current = true;
      } else if (st.kind === "say") {
        group = null;
        blocks.push({ kind: "say", text: st.detail || st.what || "", at: st.at || 0 });
      } else if (st.kind === "you") {
        group = null;
        const images = st.images || [];
        const text = st.detail || st.what || "";
        blocks.push({ kind: "you", text: images.length && text === "[image]" ? "" : text, at: st.at || 0, images });
      } else if (st.kind === "ask") {
        group = null;
        blocks.push({ kind: "ask", text: st.detail || st.what || "", at: st.at || 0, current });
      } else {
        if (!group) {
          group = { kind: "tools", steps: [], raw: [], failed: 0, current: false, at: st.at || 0, images: [] };
          blocks.push(group);
        }
        const v = stepView(st, run.startedAt, current);
        group.steps.push(v);
        group.raw.push(st);
        // What the calls answered in pictures shows under the group, folded or not.
        group.images.push(...(st.images || []));
        if (v.failed) group.failed++;
        if (current) group.current = true;
      }
    });
    // The line comes from the steps' verbs, not from their lines.
    for (const b of blocks) {
      if (b.kind !== "tools") continue;
      b.summary = toolSummary(b.raw);
      delete b.raw;
    }
    const last = blocks[blocks.length - 1];
    if (last && last.kind === "say" && status !== "working") last.final = true;
    // A long turn's answer may outlive its kept steps: show it anyway.
    if (run && run.answer && !blocks.some((b) => b.kind === "say") && status !== "working") blocks.push({ kind: "say", text: run.answer, at: run.endedAt || 0, final: true });
    return blocks;
  }

  /// `14:05` for a stamp, local time; `""` when unknown.
  function clock(at) {
    if (!at) return "";
    const d = new Date(at);
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  }

  /// One turn as its card shows it. `number`: its place in the whole
  /// conversation, from 1.
  function turnView(run, number, { live = false, now = Date.now() } = {}) {
    const w = words();
    const status = turnStatus(run, live);
    const look = TURN_LOOK[status];
    const prompt = String(run.prompt || "");
    const took = run.endedAt > run.startedAt ? w.runDuration(run.endedAt - run.startedAt) : "";
    const lines = prompt.split("\n").length;
    const images = run.images || [];
    return {
      number,
      // By its start, so a turn keeps its card when older ones leave the
      // read window and its number moves; by number when it has no stamp.
      key: run.startedAt ? `t${run.startedAt}` : `n${number}`,
      status,
      glyph: look.glyph,
      label: look.label,
      prompt,
      images,
      // A picture sent alone: its placeholder text says nothing the picture does not.
      pictureOnly: images.length > 0 && prompt === "[image]",
      earlier: prompt === EARLIER_PROMPT,
      command: /^\/[\w:-]+/.test(prompt),
      foldPrompt: prompt.length > PROMPT_FOLD_CHARS || lines > PROMPT_FOLD_LINES,
      clock: clock(run.startedAt),
      when: status === "working" ? `for ${w.runDuration(now - run.startedAt)}` : w.agoWords(run.endedAt || run.startedAt, now),
      took: status === "working" ? "" : took,
      tools: run.tools || 0,
      skipped: run.skipped || 0,
      blocks: turnBlocks(run, status),
      todos: run.todos || [],
      files: run.files || [],
      started: run.started || [],
      error: status === "failed" ? run.error || "It could not go on" : "",
    };
  }

  /// Tasks past which the done ones fold into the header's count.
  const PLAN_LONG = 8;

  /// The session's plan for the thread's end, while something is left to do.
  function planView(plan, open) {
    const tasks = plan || [];
    const left = tasks.filter((t) => t.state !== "done");
    if (!left.length) return null;
    const folds = tasks.length > PLAN_LONG && left.length < tasks.length;
    return { count: `${tasks.length - left.length} of ${tasks.length} done`, folds, open: !!open, rows: folds && !open ? left : tasks };
  }

  /// The header's figures over the turns read.
  function convStats(transcript, live) {
    const turns = (transcript && transcript.turns) || [];
    const files = new Set();
    let tools = 0;
    let failed = 0;
    for (const t of turns) {
      tools += t.tools || 0;
      for (const f of t.files || []) files.add(f);
      for (const st of t.steps || []) if (st.failed) failed++;
    }
    const first = turns[0];
    const last = turns[turns.length - 1];
    const span = first && last && last.endedAt > first.startedAt ? words().runDuration(last.endedAt - first.startedAt) : "";
    const total = (transcript && transcript.total) || turns.length;
    return {
      total,
      shown: turns.length,
      earlier: Math.max(0, total - turns.length),
      tools,
      files: files.size,
      failed,
      span,
      working: !!last && turnStatus(last, live) === "working",
    };
  }

  /// The first line of a prompt, for the outline and the tab.
  function firstLine(s, max = 80) {
    const line = String(s || "").trim().split("\n")[0].trim();
    return line.length > max ? `${line.slice(0, max - 1)}…` : line;
  }

  /// The outline: one row per turn, newest last. `weight` is the share of
  /// the strip a turn takes (it grows with its tool calls, slowly, so a long
  /// turn reads as long without crushing the others), `at` the middle of its
  /// segment along the strip (0–1), and `work` its size in words.
  function convOutline(views) {
    const rows = (views || []).map((v) => ({
      number: v.number,
      key: v.key,
      label: v.pictureOnly ? (v.images.length === 1 ? "A picture" : `${v.images.length} pictures`) : firstLine(v.prompt, 70) || "(empty prompt)",
      status: v.status,
      glyph: v.glyph,
      clock: v.clock,
      weight: 1 + Math.log2(1 + (v.tools || 0)),
      work: [v.tools ? `${v.tools} tool call${v.tools === 1 ? "" : "s"}` : "no tool call", v.took].filter(Boolean).join(" · "),
    }));
    const total = rows.reduce((n, r) => n + r.weight, 0) || 1;
    let before = 0;
    for (const r of rows) {
      r.at = (before + r.weight / 2) / total;
      before += r.weight;
    }
    return rows;
  }

  /// Whether a turn holds every word of `query` — in its prompt, what the
  /// agent wrote, or a step.
  function turnMatches(run, query) {
    const ws = String(query || "").toLowerCase().split(/\s+/).filter(Boolean);
    if (!ws.length) return true;
    const hay = [run.prompt, run.answer, run.error, ...(run.steps || []).flatMap((s) => [s.what, s.detail])].join("\n").toLowerCase();
    return ws.every((x) => hay.includes(x));
  }

  /// A subagent whose process died never says it ended: one that wrote nothing
  /// for this long is taken as stopped.
  const SUB_SILENT_MS = 30 * 60 * 1000;
  const SUB_ORDER = { working: 0, failed: 1, stopped: 2, finished: 3 };

  /// The subagent list: working ones first, then newest first.
  function subagentList(cards, now = Date.now()) {
    const w = words();
    return (cards || [])
      .map((c) => {
        const silent = c.state === "working" && now - (c.endedAt || c.startedAt || now) > SUB_SILENT_MS;
        const state = silent ? "stopped" : TURN_LOOK[c.state] ? c.state : "finished";
        const look = TURN_LOOK[state];
        const took = c.endedAt > c.startedAt ? w.runDuration(c.endedAt - c.startedAt) : "";
        return {
          id: c.id,
          title: c.description || firstLine(c.task, 70) || c.agentType || c.id,
          description: c.description || "",
          type: c.agentType || "",
          model: c.model || "",
          task: c.task || "",
          state,
          glyph: look.glyph,
          label: look.label,
          when: state === "working" ? `for ${w.runDuration(now - c.startedAt)}` : w.agoWords(c.endedAt || c.startedAt, now),
          took: state === "working" ? "" : took,
          line: c.line || "",
          tools: c.tools || 0,
          files: c.files || 0,
          turns: c.turns || 0,
          startedAt: c.startedAt || 0,
          toolUseId: c.toolUseId || "",
        };
      })
      .sort((a, b) => SUB_ORDER[a.state] - SUB_ORDER[b.state] || b.startedAt - a.startedAt || String(a.id).localeCompare(String(b.id)));
  }

  /// The subagent a step started: by the call's id, else by its description.
  function subagentFor(cards, step) {
    if (!step || !step.agent) return null;
    const list = cards || [];
    return (step.id && list.find((c) => c.toolUseId === step.id)) || list.find((c) => c.description && c.description === step.what) || null;
  }

  /// A subagent (a card of `subagentList`) as a row: how it stands and what it
  /// is doing.
  function agentRow(c) {
    const took = c.state === "working" ? c.when : c.took ? `took ${c.took}` : "";
    return {
      sub: c.id,
      title: c.title,
      kind: [c.type, c.model].filter(Boolean).join(" · "),
      state: c.state,
      line: c.line,
      facts: [c.tools ? `${c.tools} tool call${c.tools === 1 ? "" : "s"}` : "", took].filter(Boolean).join(" · "),
    };
  }

  /// The subagents at work (`cards` from `subagentList`), whatever turn
  /// started them, the oldest first so a row keeps its place.
  function crewView(cards) {
    const rows = (cards || [])
      .filter((c) => c.state === "working")
      .sort((a, b) => a.startedAt - b.startedAt)
      .map(agentRow);
    return { rows, line: `${rows.length} subagent${rows.length === 1 ? "" : "s"} working` };
  }

  /// The rows of an `agents` block: each call with the subagent it started. A
  /// call no card answers yet is starting while its turn works.
  function agentRows(block, cards, status) {
    const rows = (block.agents || []).map((st) => {
      const c = subagentFor(cards, st);
      if (c) return { ...agentRow(c), title: c.description || st.what || c.title };
      const starting = status === "working";
      return { sub: "", title: st.what || "A subagent", kind: "", state: starting ? "starting" : "finished", line: starting ? "Starting…" : "", facts: "" };
    });
    const n = rows.length;
    const working = rows.filter((r) => r.state === "working" || r.state === "starting").length;
    const busy = !working ? "" : working === n ? (n === 1 ? " · working" : " · all working") : ` · ${working} working`;
    return { rows, working, line: `${n === 1 ? "Started a subagent" : `Started ${n} subagents`}${busy}` };
  }

  /// Whether the subagent cards are worth reading again: one of them works,
  /// or the live last turn started one no card answers yet.
  function cardsDue(turns, cards, live) {
    if ((cards || []).some((c) => c.state === "working")) return true;
    const last = (turns || [])[(turns || []).length - 1];
    if (!live || !last || (last.end || "working") !== "working") return false;
    return (last.steps || []).some((st) => isAgentStep(st) && !subagentFor(cards, { agent: true, id: st.id || "", what: st.what || "" }));
  }

  /// Counts for the Subagents header.
  function subagentCounts(list) {
    const n = (list || []).length;
    const working = (list || []).filter((c) => c.state === "working").length;
    return { n, working, line: `${n} subagent${n === 1 ? "" : "s"}${working ? ` · ${working} working` : ""}` };
  }

  /// The two faces of a session tab, in the order every switch offers them.
  const FACES = [
    { id: "term", label: "Terminal", icon: "terminal", title: "The agent's own terminal" },
    { id: "conv", label: "Conversation", icon: "message", title: "Its turns as cards, with a composer to write to it" },
  ];
  const FACES_KEPT = 500;

  /// What gui-state.json holds: the sessions shown as a conversation (`by`;
  /// every other one is a terminal) and the new-session dialog's pick (`fresh`).
  function normalizeFaces(raw) {
    const by = {};
    const src = raw && typeof raw.by === "object" && raw.by ? raw.by : {};
    for (const id of Object.keys(src).slice(-FACES_KEPT)) if (src[id] === "conv") by[id] = "conv";
    return { fresh: raw && raw.fresh === "conv" ? "conv" : "term", by };
  }

  function faceOf(faces, sid) {
    return faces.by[sid] === "conv" ? "conv" : "term";
  }

  function withFace(faces, sid, face) {
    const by = { ...faces.by };
    delete by[sid];
    if (face === "conv") by[sid] = "conv";
    return normalizeFaces({ fresh: faces.fresh, by });
  }

  function withFreshFace(faces, face) {
    return normalizeFaces({ fresh: face, by: faces.by });
  }

  const api = {
    FACES,
    normalizeFaces,
    faceOf,
    withFace,
    withFreshFace,
    CONV_PAGE,
    CONV_ALL,
    CONV_POLL_MS,
    CARDS_EVERY_MS,
    EARLIER_PROMPT,
    turnStatus,
    toolSummary,
    turnBlocks,
    turnView,
    planView,
    convStats,
    convOutline,
    turnMatches,
    subagentList,
    subagentFor,
    agentRows,
    crewView,
    SUB_SILENT_MS,
    cardsDue,
    isAgentStep,
    subagentCounts,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
