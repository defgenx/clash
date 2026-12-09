// node --test gui/tests/ — what the 🧭 Jev strip and rail card say about an
// item: its answers in words, how sure, and what each one does.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const J = require("../dist/wf-jev.js");

const decision = (id, options) => ({ id, status: "open", options: options.map(([key, text]) => ({ key, text })) });

test("every word Jev may answer the next step with has words here", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/jev.rs"), "utf8");
  const body = rust.slice(rust.indexOf("pub fn next_choices"), rust.indexOf("fn choice_question"));
  const labels = [...body.matchAll(/^\s+"([a-z-]+)",$/gm)].map((m) => m[1]);
  assert.ok(labels.includes("apply") && labels.includes("answer-comments"), labels.join(","));
  for (const l of labels) assert.ok(J.NEXT_WORDS[l], `no words for ${l}`);
});

test("Jev's answers read as rows: sure ones say what they do, unsure ones say so", () => {
  const item = {
    decisions: [decision("D1", [["a", "Keep the flag"], ["b", "Drop it"]]), decision("D2", [["a", "Now"], ["b", "Later"]])],
    jev: {
      threshold: 0.7,
      next: { label: "apply", p: 0.83 },
      nextSpread: [{ label: "apply", p: 0.83 }, { label: "answer-comments", p: 0.13 }, { label: "drift", p: 0.01 }],
      apply: { "diff:22": 0.94, "diff:21": 0.1 },
      risk: 1.95,
      deep: true,
      decisions: { D1: { label: "b", p: 1 } },
      leanings: { D1: { label: "b", p: 1 }, D2: { label: "a", p: 0.55 } },
      askedAt: 123,
    },
  };
  const v = J.jevView(item, { pending: { target: "diff", round: 22 } });
  assert.equal(v.askedAt, 123);
  const by = Object.fromEntries(v.rows.map((r) => [r.id, r]));
  assert.deepEqual(Object.keys(by), ["next", "apply", "risk", "decisions"]);
  assert.equal(by.next.value, "apply the review");
  assert.equal(by.next.pct, "83%");
  assert.ok(by.next.sure);
  assert.deepEqual(by.next.others, [{ value: "answer PR comments", pct: "13%" }], "runners-up under 5% are left out");
  assert.equal(by.apply.title, "Review r22", "the round waiting, not an older one");
  assert.equal(by.apply.value, "worth a change round");
  assert.equal(by.apply.pct, "94%");
  assert.equal(by.risk.value, "risky");
  assert.equal(by.risk.detail, "a deep code review is suggested");
  assert.equal(by.decisions.value, "picks for 1 of 2");
  assert.deepEqual(by.decisions.items.map((d) => [d.id, d.key, d.sure]), [["D1", "b", true], ["D2", "a", false]]);
  // The strip: sure chips first.
  const chips = J.jevStrip(v);
  assert.deepEqual(chips.map((c) => c.text), [
    "next: apply the review 83%",
    "Review r22: worth applying 94%",
    "risk: risky → deep review",
    "decisions: picks for 1 of 2",
  ]);
});

test("an unsure Jev is shown dimmed, a confident no says it holds the apply back", () => {
  const v = J.jevView(
    {
      jev: {
        threshold: 0.9,
        nextSpread: [{ label: "apply", p: 0.5 }, { label: "approve", p: 0.41 }],
        apply: { "plan:3": 0.04 },
        vetoed: ["plan:3"],
        risk: 0.2,
      },
    },
    { pending: { target: "plan", round: 3 } }
  );
  const by = Object.fromEntries(v.rows.map((r) => [r.id, r]));
  assert.equal(by.next.sure, false);
  assert.equal(by.next.detail, "not sure (needs 90%)");
  assert.equal(by.apply.value, "not worth a change round");
  assert.equal(by.apply.pct, "96%");
  assert.ok(by.apply.held && /holds back the automatic apply/.test(by.apply.detail));
  assert.equal(by.risk.value, "trivial");
  assert.equal(by.risk.detail, "a standard code review is enough");
  assert.deepEqual(J.jevStrip(v).map((c) => [c.id, c.sure]), [["apply", true], ["risk", true], ["next", false]]);
});

test("nothing to say is no view; an applied round gets no row", () => {
  assert.equal(J.jevView({}), null);
  assert.equal(J.jevView({ jev: { threshold: 0.9 } }), null);
  assert.equal(J.jevView({ jev: { threshold: 0.9, apply: { "diff:1": 0.9 } } }, { pending: null }), null);
  // A leaning on an option the decision no longer has is dropped.
  const v = J.jevView({ decisions: [decision("D1", [["a", "x"]])], jev: { threshold: 0.9, leanings: { D1: { label: "z", p: 0.99 } } } });
  assert.equal(v, null);
});
