// node --test gui/tests/ — the change-request composer's pure half.
//
// This text becomes the agent's instructions for the next round (review.md's
// latest `## Iteration` section), so the rules about what may be sent and how
// the annotations are summarised are worth pinning.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const {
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
  roundFindingsAt,
  roundLabel,
  latestAgentRoundFindings,
  changeRoundPhase,
  recordedPhase,
} = require("../dist/wf-compose.js");

test("the template carries the three things a change request needs", () => {
  const diff = changeRequestTemplate("diff");
  assert.match(diff, /^## What to change$/m);
  assert.match(diff, /^## Why$/m);
  assert.match(diff, /^## Out of scope$/m);
  // The prompts are HTML comments, so a half-filled template still renders
  // cleanly in review.md.
  assert.match(diff, /<!--/);
});

test("the plan template asks about the plan, not the code", () => {
  const plan = changeRequestTemplate("plan");
  assert.match(plan, /^## What to change in the plan$/m);
  assert.doesNotMatch(plan, /^## What to change$/m);
});

test("the intro answers 'what do I write, and must I?', per scenario", () => {
  // Comments already queued: they ARE the work order, the note is optional —
  // and the dialog must say so instead of presenting a blank required-looking
  // field.
  const withComments = composerIntro("diff", 3);
  assert.match(withComments, /3 diff comments below are the work order/);
  assert.match(withComments, /send them as is/);
  assert.match(composerIntro("diff", 1), /send it as is/);
  // No comments: the note is the round.
  assert.match(composerIntro("diff", 0), /Describe what should change and why/);
  // A plan round is always prose.
  assert.match(composerIntro("plan", 5), /change in the plan/);
});

test("the note caption says 'optional' exactly when comments carry the work", () => {
  assert.equal(noteCaption("diff", 2), "Note — optional");
  assert.equal(noteCaption("diff", 0), "Note");
  // Plan rounds require a note whatever the diff comments say.
  assert.equal(noteCaption("plan", 5), "Note");
});

test("the submit button names its consequence", () => {
  assert.equal(submitLabel(false), "Record round");
  assert.equal(submitLabel(true), "Record & launch agent");
});

test("the placeholder tells you it is markdown and where it goes", () => {
  for (const target of ["plan", "diff"]) {
    const text = composerPlaceholder(target, 0);
    assert.match(text, /[Mm]arkdown/);
    assert.match(text, /next round/);
  }
});

test("with open comments the placeholder asks for framing, not a restatement", () => {
  const withOpen = composerPlaceholder("diff", 3);
  assert.match(withOpen, /framing/);
  // Without any, it has to ask for the substance instead.
  assert.match(composerPlaceholder("diff", 0), /What should change/);
});

test("annotations render as the same list review.md will contain", () => {
  const md = annotationsMarkdown([
    { file: "src/lib.rs", line: 12, body: "  rename this  " },
    { file: "gui/dist/app.js", line: 400, body: "dead branch" },
  ]);
  assert.equal(
    md,
    "- `src/lib.rs:12` — rename this\n- `gui/dist/app.js:400` — dead branch"
  );
});

test("annotationsMarkdown tolerates junk rather than throwing in a dialog", () => {
  assert.equal(annotationsMarkdown([]), "");
  assert.equal(annotationsMarkdown(null), "");
  assert.equal(annotationsMarkdown(undefined), "");
  // A line of 0 is a real line number, not a missing one.
  assert.equal(annotationsMarkdown([{ file: "a", line: 0, body: "x" }]), "- `a:0` — x");
  assert.equal(annotationsMarkdown([{}]), "- `?:?` — ");
});

test("a round with nothing to act on cannot be sent", () => {
  // Neither a note nor a comment would burn an agent session and come back
  // unchanged.
  const empty = canSubmitChangeRequest({ note: "   ", openCount: 0, target: "diff" });
  assert.equal(empty.ok, false);
  assert.match(empty.reason, /at least one diff comment or a note/);

  // Either one alone is enough.
  assert.equal(canSubmitChangeRequest({ note: "fix it", openCount: 0 }).ok, true);
  assert.equal(canSubmitChangeRequest({ note: "", openCount: 1 }).ok, true);
});

test("a plan round always needs a note — there are no plan annotations", () => {
  const plan = canSubmitChangeRequest({ note: "", openCount: 5, target: "plan" });
  assert.equal(plan.ok, false, "diff comments must not satisfy a plan revision");
  assert.match(plan.reason, /change in the plan/);
  assert.equal(canSubmitChangeRequest({ note: "rethink step 3", target: "plan" }).ok, true);
});

test("canSubmitChangeRequest defaults to refusing an empty call", () => {
  assert.equal(canSubmitChangeRequest().ok, false);
});

test("drafts are keyed per item so parallel reviews don't share a buffer", () => {
  assert.equal(draftKey("clash", "thing"), "clash/thing");
  assert.notEqual(draftKey("a", "x"), draftKey("b", "x"));
});

test("insert-findings takes the LAST round, minus the record-keeping tails", () => {
  const md = [
    "## Review 1 — plan · deep · 2026-08-01",
    "",
    "**Verdict:** 2 blockers",
    "",
    "### 🔴 Fix",
    "1. `src/a.rs:3` — old finding",
    "",
    "## Review 2 — diff · deep · 2026-08-05",
    "",
    "**Verdict:** 1 to fix, 1 to decide",
    "",
    "### 🔴 Fix",
    "1. `src/auth.rs:42` — timing leak",
    "",
    "### Dismissed in triage",
    "- `src/watch.rs:88` — human: known and accepted.",
    "",
    "### Fixed in this round",
    "- `src/lib.rs` — removed unused import",
    "",
    "### Published",
    "- Posted 2 line comments to PR #41",
  ].join("\n");
  const got = latestAgentRoundFindings(md);
  assert.equal(got.round, 2);
  // The findings and verdict survive…
  assert.match(got.text, /timing leak/);
  assert.match(got.text, /\*\*Verdict:\*\*/);
  // …the earlier round and the record-keeping subsections do not: Published is
  // what left the machine, Fixed is already done, Dismissed is explicitly not
  // work — none of them is an instruction for the next round.
  assert.doesNotMatch(got.text, /old finding/);
  assert.doesNotMatch(got.text, /Published|Posted 2 line/);
  assert.doesNotMatch(got.text, /removed unused import/);
  assert.doesNotMatch(got.text, /known and accepted/);
});

test("insert-findings has nothing to offer without a round", () => {
  assert.equal(latestAgentRoundFindings(""), null);
  assert.equal(latestAgentRoundFindings(null), null);
  assert.equal(latestAgentRoundFindings("# notes\nno rounds here"), null);
  // A round that is ONLY record-keeping yields null, not an empty paste.
  const onlyPublished = "## Review 3 — diff\n### Published\n- Nothing — local round.";
  assert.equal(latestAgentRoundFindings(onlyPublished), null);
});

test("every round is listed and individually insertable, not just the latest", () => {
  const md = [
    "## Review 1 — plan · deep · 2026-08-01",
    "",
    "1. `src/a.rs:3` — split the module",
    "",
    "## Review 2 — diff · deep · 2026-08-05",
    "",
    "1. `src/auth.rs:42` — timing leak",
  ].join("\n");
  assert.deepEqual(agentReviewRounds(md), [
    { index: 0, round: 1, target: "plan", heading: "plan · deep · 2026-08-01" },
    { index: 1, round: 2, target: "diff", heading: "diff · deep · 2026-08-05" },
  ]);
  // A later round landing does not orphan the earlier one's findings.
  assert.match(roundFindingsAt(md, 0).text, /split the module/);
  assert.doesNotMatch(roundFindingsAt(md, 0).text, /timing leak/);
  assert.match(roundFindingsAt(md, 1).text, /timing leak/);
  assert.equal(roundFindingsAt(md, 7), null);
  assert.deepEqual(agentReviewRounds(""), []);
});

test("a round is looked up by position, because its number is not unique", () => {
  // Numbers restart per phase, so "Review 1" names a plan round *and* a code
  // round in the same file. A by-number lookup silently took the last match.
  const md = [
    "## Review 1 — plan · standard · d",
    "",
    "1. plan finding",
    "",
    "## Review 1 — diff · deep · d",
    "",
    "1. code finding",
  ].join("\n");
  const rounds = agentReviewRounds(md);
  assert.deepEqual(
    rounds.map((r) => [r.index, r.round, r.target]),
    [
      [0, 1, "plan"],
      [1, 1, "diff"],
    ]
  );
  assert.match(roundFindingsAt(md, 0).text, /plan finding/);
  assert.match(roundFindingsAt(md, 1).text, /code finding/);
  // Each result carries what it is, so a caller never has to re-derive it.
  assert.equal(roundFindingsAt(md, 1).target, "diff");
  assert.equal(roundFindingsAt(md, 1).round, 1);
  // The latest is the last section, which needs no number at all.
  assert.match(latestAgentRoundFindings(md).text, /code finding/);
});

test("a round's label names its phase, since the number alone cannot", () => {
  assert.equal(roundLabel({ round: 2, target: "plan" }), "Plan review 2");
  assert.equal(roundLabel({ round: 1, target: "diff" }), "Code review 1");
  // Both explainer targets have a label of their own. Naming only one left
  // plan explanations reading as "Review 3" — a label claiming a judgement
  // nobody made.
  assert.equal(roundLabel({ round: 3, target: "explain-diff" }), "Changes explained 3");
  assert.equal(roundLabel({ round: 1, target: "explain-plan" }), "Plan explained 1");
  // …under their original spellings too: those headings are already on disk.
  assert.equal(roundLabel({ round: 3, target: "structure" }), "Changes explained 3");
  assert.equal(roundLabel({ round: 1, target: "blueprint" }), "Plan explained 1");
  // The drift round judges, so "Review 2" would not be a lie — but it would
  // hide which two things were compared, which is the round's whole point.
  assert.equal(roundLabel({ round: 2, target: "drift" }), "Plan vs changes 2");
  assert.equal(roundLabel({ round: 3, target: "self-review" }), "PR verdict 3");
  // An unlabelled round (a report predating the target in its heading) still
  // reads sensibly rather than claiming a phase it never named.
  assert.equal(roundLabel({ round: 4, target: "" }), "Review 4");
  assert.equal(roundLabel(null), "Review 1");
  // Every target clash can write into a heading has a label of its own —
  // falling through to the generic one is what made plan explanations read
  // as judgements.
  for (const t of ["plan", "diff", "explain-plan", "explain-diff", "drift"]) {
    assert.notEqual(
      roundLabel({ round: 1, target: t }),
      "Review 1",
      `${t} has no label of its own`
    );
  }
});

test("the browser branch publishes every name app.js calls", () => {
  // app.js is a plain script that reads these off `window`, so a rename here
  // (or a missing `<script>` tag) fails at click time, not at boot — the
  // frontend logs a clean "booted" line and the button just throws. This is the
  // cheapest way to catch it without a DOM.
  const fs = require("node:fs");
  const path = require("node:path");
  const vm = require("node:vm");

  const src = fs.readFileSync(path.join(__dirname, "..", "dist", "wf-compose.js"), "utf8");
  const win = {};
  // No `module` in scope → the IIFE takes its browser branch.
  vm.runInNewContext(src, { window: win });

  const app = fs.readFileSync(path.join(__dirname, "..", "dist", "app.js"), "utf8");
  const used = [
    "changeRequestTemplate",
    "composerIntro",
    "noteCaption",
    "submitLabel",
    "composerPlaceholder",
    "annotationsMarkdown",
    "canSubmitChangeRequest",
    "draftKey",
    "agentReviewRounds",
    "roundFindingsAt",
    "roundLabel",
    "annotationConfidence",
    "parseConfidenceText",
    "findingConfidenceCounts",
    "confidenceTally",
    "confidenceLabel",
    "confidenceTooltip",
  ];
  for (const name of used) {
    assert.equal(typeof win[name], "function", `${name} must be on window`);
    assert.ok(app.includes(name), `app.js is expected to use ${name}`);
  }

  // And the script is actually loaded before app.js.
  const html = fs.readFileSync(path.join(__dirname, "..", "dist", "index.html"), "utf8");
  assert.ok(
    html.indexOf("wf-compose.js") < html.indexOf("app.js"),
    "wf-compose.js must be loaded before app.js"
  );
});

test("a drift round's approved divergences never become work", () => {
  // The dangerous direction: `roundFindingsAt` feeds the change-request note,
  // which is the executor's prompt. A drift round grades most of what it
  // finds as *fine*, so pasting those sections in would ask an agent to undo
  // exactly what the round approved — and the plan-amendment section names
  // work an executor is not allowed to do at all (it never writes plan.md).
  const md = [
    "## Review 1 — drift · deep · 2026-09-22 10:00",
    "",
    "**Verdict:** 1 issue",
    "",
    "**Apply:** yes — the env override is missing",
    "",
    "### Issues",
    "1. `src/config/layers.rs:88` — MISSING: the env override is not implemented.",
    "",
    "### Intended deviations",
    "2. reused `comment()` instead of a new trait method — authorized.",
    "",
    "### Benign",
    "3. helper moved to its own file.",
    "",
    "### Plan amendments needed",
    "- §Layering still describes a trait method that was deliberately not added.",
    "",
    "### Noticed outside the comparison",
    "- an unrelated unwrap in `git.rs` — worth a code review.",
    "",
    "### Published",
    "- Nothing — local round by request.",
    "",
  ].join("\n");

  const f = latestAgentRoundFindings(md);
  assert.equal(f.target, "drift");
  // The one section that IS work survives.
  assert.match(f.text, /the env override is not implemented/);
  // Everything the round approved, deferred or merely noted does not.
  for (const gone of [
    "Intended deviations",
    "authorized",
    "Benign",
    "helper moved",
    "Plan amendments needed",
    "deliberately not added",
    "Noticed outside the comparison",
    "unrelated unwrap",
    "local round by request",
  ]) {
    assert.ok(!f.text.includes(gone), `"${gone}" must not reach the executor`);
  }
});

test("a change round's phase follows the stage it was requested at", () => {
  // The one stage where the plan is the artifact.
  assert.equal(changeRoundPhase("plan-review"), "revise");
  // Everywhere a change is already built, the round is a code round. Sending
  // `revise` here let the agent decide from the note's wording, and a note
  // about a design mistake reads as being about the plan: it rewrote plan.md
  // and handed the item back at plan-review with its draft PR untouched.
  for (const st of ["diff-review", "pr-draft", "pr-ready"]) {
    assert.equal(changeRoundPhase(st), "implement", st);
  }
});

test("a recorded phase is read back, and an item without one keeps its old behaviour", () => {
  assert.equal(recordedPhase({ phase: "implement" }, "revise"), "implement");
  assert.equal(recordedPhase({ phase: " plan " }, "revise"), "plan");
  // Items written before the field exists, and anything unrecognizable — a
  // phase clash never launches must not reach the kickoff prompt.
  assert.equal(recordedPhase({}, "revise"), "revise");
  assert.equal(recordedPhase({ phase: "" }, "implement"), "implement");
  assert.equal(recordedPhase({ phase: "reviewing" }, "revise"), "revise");
  assert.equal(recordedPhase(null, "plan"), "plan");
});

test("the latest findings skip an explanation that landed after the review", () => {
  // An explainer runs beside a review and finishes whenever it does.
  const md = [
    "## Review 2 — diff · deep · d",
    "",
    "**Verdict:** two bugs",
    "",
    "## Review 1 — explain-plan · standard · d",
    "",
    "**Verdict:** the shape",
  ].join("\n");
  const got = latestAgentRoundFindings(md);
  assert.equal(got.round, 2);
  assert.match(got.text, /two bugs/);
  assert.doesNotMatch(got.text, /the shape/);
  assert.equal(latestAgentRoundFindings("## Review 1 — structure\n\n**Verdict:** x\n"), null);
});

test("a self-review's records are not pasted as findings", () => {
  const md = [
    "## Review 1 — self-review · deep · 2026-10-07 10:00",
    "**Verdict:** REQUEST CHANGES — one claimed fix is not in the code",
    "### Passes",
    "| 1 | breadth | 3 |",
    "### 🔴 Fix",
    "1. `src/auth.rs:42` — still `==` (raised by @alice)",
    "### Prior discussion",
    "- 3 threads: 1 claimed fixed but not (→ finding 1)",
    "### Published",
    "- PR #4: COMMENT review",
  ].join("\n");
  const f = roundFindingsAt(md, 0);
  assert.match(f.text, /still `==`/);
  assert.doesNotMatch(f.text, /breadth/);
  assert.doesNotMatch(f.text, /3 threads/);
  assert.doesNotMatch(f.text, /COMMENT review/);
});

// ── Finding confidence ────────────────────────────────────────────────

test("confidence levels normalize like the Rust domain: absent, known, unknown", () => {
  assert.equal(normalizeConfidence(undefined), "");
  assert.equal(normalizeConfidence(null), "");
  assert.equal(normalizeConfidence("  "), "");
  assert.equal(normalizeConfidence("High"), "high");
  assert.equal(normalizeConfidence("med"), "medium");
  assert.equal(normalizeConfidence("low"), "low");
  assert.equal(normalizeConfidence("very sure"), "unknown");
  assert.equal(normalizeConfidence(3), "unknown");
});

test("an annotation's confidence comes with its basis; a human comment has none", () => {
  assert.equal(annotationConfidence({ body: "x" }), null);
  assert.equal(annotationConfidence(null), null);
  assert.equal(annotationConfidence({ author: "human", body: "x" }), null);
  assert.deepEqual(annotationConfidence({ author: "agent", body: "x" }), {
    level: "unknown",
    basis: "the reviewer gave none",
  });
  assert.deepEqual(
    annotationConfidence({ confidence: "medium", confidenceBasis: " read the handler " }),
    { level: "medium", basis: "read the handler" }
  );
  assert.deepEqual(annotationConfidence({ confidence: "LOW" }), { level: "low", basis: "" });
});

test("the composer's digest carries confidence exactly like annotation_digest_line", () => {
  // Same strings as the Rust test, so the preview is what review.md will hold.
  const md = annotationsMarkdown([
    { file: "src/auth.rs", line: 42, body: " FIX — timing leak \n" },
    { file: "src/auth.rs", line: 42, body: "FIX — timing leak", confidence: "low" },
    {
      file: "src/auth.rs",
      line: 42,
      body: "FIX — timing leak",
      confidence: "low",
      confidenceBasis: " inferred from naming, not traced ",
    },
  ]).split("\n");
  assert.deepEqual(md, [
    "- `src/auth.rs:42` — FIX — timing leak",
    "- `src/auth.rs:42` — FIX — timing leak [confidence: low]",
    "- `src/auth.rs:42` — FIX — timing leak [confidence: low — inferred from naming, not traced]",
  ]);
});

test("a **Confidence:** marker's text splits into level and basis", () => {
  assert.deepEqual(parseConfidenceText(" high — traced every caller (api.rs:120)"), {
    level: "high",
    basis: "traced every caller (api.rs:120)",
  });
  assert.deepEqual(parseConfidenceText("`medium`: one link\n   not traced"), {
    level: "medium",
    basis: "one link not traced",
  });
  assert.deepEqual(parseConfidenceText(" **low**"), { level: "low", basis: "" });
  assert.equal(parseConfidenceText(""), null);
  assert.equal(parseConfidenceText("   "), null);
});

const CONF_ROUND = [
  "## Review 2 — diff · deep · 2026-10-28 10:00",
  "",
  "**Verdict:** 1 to fix",
  "",
  "**Apply:** yes — the fix is real",
  "",
  "### 🔴 Fix",
  "1. `src/auth.rs:42` — token compared with `==`.",
  "   **Confidence:** high — traced every caller of `check_token`.",
  "",
  "### 🟠 Decide",
  "2. `src/watch.rs:88` — debounce may drop the last event.",
  "   **Confidence:** low — inferred from the timer's name; would need a run to confirm.",
  "3. `src/lib.rs:3` — retry loop unbounded.",
  "   **Confidence:** maybe",
  "",
  "### Published",
  "- Nothing — local round by request.",
].join("\n");

test("round findings keep every finding's confidence line verbatim", () => {
  const found = roundFindingsAt(CONF_ROUND, 0);
  assert.match(found.text, /\*\*Confidence:\*\* high — traced every caller/);
  assert.match(found.text, /\*\*Confidence:\*\* low — inferred from the timer's name/);
  assert.doesNotMatch(found.text, /### Published/);
});

test("a round's confidence tally counts each finding once, unknowns included", () => {
  const counts = findingConfidenceCounts(roundFindingsAt(CONF_ROUND, 0).text);
  assert.deepEqual(counts, { high: 1, medium: 0, low: 1, unknown: 1 });
  assert.equal(confidenceTally(counts), "1 high · 1 low · 1 unknown");
  // A round written before the field: nothing to say, so nothing is said.
  assert.equal(confidenceTally(findingConfidenceCounts("1. `a.rs:1` — x")), "");
  assert.equal(confidenceTally(null), "");
});

test("the badge names the level and its tooltip the evidence", () => {
  assert.equal(confidenceLabel("low"), "low confidence");
  assert.equal(confidenceLabel("unknown"), "confidence ?");
  assert.equal(
    confidenceTooltip({ level: "medium", basis: "read the handler" }),
    "Reviewer confidence: medium — read the handler"
  );
  assert.equal(confidenceTooltip({ level: "high", basis: "" }), "Reviewer confidence: high (no basis given)");
  assert.equal(confidenceTooltip(null), "");
});

const W = require("../dist/wf-compose.js");

test("a draft from before the change list still reads, as its text", () => {
  assert.deepEqual(W.draftOf("fix the flag"), { text: "fix the flag", changes: [], guidance: {} });
  assert.deepEqual(W.draftOf(undefined), { text: "", changes: [], guidance: {} });
  assert.deepEqual(W.draftOf({ text: "a", changes: ["x", " ", 3], guidance: { a1: "g" } }), {
    text: "a",
    changes: ["x"],
    guidance: { a1: "g" },
  });
});

test("a draft is kept only when something was typed", () => {
  assert.equal(W.draftHasContent(""), false);
  assert.equal(W.draftHasContent({ text: "  ", changes: [], guidance: { a1: " " } }), false);
  assert.equal(W.draftHasContent({ changes: ["rename it"] }), true);
  assert.equal(W.draftHasContent({ guidance: { a1: "use the helper" } }), true);
  assert.equal(W.draftHasContent("note"), true);
});

test("the note numbers the changes and names each guided comment", () => {
  const annotations = [
    { id: "a1", file: "src/x.rs", line: 12 },
    { id: "a2", file: "src/y.rs", line: 3 },
  ];
  const note = W.composeChangeNote({
    text: "Tighten the parser.",
    changes: ["Reject empty keys", "  ", "Log the skipped line"],
    guidance: { a1: "reuse parse_key", a2: "  ", parked: "never sent" },
    annotations,
  });
  assert.equal(
    note,
    "Tighten the parser.\n\n### Changes\n\n1. Reject empty keys\n2. Log the skipped line\n\n" +
      "### On the comments\n\n- `src/x.rs:12` — reuse parse_key"
  );
  // Guidance on a comment that is not sent (parked) never reaches the note.
  assert.equal(W.composeChangeNote({ guidance: { a1: "x" }, annotations: [] }), "");
  // A changes-only round is still a note, so it can be submitted.
  assert.match(W.composeChangeNote({ changes: ["one"] }), /^### Changes\n\n1\. one$/);
});

test("comments are grouped by file, files and lines in order", () => {
  const g = W.groupAnnotationsByFile([
    { id: "1", file: "b.rs", line: 9 },
    { id: "2", file: "a.rs", line: 5 },
    { id: "3", file: "b.rs", line: 2 },
    { id: "4" },
  ]);
  assert.deepEqual(
    g.map((x) => [x.file, x.items.map((a) => a.id)]),
    [
      ["(no file)", ["4"]],
      ["a.rs", ["2"]],
      ["b.rs", ["3", "1"]],
    ]
  );
});

test("the author filter splits agent findings from your comments", () => {
  const list = [{ id: "1", author: "agent" }, { id: "2" }, { id: "3", author: "someone" }];
  assert.equal(W.annotationAuthor(list[0]), "agent");
  assert.equal(W.annotationAuthor(list[2]), "you");
  assert.deepEqual(W.filterAnnotations(list, "agent").map((a) => a.id), ["1"]);
  assert.deepEqual(W.filterAnnotations(list, "you").map((a) => a.id), ["2", "3"]);
  assert.equal(W.filterAnnotations(list, "all"), list);
});

test("the summary says what will be sent and what stays parked", () => {
  assert.equal(W.composerSummary({}), "Nothing to send yet");
  assert.equal(
    W.composerSummary({ text: "x", changes: ["a", "b", " "], included: 2, total: 3, guided: 1 }),
    "Sends your note · 2 changes · 2 of 3 comments · guidance on 1 — 1 parked for a later round"
  );
  assert.equal(W.composerSummary({ changes: ["a"] }), "Sends 1 change");
  assert.equal(W.composerSummary({ included: 0, total: 2 }), "Sends 0 of 2 comments — 2 parked for a later round");
});

// The same headings, the same rounds, as `all_agent_reviews` in
// application::workflow (its test `round_headings_read_like_the_gui` uses
// this fixture).
test("round headings are read the way the backend reads them", () => {
  const md = ["## Review 2a — diff · deep", "", "## Review x — plan", "", "## Review 3: plan", ""].join("\n");
  assert.deepEqual(
    agentReviewRounds(md).map((r) => [r.round, r.target]),
    [[2, "diff"], [3, "plan"]]
  );
});

test("a drift round in clash's grades keeps only what to fix or decide", () => {
  const md = [
    "## Review 2 — drift · standard · 2026-12-06 10:00",
    "",
    "**Verdict:** 1 to fix",
    "",
    "### 🔴 Fix",
    "1. `src/config/layers.rs:88` — MISSING: the env override is not implemented.",
    "",
    "### 🟠 Decide",
    "2. the retry cap differs from the plan — the human decides.",
    "",
    "### 🟢 Agreed",
    "3. reused `comment()` — authorized.",
    "",
    "### Fine",
    "4. helper moved to its own file.",
    "",
  ].join("\n");
  const f = latestAgentRoundFindings(md);
  assert.match(f.text, /env override is not implemented/);
  assert.match(f.text, /the human decides/);
  for (const gone of ["Agreed", "authorized", "Fine", "helper moved"]) {
    assert.ok(!f.text.includes(gone), `"${gone}" must not reach the executor`);
  }
});

test("a finding's grade is read from the start of its body, old words included", () => {
  const g = (b) => findingGrade(b);
  assert.deepEqual(
    { grade: g("FIX — timing leak").grade, text: g("FIX — timing leak").text, tags: g("FIX — timing leak").tags },
    { grade: "fix", text: "timing leak", tags: [] }
  );
  const drift = g("DRIFT · MISSING · 🔴 FIX [confidence: high] — env layer gone");
  assert.equal(drift.grade, "fix");
  assert.deepEqual(drift.tags, ["drift", "missing"]);
  assert.equal(drift.text, "env layer gone");
  assert.equal(g("🟠 decide — retry window").grade, "decide");
  assert.equal(g("COVER — no test for the nil case").label, "Cover");
  assert.equal(g("TIDY — rename").dot, "⚪");
  // Earlier rounds' words read as the grade that replaced them.
  for (const [old, now] of [
    ["BLOCKER", "fix"],
    ["RISK", "decide"],
    ["GAP", "cover"],
    ["NIT", "tidy"],
    ["DRIFT · EXTRA · ISSUE", "fix"],
    ["INTENDED", "agreed"],
    ["BENIGN", "fine"],
  ]) {
    assert.equal(g(`${old} — x`).grade, now, old);
  }
  // No grade, no badge: prose that merely starts with a word.
  assert.equal(g("Fixed the typo in the header"), null);
  assert.equal(g("Rename this — it shadows x"), null);
  assert.equal(g(""), null);
});
