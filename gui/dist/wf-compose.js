// Change-request composer — the pure half.
//
// The note a human writes when requesting changes is not a form field: it is
// appended verbatim to `review.md` under `## Iteration N`, and the
// `clash-workflow` skill's first instruction is to read the latest `## Iteration`
// section. So this text *is* the prompt for the next agent round — the
// highest-leverage string in the pipeline, and it used to be typed into a
// one-line `<input>`.
//
// The template, the annotation summary and the submit rule live here so they are
// testable without a DOM (same shape as `wf-diff.js`). The dialog itself is in
// `app.js` with the other modals.
(function () {
  "use strict";

  /// Scaffold for a structured change request, per review target.
  ///
  /// Deliberately *inserted on demand* rather than pre-filled: most rounds are a
  /// sentence ("rename this, it shadows the outer binding"), and forcing three
  /// headings onto those would make `review.md` noisier rather than clearer. One
  /// click away is the right cost for the thorough path.
  ///
  /// The prompts are HTML comments, which markdown renders as nothing — so a
  /// half-filled template still reads cleanly in the rendered doc.
  function changeRequestTemplate(target) {
    const what =
      target === "plan"
        ? "What to change in the plan"
        : "What to change";
    return [
      `## ${what}`,
      "",
      "<!-- Be specific: the behaviour or code that must end up different. -->",
      "",
      "## Why",
      "",
      "<!-- The reasoning. This is what lets the agent make the right call on the",
      "     details you did not spell out. -->",
      "",
      "## Out of scope",
      "",
      "<!-- Anything it should NOT touch this round. -->",
      "",
    ].join("\n");
  }

  /// The dialog's opening line — the answer to "what do I write here, and
  /// must I write anything?", adapting to what the round already carries.
  /// The plumbing (review.md, iteration N) lives on a dim second line:
  /// humans decide with purpose, not file names.
  function composerIntro(target, openCount) {
    if (target === "plan") {
      return "Describe what should change in the plan. This becomes the agent's instructions for the next revision round.";
    }
    if (openCount === 1) {
      return "Your diff comment below is the work order for the next agent round — you can send it as is. Add a note only if it needs framing: priorities, context, what's out of scope.";
    }
    if (openCount > 1) {
      return `Your ${openCount} diff comments below are the work order for the next agent round — you can send them as is. Add a note only if they need framing: priorities, what ties them together, what's out of scope.`;
    }
    return "Describe what should change and why. This becomes the agent's instructions for the next round.";
  }

  /// Caption over the note field — it says "optional" out loud when the
  /// comments already carry the work, which is the answer to the blank
  /// intimidating textarea.
  function noteCaption(target, openCount) {
    return target !== "plan" && openCount > 0 ? "Note — optional" : "Note";
  }

  /// The submit button names its consequence and tracks the After-recording
  /// choice — the moment of commitment is where the outcome must be visible.
  function submitLabel(launchNow) {
    return launchNow ? "Record & launch agent" : "Record round";
  }

  /// Placeholder shown in an empty composer — the shape of a good request,
  /// without occupying the field.
  function composerPlaceholder(target, openCount) {
    if (target === "plan") {
      return "What should change in the plan, and why?\n\nMarkdown. This becomes the agent's instructions for the next round.";
    }
    if (openCount > 0) {
      return (
        "Optional framing for the comments below — what ties them together, what to\n" +
        "prioritise, what to leave alone.\n\n" +
        "Markdown. This becomes the agent's instructions for the next round."
      );
    }
    return "What should change, and why?\n\nMarkdown. This becomes the agent's instructions for the next round.";
  }

  /// A reviewer's confidence level as clash spells it — `FindingConfidence`
  /// in the Rust domain: absent is "", anything unrecognized is "unknown".
  /// Contract: docs/workflows.md → Finding confidence.
  function normalizeConfidence(raw) {
    if (raw == null) return "";
    const s = String(raw).trim().toLowerCase();
    if (!s) return "";
    if (s === "med") return "medium";
    return ["high", "medium", "low"].includes(s) ? s : "unknown";
  }

  /// An annotation's confidence as `{ level, basis }`, or null for a human
  /// comment. An agent finding without one reads `unknown`, so a reviewer that
  /// skipped the rating shows it instead of looking like a person's note.
  function annotationConfidence(a) {
    const level = normalizeConfidence(a && a.confidence);
    if (!level) {
      return a && a.author === "agent" ? { level: "unknown", basis: "the reviewer gave none" } : null;
    }
    return { level, basis: String((a && a.confidenceBasis) || "").trim() };
  }

  /// The text after an agent-review.md `**Confidence:**` marker —
  /// `high — traced the caller` — as `{ level, basis }`, or null.
  function parseConfidenceText(text) {
    const m = /^[\s*`]*([A-Za-z]+)[*`]*\s*[—–:-]?\s*(.*)$/s.exec(String(text || ""));
    if (!m) return null;
    const level = normalizeConfidence(m[1]);
    return level ? { level, basis: (m[2] || "").replace(/\s+/g, " ").trim() } : null;
  }

  /// How many findings of a round's text sit at each confidence level, from
  /// its `**Confidence:**` lines. All zero for a round written before them.
  function findingConfidenceCounts(text) {
    const counts = { high: 0, medium: 0, low: 0, unknown: 0 };
    const re = /\*\*Confidence:\*\*([^\n]*)/gi;
    let m;
    while ((m = re.exec(String(text || "")))) {
      const c = parseConfidenceText(m[1]);
      counts[c ? c.level : "unknown"] += 1;
    }
    return counts;
  }

  /// `2 high · 1 low` — the non-zero levels, strongest first; "" when none.
  function confidenceTally(counts) {
    return ["high", "medium", "low", "unknown"]
      .filter((k) => counts && counts[k] > 0)
      .map((k) => `${counts[k]} ${k}`)
      .join(" · ");
  }

  /// clash's finding grades, most severe first — the scale every reviewer skill
  /// writes (`clash-pr-review` → *What "review" means here*, `clash-drift-review`
  /// → *Grade*). Contract: docs/workflows.md → Finding grades.
  const GRADES = {
    fix: { label: "Fix", dot: "🔴", hint: "fix it before this ships" },
    decide: { label: "Decide", dot: "🟠", hint: "needs a call: accept it or change it" },
    cover: { label: "Cover", dot: "🔵", hint: "add the missing test, doc or case" },
    tidy: { label: "Tidy", dot: "⚪", hint: "polish, no behaviour change" },
    agreed: { label: "Agreed", dot: "🟢", hint: "a deliberate deviation; the plan is stale" },
    fine: { label: "Fine", dot: "⚪", hint: "a deviation with no consequence" },
  };
  /// Words earlier rounds wrote, read as the grade that replaced them.
  const OLD_GRADES = {
    blocker: "fix",
    risk: "decide",
    gap: "cover",
    nit: "tidy",
    issue: "fix",
    intended: "agreed",
    benign: "fine",
  };

  /// The grade an agent finding opens with — `FIX — …`, a drift entry's
  /// `DRIFT · MISSING · FIX — …`, either with a dot — as `{ grade, label, dot,
  /// hint, tags, text }`: `tags` are the words before it (`["drift",
  /// "missing"]`), `text` the body after its dash. Null when it opens with none.
  function findingGrade(body) {
    const m = /^\s*((?:[A-Za-z]+\s*·\s*)*)(?:[🔴🟠🔵⚪🟢]\s*)?([A-Za-z]+)(?:\s*\[confidence:[^\]]*\])?\s*[—–:-]\s*([\s\S]*)$/u.exec(
      String(body || "")
    );
    if (!m) return null;
    const word = m[2].toLowerCase();
    const grade = GRADES[word] ? word : OLD_GRADES[word];
    if (!grade) return null;
    const tags = m[1]
      .split("·")
      .map((t) => t.trim().toLowerCase())
      .filter(Boolean);
    return { grade, ...GRADES[grade], tags, text: m[3].trim() };
  }

  /// Badge text and tooltip for a confidence, shared by every view that shows one.
  function confidenceLabel(level) {
    return level === "unknown" ? "confidence ?" : `${level} confidence`;
  }
  function confidenceTooltip(c) {
    if (!c) return "";
    const head = `Reviewer confidence: ${c.level}`;
    return c.basis ? `${head} — ${c.basis}` : `${head} (no basis given)`;
  }

  /// The open annotations as a markdown list, matching how
  /// `append_review_iteration` will render them into `review.md`
  /// (`annotation_digest_line` in Rust, confidence suffix included).
  ///
  /// Shown read-only beside the composer: the count alone ("3 comments will be
  /// sent") tells you nothing about whether your note duplicates them.
  function annotationsMarkdown(annotations) {
    if (!Array.isArray(annotations) || !annotations.length) return "";
    return annotations
      .map((a) => {
        const file = a && a.file ? String(a.file) : "?";
        const line = a && (a.line || a.line === 0) ? a.line : "?";
        const body = a && a.body ? String(a.body).trim() : "";
        const c = annotationConfidence(a);
        const tag = c ? ` [confidence: ${c.level}${c.basis ? ` — ${c.basis}` : ""}]` : "";
        return `- \`${file}:${line}\` — ${body}${tag}`;
      })
      .join("\n");
  }

  /// Whether a change request can be sent.
  ///
  /// A round with neither a note nor a single annotation gives the agent nothing
  /// to act on; it would burn a session and come back unchanged. `reason` is the
  /// message to show, so the caller never invents its own wording.
  function canSubmitChangeRequest({ note = "", openCount = 0, target = "diff" } = {}) {
    if (note.trim()) return { ok: true, reason: null };
    if (target !== "plan" && openCount > 0) return { ok: true, reason: null };
    return {
      ok: false,
      reason:
        target === "plan"
          ? "Describe what should change in the plan — the agent needs something to act on."
          : "Add at least one diff comment or a note — the agent needs something to act on.",
    };
  }

  /// Draft key for an item. Drafts are per item, so two items being reviewed in
  /// parallel don't share one buffer.
  function draftKey(project, slug) {
    return `${project}/${slug}`;
  }

  /// Every `## Review <n>` round of agent-review.md, in file order:
  /// `{ index, round, target, heading }`. Drives the composer's round picker,
  /// so a change request can pull findings from ANY round, not just the latest.
  ///
  /// `index` is the identity used for lookups, not `round`: round numbers
  /// restart per target, so "Review 1" appears once for the plan and once for
  /// the diff, and a by-number lookup would silently take the wrong one.
  /// Which lines sit inside a fenced code block: a round that quotes plan
  /// text holds `## ` lines that are not headings. Mirrors `fenced_lines` in
  /// application::workflow.
  function fencedLines(lines) {
    let open = null;
    return lines.map((l) => {
      const m = /^\s*(`{3,}|~{3,})(.*)$/.exec(l);
      if (open) {
        if (m && m[1][0] === open[0] && m[1].length >= open.length && !m[2].trim()) open = null;
        return true;
      }
      if (m) open = m[1];
      return !!m;
    });
  }

  /// A round heading, read as `round_starts`/`parse_round` in
  /// application::workflow do: the first word after `## Review ` is the
  /// round, trailing letters dropped (`2a` is round 2).
  const ROUND_HEADING = /^## Review +(\S+)\s*(.*)$/;

  function agentReviewRounds(md) {
    const out = [];
    const lines = String(md || "").split("\n");
    const fenced = fencedLines(lines);
    for (let i = 0; i < lines.length; i++) {
      const m = fenced[i] ? null : ROUND_HEADING.exec(lines[i]);
      const num = m ? m[1].replace(/\D+$/, "") : "";
      if (!/^\d+$/.test(num)) continue;
      const heading = m[2].replace(/^[—–\-:]+/, "").trim();
      const target = (heading.split(/[·\s]+/)[0] || "").toLowerCase();
      out.push({ index: out.length, round: Number(num), target, heading });
    }
    return out;
  }

  /// Human label for one round: the phase it belongs to and its number within
  /// that phase. "Round 1" on its own is ambiguous now that numbers restart.
  function roundLabel(r) {
    const n = (r && r.round) || 1;
    const t = (r && r.target) || "";
    if (t === "plan") return `Plan review ${n}`;
    if (t === "diff") return `Code review ${n}`;
    // Both explainer targets, under their current and original spellings:
    // naming only one left plan explanations reading as "Review 3", a label
    // that says a judgement was made when none was.
    if (t === "explain-diff" || t === "structure") return `Changes explained ${n}`;
    if (t === "explain-plan" || t === "blueprint") return `Plan explained ${n}`;
    // A drift round judges, so "Review N" would not be a lie — but it would
    // hide which two things were compared, which is the round's whole point.
    if (t === "drift") return `Plan vs changes ${n}`;
    if (t === "self-review") return `PR verdict ${n}`;
    return `Review ${n}`;
  }

  /// One round of agent-review.md, reshaped as change-request material — what
  /// "Insert round N findings" pastes into the composer. This is the bridge
  /// from a review round to applied work: the note is the next round's
  /// prompt, so the findings must be able to become that note without
  /// retyping.
  ///
  /// Subsections that are records rather than instructions are dropped:
  /// `### Published` (what left the machine), `### Fixed in this round`
  /// (already done), `### Dismissed in triage` (explicitly not work).
  /// Returns `{ round, text }`, or null when the round doesn't exist or has
  /// nothing usable. When several sections share the number (should not
  /// happen), the last one wins — same rule as the latest-round parser.
  function roundFindingsAt(md, index) {
    const lines = String(md || "").split("\n");
    const fenced = fencedLines(lines);
    let start = -1;
    let seen = -1;
    for (let i = 0; i < lines.length; i++) {
      if (fenced[i] || !ROUND_HEADING.test(lines[i])) continue;
      seen += 1;
      if (seen === index) {
        start = i;
        break;
      }
    }
    if (start < 0) return null;
    let end = lines.length;
    for (let i = start + 1; i < lines.length; i++) {
      if (!fenced[i] && /^## /.test(lines[i])) {
        end = i;
        break;
      }
    }
    const OMIT = new Set([
      "### Published",
      "### Fixed in this round",
      "### Dismissed in triage",
      // A drift round's records. `Agreed` and `Fine` (`Intended deviations`
      // and `Benign` in older rounds) are divergences it graded as *fine* —
      // pasting them into the note would ask an executor to undo the thing
      // the round just approved. `Plan amendments needed` is work an executor
      // may not do at all: it never writes plan.md, so the remedy there is
      // ↩ Move to… plan-review, and the note would be an instruction with no
      // legal action behind it.
      "### Agreed",
      "### Fine",
      "### Intended deviations",
      "### Benign",
      "### Plan amendments needed",
      // The drift reviewer's own escape hatch for things that are not drift.
      "### Noticed outside the comparison",
      // The self-review's records: how many passes ran, and what the PR's
      // earlier discussion came to. Every discussion item that still needs
      // work is also listed as a graded finding, so pasting this would
      // duplicate it.
      "### Passes",
      "### Prior discussion",
    ]);
    const out = [];
    let skipping = false;
    for (const line of lines.slice(start + 1, end)) {
      // A heading may carry its grade's dot (`### 🟢 Agreed`).
      if (/^###? /.test(line)) skipping = OMIT.has(line.trim().replace(/^(###?)\s+[🔴🟠🔵⚪🟢]\s*/u, "$1 "));
      if (!skipping) out.push(line);
    }
    const text = out.join("\n").replace(/\n{3,}/g, "\n\n").trim();
    const meta = agentReviewRounds(md)[index] || {};
    return text ? { index, round: meta.round || 0, target: meta.target || "", text } : null;
  }

  /// Explainer targets under their current and original spellings.
  const EXPLAIN_TARGETS = new Set(["explain-diff", "explain-plan", "structure", "blueprint"]);

  /// The latest *judging* round's findings — the last section that is not an
  /// explanation. Mirrors `latest_agent_review`: an explainer runs alongside
  /// the reviewers and lands whenever it finishes, so the last section of the
  /// file is routinely one with no findings in it, while the round being
  /// applied is always the latest review.
  function latestAgentRoundFindings(md) {
    const judged = agentReviewRounds(md).filter((r) => !EXPLAIN_TARGETS.has(r.target));
    if (!judged.length) return null;
    return roundFindingsAt(md, judged[judged.length - 1].index);
  }

  /// The executor phase a change round runs in — mirrors
  /// `application::workflow::change_round_phase`, which is what clash records
  /// on the item.
  ///
  /// The plan is the artifact at exactly one stage. Everywhere else the change
  /// under review is code, and the round that applies the note is an
  /// `implement` round. Launching `revise` there left the agent to decide from
  /// the note's wording — and a note about a design mistake reads as being
  /// about the plan, so it rewrote `plan.md` and handed the item back at
  /// `plan-review` with the code untouched and its draft PR still open.
  function changeRoundPhase(status) {
    return status === "plan-review" ? "revise" : "implement";
  }

  /// The phase to launch for a round clash already decided on: what it wrote
  /// to `meta.phase`, or `fallback` for an item that predates the field.
  ///
  /// Read rather than re-derived because the status cannot answer it:
  /// `changes-requested` says a round is queued without saying which artifact
  /// it is about, and `implementing` is where a plan approval and a code
  /// change round both land.
  function recordedPhase(meta, fallback) {
    const p = String((meta && meta.phase) || "").trim();
    return ["plan", "revise", "implement", "pr"].includes(p) ? p : fallback;
  }

  /// A kept composer draft: `{ text, changes, guidance }`. An older draft
  /// was the note's text alone.
  function draftOf(raw) {
    if (typeof raw === "string") return { text: raw, changes: [], guidance: {} };
    const d = raw || {};
    return {
      text: typeof d.text === "string" ? d.text : "",
      changes: Array.isArray(d.changes) ? d.changes.filter((c) => typeof c === "string" && c.trim()) : [],
      guidance: d.guidance && typeof d.guidance === "object" ? { ...d.guidance } : {},
    };
  }

  /// Is a draft worth keeping (anything typed at all)?
  function draftHasContent(d) {
    const x = draftOf(d);
    return !!(x.text.trim() || x.changes.length || Object.values(x.guidance).some((g) => (g || "").trim()));
  }

  /// The note that lands in `review.md`: the free text, then the change list
  /// (numbered, so the agent can report on each), then any how-to-fix
  /// guidance given on a comment that rides along. Comments themselves are
  /// appended by the backend under `### Open annotations`.
  function composeChangeNote({ text = "", changes = [], guidance = {}, annotations = [] } = {}) {
    const parts = [];
    const body = (text || "").trim();
    if (body) parts.push(body);
    const items = (changes || []).map((c) => (c || "").trim()).filter(Boolean);
    if (items.length) parts.push(`### Changes\n\n${items.map((c, i) => `${i + 1}. ${c}`).join("\n")}`);
    const guided = (annotations || [])
      .map((a) => [a, ((guidance || {})[a.id] || "").trim()])
      .filter(([, g]) => g);
    if (guided.length)
      parts.push(
        `### On the comments\n\n${guided.map(([a, g]) => `- \`${a.file}:${a.line}\` — ${g}`).join("\n")}`
      );
    return parts.join("\n\n");
  }

  /// The comments grouped by file, files and lines in order — the shape the
  /// composer lists them in.
  function groupAnnotationsByFile(annotations) {
    const by = new Map();
    for (const a of annotations || []) {
      const f = (a && a.file) || "(no file)";
      if (!by.has(f)) by.set(f, []);
      by.get(f).push(a);
    }
    return [...by.entries()]
      .sort((x, y) => x[0].localeCompare(y[0]))
      .map(([file, items]) => ({ file, items: items.sort((a, b) => (a.line || 0) - (b.line || 0)) }));
  }

  /// Who wrote a comment, as the composer filters it: `agent` or `you`.
  function annotationAuthor(a) {
    return a && a.author === "agent" ? "agent" : "you";
  }

  /// The comments a filter keeps: `all`, `you` or `agent`.
  function filterAnnotations(annotations, filter) {
    if (filter !== "you" && filter !== "agent") return annotations || [];
    return (annotations || []).filter((a) => annotationAuthor(a) === filter);
  }

  /// One line under the composer saying exactly what will be sent.
  function composerSummary({ text = "", changes = [], included = 0, total = 0, guided = 0 } = {}) {
    const bits = [];
    if ((text || "").trim()) bits.push("your note");
    const n = (changes || []).filter((c) => (c || "").trim()).length;
    if (n) bits.push(`${n} change${n === 1 ? "" : "s"}`);
    if (total) bits.push(`${included} of ${total} comment${total === 1 ? "" : "s"}`);
    if (guided) bits.push(`guidance on ${guided}`);
    const parked = total - included;
    const sends = bits.length ? `Sends ${bits.join(" · ")}` : "Nothing to send yet";
    return parked > 0 ? `${sends} — ${parked} parked for a later round` : sends;
  }

  const api = {
    draftOf,
    draftHasContent,
    composeChangeNote,
    groupAnnotationsByFile,
    annotationAuthor,
    filterAnnotations,
    composerSummary,
    changeRoundPhase,
    recordedPhase,
    changeRequestTemplate,
    composerIntro,
    noteCaption,
    submitLabel,
    composerPlaceholder,
    annotationsMarkdown,
    normalizeConfidence,
    annotationConfidence,
    parseConfidenceText,
    findingConfidenceCounts,
    confidenceTally,
    confidenceLabel,
    confidenceTooltip,
    findingGrade,
    canSubmitChangeRequest,
    draftKey,
    agentReviewRounds,
    roundLabel,
    roundFindingsAt,
    latestAgentRoundFindings,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
