// What Jev thinks about a workflow item, in words — the pure half of the
// item's 🧭 Jev strip and rail card. Jev's answers arrive on `item.jev`
// (`application::jev::advice`): the thresholded picks the recommender acts
// on, plus what it merely leaned to (`nextSpread`, `leanings`), which is
// only ever shown. docs/workflows.md → Jev.
(function () {
  "use strict";

  /// Jev's next-step vocabulary (`application::jev::next_choices`) in words.
  const NEXT_WORDS = {
    apply: "apply the review",
    approve: "approve",
    "plan-review": "review the plan",
    "code-review": "review the code",
    "deep-review": "a deep code review",
    drift: "compare plan vs changes",
    "answer-comments": "answer PR comments",
  };

  /// A risk score's band: 0 trivial … 2 risky (`DEEP_AT` = 1.5).
  const RISK_DEEP_AT = 1.5;
  const riskWord = (r) => (r >= RISK_DEEP_AT ? "risky" : r >= 0.5 ? "moderate" : "trivial");

  const pct = (p) => `${Math.round((p || 0) * 100)}%`;

  /// The rows for `item` (null when Jev has nothing to say):
  /// - `next`: its pick, how sure, and the runners-up;
  /// - `apply`: whether the round waiting to be applied is worth a change
  ///   round, and whether that holds back an automatic apply;
  /// - `risk`: the change's risk and what it does to the review;
  /// - `decisions`: the option each open decision leans to.
  /// `sure` is "at or past the threshold": only sure answers act on anything.
  /// `pending` is `pendingReviewRound(item)`.
  function jevView(item, { pending = null } = {}) {
    const jev = item && item.jev;
    if (!jev) return null;
    const thr = jev.threshold || 0.9;
    const rows = [];

    const spread = (jev.nextSpread || []).filter((s) => NEXT_WORDS[s.label]);
    if (spread.length) {
      const top = spread[0];
      const sure = !!jev.next && jev.next.label === top.label;
      rows.push({
        id: "next",
        title: "Next step",
        value: NEXT_WORDS[top.label],
        p: top.p,
        pct: pct(top.p),
        sure,
        detail: sure ? "sure enough to suggest it, after the agents' own advice" : `not sure (needs ${pct(thr)})`,
        others: spread.slice(1, 3).filter((s) => s.p >= 0.05).map((s) => ({ value: NEXT_WORDS[s.label], pct: pct(s.p) })),
      });
    }

    const key = pending ? `${pending.target}:${pending.round}` : "";
    const worth = key ? (jev.apply || {})[key] : undefined;
    if (typeof worth === "number") {
      const held = (jev.vetoed || []).includes(key);
      const yes = worth >= 0.5;
      const p = yes ? worth : 1 - worth;
      rows.push({
        id: "apply",
        title: `Review r${pending.round}`,
        value: yes ? "worth a change round" : "not worth a change round",
        p,
        pct: pct(p),
        sure: p >= thr,
        detail: held
          ? "holds back the automatic apply — apply it yourself if you disagree"
          : p >= thr
            ? yes
              ? "agrees with applying it"
              : "will hold back an automatic apply"
            : `not sure (needs ${pct(thr)})`,
        held,
      });
    }

    if (typeof jev.risk === "number") {
      const word = riskWord(jev.risk);
      rows.push({
        id: "risk",
        title: "Risk",
        value: word,
        p: null,
        pct: `${jev.risk.toFixed(1)} / 2`,
        sure: true,
        detail: jev.deep ? "a deep code review is suggested" : "a standard code review is enough",
      });
    }

    const open = (item.decisions || []).filter((d) => d.status === "open");
    const leanings = jev.leanings || {};
    const picks = jev.decisions || {};
    const leaned = open
      .map((d) => {
        const l = leanings[d.id] || picks[d.id];
        const o = l && (d.options || []).find((x) => x.key === l.label);
        return o ? { id: d.id, key: o.key, text: o.text || "", pct: pct(l.p), sure: !!picks[d.id] } : null;
      })
      .filter(Boolean);
    if (leaned.length) {
      const sure = leaned.filter((d) => d.sure).length;
      rows.push({
        id: "decisions",
        title: "Decisions",
        value: sure ? `picks for ${sure} of ${open.length}` : `leanings on ${leaned.length} of ${open.length}`,
        p: null,
        pct: "",
        sure: sure > 0,
        detail: sure ? "Take Jev's picks answers them, after you confirm" : `not sure of any (needs ${pct(thr)})`,
        items: leaned,
      });
    }

    if (!rows.length) return null;
    return { rows, askedAt: jev.askedAt || 0, threshold: thr };
  }

  /// The one-line strip: a chip per row, sure ones first.
  function jevStrip(view) {
    if (!view) return [];
    const chip = (r) => {
      const text =
        r.id === "next"
          ? `next: ${r.value} ${r.pct}`
          : r.id === "apply"
            ? `${r.title}: ${r.value === "worth a change round" ? "worth applying" : "not worth applying"} ${r.pct}`
            : r.id === "risk"
              ? `risk: ${r.value}${r.detail.startsWith("a deep") ? " → deep review" : ""}`
              : `decisions: ${r.value}`;
      return { id: r.id, text, sure: r.sure, title: `${r.title}: ${r.value}${r.pct ? ` (${r.pct})` : ""} — ${r.detail}` };
    };
    const chips = view.rows.map(chip);
    return [...chips.filter((c) => c.sure), ...chips.filter((c) => !c.sure)];
  }

  const api = { NEXT_WORDS, jevView, jevStrip };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
