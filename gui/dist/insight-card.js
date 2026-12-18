// One suggestion card, drawn the same on the desktop's Insights page and
// the phone's Insights tab. `card` is insights.js `insightCard`; the page
// passes its own handlers (docs/insights.md → The page).
(function () {
  "use strict";

  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  function button(label, cls, onclick) {
    const b = el("button", cls, label);
    b.type = "button";
    b.onclick = () => onclick(b);
    return b;
  }

  /// `on`: `{ act(btn), done(btn), dismiss(btn) }`, each given its button.
  /// `act: null` draws no action button; `actNote` then says why, in place
  /// of what the action does. `dismissLabel`/`dismissTitle`: the page's
  /// words. `locked`: a reason no button may be pressed, as their tooltip.
  function insightCardNode(card, on) {
    const box = el("div", `ins-card kind-${card.kind}`);
    const top = el("div", "ins-card-top");
    const kind = el("span", "ins-kind");
    kind.append(el("span", "ins-kind-glyph", card.glyph), el("span", "", card.kindLabel));
    top.append(kind, el("span", `ins-conf ${card.confidence.id}`, card.confidence.label));
    box.append(top, el("h3", "ins-title", card.title));
    if (card.why) box.append(el("p", "ins-why", card.why));
    const facts = el("div", "ins-facts");
    const fact = (label, text) => {
      const f = el("span", "ins-fact");
      f.append(el("b", "", label), el("span", "", text));
      facts.append(f);
    };
    if (card.evidence.line) fact("Seen", card.evidence.line);
    if (card.saves) fact("Saves", card.saves);
    if (facts.children.length) box.append(facts);
    if (card.evidence.examples.length) {
      const ex = el("details", "ins-examples");
      ex.append(el("summary", "", card.evidence.about ? `What it saw — ${card.evidence.about}` : "What it saw"));
      const ul = el("ul");
      for (const x of card.evidence.examples) ul.append(el("li", "", x));
      ex.append(ul);
      box.append(ex);
    }
    box.append(
      card.action.problem
        ? el("p", "ins-problem", `This one cannot be acted on: ${card.action.problem}. Dismiss it, or mark it done.`)
        : el("p", "ins-does", on.act ? card.action.does : on.actNote || card.action.does)
    );
    const acts = el("div", "ins-acts");
    const go = on.act ? button(card.action.label, "act-btn primary", on.act) : null;
    if (go) {
      go.disabled = !!card.action.problem;
      acts.append(go);
    }
    // The two that retire the card stay together, at the end, when the row wraps.
    const retire = el("span", "ins-acts-end");
    const done = button("Done already", "act-btn", on.done);
    done.title = "You already have this, or did it yourself — it will not be suggested again";
    const dismiss = button(on.dismissLabel || "Dismiss…", "act-btn", on.dismiss);
    dismiss.title = on.dismissTitle || "Not useful — it will not be suggested again. You can say why; the next analysis reads it";
    retire.append(done, dismiss);
    acts.append(retire);
    if (on.locked)
      for (const b of [go, done, dismiss].filter(Boolean)) {
        b.disabled = true;
        b.title = on.locked;
      }
    box.append(acts);
    return box;
  }

  window.insightCardNode = insightCardNode;
})();
