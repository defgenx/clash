/// The next-step strip, and the one owner of which button is primary.
///
/// The per-stage `primary` classes above are the fallback for `assist =
/// off`; otherwise the recommender (wf-next.js) picks among the buttons the
/// bar actually rendered, so the highlight and the strip can never point at
/// something that is not there. Returns the step (autopilot reads it).
/// The live status of the item's recorded agent session, when it is listed.
function wfAgentStatus(item) {
  const sid = item.meta && item.meta.sessionId;
  if (!sid) return "";
  const s = (state.sessions || []).find((x) => x.id === sid || x.id === wfSid(item, sid));
  return s && s.is_running ? String(s.status || "") : "";
}

/// The note the recommender wrote for a suggested ✎ Request changes (a red
/// build, a rebase) — carried on the button as `data-prefill`.
function wfActPrefill(ev) {
  const b = ev && ev.target && ev.target.closest ? ev.target.closest("button") : null;
  return (b && b.dataset.prefill) || "";
}

function wfRenderNextStep(bar, item) {
  // A run in flight is the next step: its strip says where it is and holds
  // its controls, and nothing else is recommended over it.
  if (item.run) {
    bar.prepend(wfRunStrip(item));
    return null;
  }
  // An item with a drive of its own is advised whatever the default says.
  if ((state.wfAssist || "suggest") === "off" && !item.meta.drive) return null;
  const buttons = [...bar.querySelectorAll("button[data-act]")];
  const ctx = wfChecksCtx(item);
  const step = wfNextStep(item, {
    available: new Set(buttons.map((b) => b.dataset.act)),
    passes: ctx.canReview ? new Set(availablePasses(ctx)) : null,
    pending: pendingReviewRound(item),
    prs: itemPrs(item.meta, null, item.prNames),
    hasPlan: ctx.hasPlan,
    agentStatus: wfAgentStatus(item),
    limit: wfAgentLimit(item),
  });
  if (!step) return null;

  const strip = document.createElement("div");
  strip.className = "wf-next";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = runsChecks(item, state.wfAssist) && step.auto ? "Next · autopilot" : "Suggested next";
  const why = document.createElement("span");
  why.className = "wf-next-why";
  why.textContent = step.reason;

  if (step.kind === "check") {
    // The strip IS the before-launch decision: untick a chip and the run
    // shrinks, no dialog. Options… opens the full checklist with this pick.
    for (const b of bar.querySelectorAll("button.primary")) b.classList.remove("primary");
    const sel = recommendedSelection(step, wfStaleExplanations(item));
    const chips = document.createElement("span");
    chips.className = "wf-next-chips";
    const go = document.createElement("button");
    go.className = "wf-next-go primary";
    const picked = () => sel.filter((p) => p.ticked);
    const sync = () => {
      const on = picked();
      go.disabled = !on.length;
      go.textContent =
        on.length === 1 ? `▶ Run ${passLabel(on[0].id, ctx).toLowerCase()}` : `▶ Run ${on.length} checks`;
    };
    for (const p of sel) {
      const chip = document.createElement("button");
      chip.className = "wf-chip";
      const paint = () => {
        chip.classList.toggle("on", p.ticked);
        chip.setAttribute("aria-pressed", String(p.ticked));
        chip.textContent = `${p.ticked ? "✓ " : ""}${passLabel(p.id, ctx)}`;
      };
      chip.title =
        `${p.reason}${p.reason ? " — " : ""}${passBadge(p.id)}` +
        (passPosts(p.id, p.params) ? ". Starts unticked: it posts on GitHub in your name." : "");
      chip.onclick = () => {
        p.ticked = !p.ticked;
        paint();
        sync();
      };
      paint();
      chips.appendChild(chip);
    }
    go.title = "Run the ticked checks as one check run — spends tokens";
    go.onclick = () =>
      busyButton(go, () =>
        wfStartRun(
          item,
          picked().map((p) =>
            passSpec(
              p.id,
              {
                ...p.params,
                prUrls:
                  p.id === "respond" || p.id === "self-review" || p.params.publish === "verdict"
                    ? wfDefaultPrUrls(item, p.id === "respond" ? "respond" : "selfReview")
                    : [],
              },
              ctx
            )
          ),
          {
            interactive: interactiveParam(item.meta.interactionDefault || "ask"),
            // Never inherited from an earlier composer: a one-click run
            // applies nothing nobody ticked. "Options…" has the checkbox.
            autoApply: false,
          }
        )
      );
    const more = document.createElement("button");
    more.className = "wf-next-more";
    more.textContent = "Options…";
    more.title = "Open the checklist with this pick: depth, focus, PRs, how the rounds run";
    more.onclick = () => wfComposeChecks(item, { preselect: picked().map((p) => p.id) });
    sync();
    strip.append(cap, chips, go, more, why);
  } else {
    const target = buttons.find((b) => b.dataset.act === step.id);
    for (const b of bar.querySelectorAll("button.primary")) b.classList.remove("primary");
    target.classList.add("primary", "wf-next-go");
    if (step.params && step.params.prefill) target.dataset.prefill = step.params.prefill;
    // The suggested button moves into the suggestion, beside its reason —
    // the real button, so its handler, busy state and confirmation are the
    // bar's. A copy doubled every label; leaving it in its zone put the one
    // button that matters wherever its zone happened to sit.
    strip.append(cap, why, target);
  }
  if (step.settled.length) {
    const ok = document.createElement("span");
    ok.className = "wf-next-settled";
    ok.textContent = step.settled.map((t) => `✓ ${t}`).join("  ·  ");
    ok.title = "Checked before this suggestion, in order — each one is already settled";
    strip.appendChild(ok);
  }
  bar.prepend(strip);
  return step;
}

const WF_PASS_GLYPH = { queued: "○", launching: "◌", running: "◌", done: "✓", failed: "✕", skipped: "–" };

/// A check run in flight: one chip per pass, the line that says where it is,
/// and every control it needs — the human's decisions *during* the run.
function wfRunStrip(item) {
  const batch = item.run;
  const ctx = wfChecksCtx(item);
  const sum = runSummary(batch, ctx);
  const strip = document.createElement("div");
  strip.className = "wf-next wf-run";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = batch.by === "autopilot" ? "Check run · autopilot" : "Check run";
  const chips = document.createElement("span");
  chips.className = "wf-next-chips";
  for (const r of sum.rows) {
    const chip = document.createElement("span");
    chip.className = `wf-chip state-${r.state}`;
    chip.textContent = `${WF_PASS_GLYPH[r.state] || "?"} ${r.label}`;
    chip.title = r.error ? `${r.state}: ${r.error}` : r.state;
    chips.appendChild(chip);
  }
  const why = document.createElement("span");
  why.className = "wf-next-why";
  why.textContent = sum.text;
  strip.append(cap, chips, why);

  const btn = (label, cls, title, fn) => {
    const b = document.createElement("button");
    b.textContent = label;
    if (cls) b.className = cls;
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    strip.appendChild(b);
    return b;
  };
  const control = (c) => wfRunControl(item, batch.id, c);
  const running = batch.passes.find(
    (p) => p.sessionId && ["launching", "running"].includes(p.state)
  );
  if (running)
    btn("Open session", "", "Open the running check's session", () =>
      openSession(wfSid(item, running.sessionId))
    );
  if (sum.canStop) {
    btn("Skip next", "", `Skip ${sum.next.label.toLowerCase()} — the rest still run`, () =>
      control({ op: "skip", pass: sum.next.index })
    );
    btn("Stop after this one", "", "Let the running check finish, skip the rest", () => control({ op: "stop" }));
  }
  for (const f of sum.failed) {
    btn(`↻ Retry ${f.label.toLowerCase()}`, "primary", f.error || "Launch it again", () =>
      control({ op: "retry", pass: f.index })
    );
    btn(`Skip ${f.label.toLowerCase()}`, "", "Carry on without it", () => control({ op: "skip", pass: f.index }));
  }
  if (sum.apply.state === "pending" && !sum.apply.auto) {
    const n = (sum.apply.keys || []).length;
    btn(
      `↻ Apply ${n === 1 ? "the findings" : `${n} rounds' findings`}`,
      "primary",
      (sum.apply.error ? `The last attempt failed: ${sum.apply.error}. ` : "") +
        "One change round for every round of this run worth applying — you can edit the note first",
      () => wfApplyRun(item.project, item.slug, batch, { human: true })
    );
  }
  if (sum.apply.error) {
    const err = document.createElement("span");
    err.className = "wf-next-settled";
    err.textContent = `apply failed: ${sum.apply.error}`;
    strip.appendChild(err);
  }
  btn("✕", "", "Close this run. A round already running keeps running on its own; nothing is applied.", async () => {
    if (!(await uiConfirm("Close this check run? Rounds already running carry on on their own; nothing is applied.", "Close run")))
      return;
    await control({ op: "dismiss" });
  });
  return strip;
}

/// Render a unified diff as coloured lines. Plans are prose, so this is the
/// plain reader — the code-diff view's annotation machinery would add nothing.
function renderUnifiedDiff(container, text) {
  const pre = document.createElement("pre");
  pre.className = "wf-plan-diff";
  for (const line of String(text || "").split("\n")) {
    const span = document.createElement("span");
    span.textContent = line + "\n";
    if (line.startsWith("+++") || line.startsWith("---")) span.className = "pd-file";
    else if (line.startsWith("@@")) span.className = "pd-hunk";
    else if (line.startsWith("+")) span.className = "pd-add";
    else if (line.startsWith("-")) span.className = "pd-del";
    pre.appendChild(span);
  }
  container.appendChild(pre);
}

/// The Plan tab: the live plan, and a way into its history.
///
/// Deliberately not a version switcher — that is the Revisions tab. What you
/// want nine times out of ten is to read the current plan, and a tab that
/// reopens on the comparison you were studying last week is not that.
async function renderWfPlanView(body, root, item, ts) {
  const { project, slug } = item;
  body.innerHTML = "<p class='hint'>loading plan…</p>";
  let text = "";
  let versions = [];
  try {
    // Listing records the live file as a revision when it has changed, so
    // opening the Plan tab is itself a checkpoint.
    versions = await invoke("list_workflow_plan_versions", { project, slug });
    text = await invoke("get_workflow_doc", { project, slug, doc: "plan.md" });
  } catch (e) {
    body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  body.innerHTML = "";

  const tools = document.createElement("div");
  tools.className = "wf-doc-tools";
  const edit = document.createElement("button");
  edit.className = "icon-btn wide";
  edit.innerHTML = `${svgIcon("pencil", 12)}<span>Edit plan.md</span>`;
  edit.title = "Edit the plan here, in a tab beside this one";
  edit.onclick = () => openFilePreview(`${item.path}/plan.md`, { edit: true });
  tools.appendChild(edit);
  const ext = document.createElement("button");
  ext.className = "icon-btn wide";
  ext.innerHTML = `${svgIcon("external-link", 12)}<span>Open in editor…</span>`;
  ext.title = "Open plan.md in one of your own editors";
  ext.onclick = (ev) =>
    openScratchInEditor(
      { path: `${item.path}/plan.md`, title: `${slug} plan.md` },
      ev.clientX,
      ev.clientY
    );
  tools.appendChild(ext);
  if (versions.length > 1) {
    const link = document.createElement("button");
    link.className = "icon-btn wide";
    link.textContent = `◫ ${versions.length} revisions →`;
    link.title = "Every recorded version of this plan, with a diff between any two";
    link.onclick = () => {
      ts.subView = "revisions";
      ts.planVersion = null;
      ts.planCompare = false;
      ts.planBase = null;
      buildWorkflowView(root, project, slug);
    };
    tools.appendChild(link);
  }
  body.appendChild(tools);

  const md = document.createElement("div");
  md.className = "wf-md";
  if (text.trim()) {
    renderMarkdown(md, text, { agent: true });
    renderMermaidIn(md);
  } else {
    md.innerHTML =
      '<p class="hint">no plan yet — Start planning launches an agent that writes it</p>';
  }
  body.appendChild(md);
}

/// The Revisions tab: one version per applied review round, and the diff
/// between any two.
///
/// The plan loop is review → apply → revise → review again, so "what did that
/// round change" is asked every round; re-reading a whole plan to find three
/// edited paragraphs is how people stop reading it. One version per round is
/// the unit that answers it: an agent saving the plan twice while revising is
/// the same version still being written, and listing both would number the
/// history by accidents of when the file was saved.
async function renderWfRevisionsView(body, root, item, ts) {
  const { project, slug } = item;
  body.innerHTML = "<p class='hint'>loading revisions…</p>";
  let versions = [];
  try {
    versions = await invoke("list_workflow_plan_versions", { project, slug });
  } catch (e) {
    body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  body.innerHTML = "";
  if (!versions.length) {
    body.innerHTML =
      "<p class='hint'>no plan recorded yet — one version is kept per applied review round, starting with the first plan an agent writes</p>";
    return;
  }
  const head = versions.find((v) => v.current) || versions[versions.length - 1];

  // A restored tab can name a revision this item no longer has (a deleted
  // plan-history dir, an older clash) — fall back to the live plan rather than
  // rendering an error where the plan should be.
  if (ts.planVersion != null && !versions.some((v) => v.n === ts.planVersion))
    ts.planVersion = null;
  const selN = ts.planVersion == null ? head.n : ts.planVersion;
  const sel = versions.find((v) => v.n === selN) || head;
  if (ts.planCompare && !planCanCompare(versions, selN)) ts.planCompare = false;
  if (ts.planBase != null && !versions.some((v) => v.n === ts.planBase && v.n < selN))
    ts.planBase = null;
  const base = ts.planBase != null ? ts.planBase : planDiffBase(versions, selN);
  const rerender = () => renderWfRevisionsView(body, root, item, ts);

  const wrap = document.createElement("div");
  wrap.className = "wf-revisions";

  // ── The list: newest first, because that is where you look ──
  const list = document.createElement("div");
  list.className = "wf-rev-list";
  for (const v of [...versions].reverse()) {
    const row = document.createElement("button");
    row.className = "wf-rev-row" + (v.n === selN ? " on" : "");
    row.innerHTML =
      `<span class="wf-rev-n">${planVersionLabel(v)}</span>` +
      `<span class="wf-rev-why">${escapeHtml(v.reason || "changed")}</span>` +
      `<span class="wf-rev-meta dim">${escapeHtml(planVersionCaption(v))}</span>`;
    row.onclick = () => {
      // Picking the newest means "follow the live plan", so it clears the pin
      // rather than freezing on today's number.
      ts.planVersion = v.current ? null : v.n;
      ts.planBase = null;
      rerender();
    };
    list.appendChild(row);
  }
  wrap.appendChild(list);

  // ── The pane: one revision's text, or the diff that produced it ──
  const pane = document.createElement("div");
  pane.className = "wf-rev-pane";
  const bar = document.createElement("div");
  bar.className = "wf-plan-versions";
  bar.appendChild(
    Object.assign(document.createElement("span"), {
      className: "wf-plan-vcaption",
      textContent: planVersionLabel(sel),
    })
  );
  if (planCanCompare(versions, selN)) {
    const cmp = document.createElement("button");
    cmp.className = "icon-btn wide" + (ts.planCompare ? " on" : "");
    cmp.textContent = ts.planCompare ? "◫ Full text" : "⇄ Changes";
    cmp.title = ts.planCompare
      ? "Show this revision's full text"
      : "Show what changed to produce this revision";
    cmp.onclick = () => {
      ts.planCompare = !ts.planCompare;
      rerender();
    };
    bar.appendChild(cmp);
    if (ts.planCompare) {
      bar.appendChild(
        Object.assign(document.createElement("span"), { className: "dim", textContent: "vs" })
      );
      const pick = document.createElement("select");
      pick.className = "wf-plan-base";
      pick.title = "Compare against any earlier revision, not just the previous one";
      for (const v of versions.filter((v) => v.n < selN)) {
        const o = document.createElement("option");
        o.value = String(v.n);
        o.textContent = planVersionLabel(v);
        pick.appendChild(o);
      }
      pick.value = String(base);
      pick.onchange = () => {
        ts.planBase = Number(pick.value);
        rerender();
      };
      bar.appendChild(pick);
    }
  }
  bar.appendChild(Object.assign(document.createElement("span"), { className: "spacer" }));
  pane.appendChild(bar);
  const cap = document.createElement("p");
  cap.className = "wf-plan-caption dim";
  cap.textContent = ts.planCompare
    ? `changes from ${planVersionLabel(versions.find((v) => v.n === base))} to ${planVersionLabel(
        sel
      )}`
    : planVersionCaption(sel);
  pane.appendChild(cap);
  wrap.appendChild(pane);
  body.appendChild(wrap);

  if (ts.planCompare) {
    let text = "";
    try {
      text = await invoke("get_workflow_plan_diff", {
        project,
        slug,
        from: base,
        to: planDiffTo(versions, selN),
      });
    } catch (e) {
      pane.appendChild(
        Object.assign(document.createElement("p"), {
          className: "hint",
          textContent: `plan diff failed: ${e}`,
        })
      );
      return;
    }
    if (!text.trim()) {
      pane.appendChild(
        Object.assign(document.createElement("p"), {
          className: "hint",
          textContent: "no difference between these two revisions",
        })
      );
      return;
    }
    renderUnifiedDiff(pane, text);
    return;
  }

  let text = "";
  try {
    text = sel.current
      ? await invoke("get_workflow_doc", { project, slug, doc: "plan.md" })
      : (await invoke("get_workflow_plan_version", { project, slug, n: sel.n })) || "";
  } catch (e) {
    pane.appendChild(
      Object.assign(document.createElement("p"), {
        className: "hint",
        textContent: `failed: ${e}`,
      })
    );
    return;
  }
  const md = document.createElement("div");
  md.className = "wf-md";
  if (text.trim()) {
    renderMarkdown(md, text, { agent: true });
    renderMermaidIn(md);
  } else {
    md.innerHTML = "<p class=\"hint\">this revision's text is missing from plan-history/</p>";
  }
  pane.appendChild(md);
}

/// Does this explanation exist in any form?
function wfExplainAny(forms) {
  return !!(forms && (forms.md || forms.html));
}

/// Which forms one of the item's document pairs exists in. One accessor
/// because four call sites picking the field themselves is how a new pair
/// ends up rendered by a tab that thinks it has no HTML.
function wfExplainFormsFor(item, which) {
  if (which === "plan") return item.planExplain;
  if (which === "diff") return item.diffExplain;
  if (which === "drift") return item.driftReport;
  return null;
}

/// The files, the caption and the tab label for one document pair, so the
/// renderer below holds no per-pair knowledge of its own.
const WF_DOC_PAIRS = {
  plan: {
    action: "◫ Explain plan",
    md: "explain-plan.md",
    html: "explain-plan.html",
    // The name this document had before the md+html pairs existed. A real
    // file on disk for older items, so the fallback is a filename, not a word
    // this UI still uses anywhere.
    legacy: "blueprint.md",
    caption:
      "What this plan is going to do, drawn before any of it exists — written by the ◫ Explain plan round. It judges nothing and changes nothing but this document.",
  },
  diff: {
    action: "◫ Explain changes",
    md: "explain-diff.md",
    html: "explain-diff.html",
    legacy: "structure.md",
    caption:
      "What this change actually does — written by the ◫ Explain changes round. It judges nothing and changes nothing but this document.",
  },
  drift: {
    action: "⇄ Compare plan vs changes",
    md: "drift.md",
    html: "drift.html",
    // Never had another name.
    legacy: null,
    // The one pair that carries a verdict, so the caption says so: a reader
    // who took this for a third explanation would miss that the problems it
    // lists are already waiting as diff comments.
    caption:
      "The plan against the change built from it — written by the ⇄ Compare plan vs changes round. Unlike the two explanations it judges: every divergence is graded intended, harmless or a problem, and the problems are filed as diff comments you can turn into a fix round.",
  },
};

/// Render one of the item's document pairs: the graphical page or the prose,
/// with a toggle when both exist — at whichever level of its drill-down tree
/// the tab is on (`ts.explainNodes[which]`, empty for the overview).
///
/// The **HTML page** is the agent's own hand-drawn overview — boxes, arrows,
/// the repos and features the work touches — so it is rendered in a sandboxed
/// iframe rather than injected into this document. `sandbox="allow-same-origin"`
/// is the load-bearing pair of choices: no `allow-scripts`, so nothing in the
/// page runs (inline handlers and `<img onerror>` included), and same-origin so
/// this side can measure the content and size the frame to it. Injecting the
/// same markup with `innerHTML` would put generated content in the same DOM as
/// the Tauri bridge. The drill-down controls therefore live outside the frame
/// (`renderWfExplainNav`); a part drawn as `<a href="#node-3">` is followed by
/// watching the frame's fragment, which needs no script inside it.
///
/// The **markdown** form goes through the normal renderer, so its mermaid
/// fences render exactly like every other document's.
/// Tabs whose kept copies are read-only records: a dive from one would
/// write into the live document, not the copy on screen.
const wfFrozenDocView = new WeakMap();

async function renderWfExplainView(body, root, item, ts, which) {
  const { project, slug } = item;
  const pair = WF_DOC_PAIRS[which] || WF_DOC_PAIRS.diff;
  const target = explainTreeTarget(which);
  // A waved item keeps each signed-off wave's changes explanation and plan
  // comparison (`waves/<id>/`); the picker switches between those copies and
  // the current document.
  const kept = wfKeptWaveDocs(item, which);
  ts.docWave = ts.docWave || {};
  if (ts.docWave[which] && !kept.includes(ts.docWave[which])) ts.docWave[which] = "";
  const wave = ts.docWave[which] || "";
  wfFrozenDocView.set(root, wave);

  body.innerHTML = loaderMarkup("Reading the document…");
  // The tree is optional: an explanation written before drill-down existed
  // has no index, and is simply the overview.
  let tree = [];
  try {
    tree = (await invoke("get_workflow_explain_tree", { project, slug, target, wave: wave || null })) || [];
  } catch (_) {
    tree = [];
  }
  ts.explainNodes = ts.explainNodes || {};
  let node = ts.explainNodes[which] || "";
  let level = explainLevel(tree, node);
  // A part nobody has explained yet still has a page: what is already known
  // about it, and the ways to learn more.
  if (node && !level && !wave) {
    const preview = explainPartPreview(tree, node);
    if (preview) return renderWfExplainPartPage(body, root, item, ts, which, target, tree, preview);
  }
  if (node && !level) {
    node = "";
    ts.explainNodes[which] = "";
    level = explainLevel(tree, "");
  }
  // Legacy single-file items report `md` with no `explain-*.md` on disk; the
  // backend reads the old name for the same doc, so the fallback is a name.
  const forms = node
    ? { md: level.md, html: level.html }
    : wave
      ? (item.waveDocs[wave] || {})[which === "diff" ? "diff" : "drift"] || {}
      : wfExplainFormsFor(item, which) || {};
  const mdDoc = node ? `${target}/${node}.md` : pair.md;
  const htmlDoc = node ? `${target}/${node}.html` : pair.html;
  const legacy = node ? null : pair.legacy;
  // The picture is the headline when there is one — that is what it is for.
  // A level may also carry extra views (a request's flow, a lifecycle…),
  // each one more drawing of the same level.
  const views = (level && level.views) || [];
  const view = explainResolveView(ts.explainView, forms, views);
  const viewId = explainViewId(view);
  const drawn = view !== "text";

  let text = "";
  try {
    if (viewId) {
      text = await invoke("get_workflow_explain_node", {
        project,
        slug,
        target,
        node,
        form: "html",
        view: viewId,
        wave: wave || null,
      });
    } else if (node || wave) {
      text = await invoke("get_workflow_explain_node", {
        project,
        slug,
        target,
        node,
        form: view === "graphic" ? "html" : "md",
        wave: wave || null,
      });
    } else {
      text = await invoke("get_workflow_doc", {
        project,
        slug,
        doc: view === "graphic" ? htmlDoc : mdDoc,
      });
      if (view === "text" && !text.trim() && legacy) {
        text = await invoke("get_workflow_doc", { project, slug, doc: legacy });
      }
    }
  } catch (e) {
    body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  body.innerHTML = "";

  // One slim bar, not three stacked rows: the drawing is the content here,
  // and a caption explaining what an explanation is spent a fifth of the
  // pane saying what the tab label already says. It rides the bar's tooltip.
  const bar = document.createElement("div");
  bar.className = "wf-explain-bar";
  bar.title = pair.caption;

  // More than one form: one segmented control (drawing, extra views,
  // write-up), because they answer the same question from different angles
  // and the reader picks. A real control rather than a pill row, since it is
  // the most-used thing on the tab and must show which one is on.
  const tabs = explainViewTabs(forms, views);
  if (tabs.length > 1) {
    const seg = document.createElement("div");
    seg.className = "wf-seg";
    seg.setAttribute("role", "tablist");
    for (const { key, label, hint } of tabs) {
      const b = document.createElement("button");
      b.textContent = label;
      b.title = hint;
      b.setAttribute("role", "tab");
      b.setAttribute("aria-selected", key === view ? "true" : "false");
      if (key === view) b.classList.add("on");
      b.onclick = () => {
        if (key === view) return; // already here: a repaint would only blur
        ts.explainView = key;
        buildWorkflowView(root, project, slug);
      };
      seg.appendChild(b);
    }
    bar.appendChild(seg);
  }
  const picker = wfWaveDocPicker(item, which, kept, wave, (w) => {
    ts.docWave[which] = w;
    ts.explainNodes[which] = "";
    buildWorkflowView(root, project, slug);
  });
  if (picker) bar.appendChild(picker);
  bar.appendChild(Object.assign(document.createElement("span"), { className: "spacer" }));

  // The drawing is the one document read at a glance, so it can take the
  // whole tab: header, pipeline stepper and action bar step aside.
  if (drawn) {
    const zoom = document.createElement("button");
    zoom.className = "icon-btn";
    zoom.textContent = ts.explainBig ? "⤡" : "⤢";
    zoom.title = ts.explainBig
      ? "Back to the item view"
      : "Fill the tab with the drawing — hides the header, the pipeline and the actions";
    zoom.onclick = () => {
      ts.explainBig = !ts.explainBig;
      buildWorkflowView(root, project, slug);
    };
    bar.appendChild(zoom);
  }

  const viewBase = node ? `${target}/${node}` : target;
  const doc = `${wave ? `waves/${wave}/` : ""}${viewId ? `${viewBase}.${viewId}.html` : drawn ? htmlDoc : mdDoc}`;
  const edit = document.createElement("button");
  edit.className = "icon-btn wide";
  edit.innerHTML = `${svgIcon("pencil", 12)}<span>Edit ${doc}</span>`;
  edit.onclick = (ev) =>
    openScratchInEditor(
      { path: `${item.path}/${doc}`, title: `${slug} ${doc}` },
      ev.clientX,
      ev.clientY
    );
  bar.appendChild(edit);
  body.appendChild(bar);

  if (level) body.appendChild(renderWfExplainNav(root, item, ts, which, target, tree, node));

  if (!text.trim()) {
    body.insertAdjacentHTML(
      "beforeend",
      node
        ? `<p class="hint">nothing written for part ${escapeHtml(node)} yet</p>`
        : `<p class="hint">nothing written yet — ${escapeHtml(pair.action)} writes it${
            item.waves && !item.waves.issue && (which === "diff" || which === "drift")
              ? ", one per wave: the waves in review, or the whole project once every wave is signed off"
              : ""
          }</p>`
    );
    return;
  }

  if (drawn) {
    // The frame fills the pane and scrolls its own content. Measuring the
    // page and growing the frame to fit left a short drawing — the fifteen
    // second overview, which is the whole point of the form — as a stamp at
    // the top of an empty tab.
    body.classList.add("wf-body-flush");
    const frame = document.createElement("iframe");
    frame.className = "wf-explain-frame";
    // No allow-scripts: the page is inert markup.
    frame.setAttribute("sandbox", "allow-same-origin");
    const srcdoc = wfExplainFrameDoc(text);
    frame.srcdoc = srcdoc;
    const onPart = level ? (id) => wfExplainActivate(root, item, ts, which, target, tree, id) : null;
    wfGuardExplainFrame(frame, srcdoc, onPart);
    body.appendChild(frame);
    if (level) wfWatchExplainFrame(frame, root, item, ts, which, target, tree);
    return;
  }

  const md = document.createElement("div");
  md.className = "wf-md wf-structure";
  renderMarkdown(md, text, { agent: true });
  renderMermaidIn(md);
  if (level) wfMarkExplainHeadings(md, root, item, ts, which, target, tree, level);
  if (ts.explainScrollTo) {
    const want = ts.explainScrollTo;
    ts.explainScrollTo = null;
    const h = [...md.querySelectorAll("h2, h3")].find((x) => headingPartId(x.textContent) === want);
    if (h) setTimeout(() => h.scrollIntoView({ block: "start" }), 0);
  }
  const heads = [...md.querySelectorAll("h2")];
  if (heads.length > 1) {
    const nav = document.createElement("div");
    nav.className = "wf-round-nav";
    heads.forEach((h) => {
      const chip = document.createElement("button");
      chip.textContent = wfShort(h.textContent || "", 28);
      chip.onclick = () => h.scrollIntoView({ block: "start" });
      nav.appendChild(chip);
    });
    body.appendChild(nav);
  }
  body.appendChild(md);
}

/// The drill-down strip above an explanation: where you are (a breadcrumb
/// back to the overview) and the parts of this level, each one a way down —
/// open when its level exists, a dive when it can be written.
function renderWfExplainNav(root, item, ts, which, target, tree, node) {
  // A part with no level of its own shows its parent's parts, itself marked.
  const own = explainLevel(tree, node);
  const level = own || explainLevel(tree, explainParentOf(node));
  const nav = document.createElement("div");
  nav.className = "wf-explain-nav";

  const crumbs = document.createElement("div");
  crumbs.className = "wf-explain-crumbs";
  const trail = explainBreadcrumb(tree, node);
  trail.forEach((c, i) => {
    if (i) crumbs.appendChild(Object.assign(document.createElement("span"), { textContent: "›" }));
    const b = document.createElement("button");
    b.textContent = c.label;
    if (c.node === node) b.classList.add("on");
    else b.onclick = () => wfExplainGo(root, item, ts, which, c.node);
    crumbs.appendChild(b);
  });
  if (own && level.stale) {
    const stale = document.createElement("button");
    stale.className = "wf-explain-stale";
    stale.textContent = "⟳ out of date — redraw";
    stale.title =
      "This level was drawn before the level above it was redrawn, or from an older plan or commit. It may describe parts that no longer exist.";
    stale.onclick = () => wfDive(item, root, target, [{ id: node, title: level.title }]);
    if (node) crumbs.appendChild(stale);
  }
  nav.appendChild(crumbs);

  const parts = document.createElement("div");
  parts.className = "wf-explain-parts";
  for (const part of level.nodes || []) {
    const st = explainPartState(item, target, part);
    const chip = document.createElement("button");
    chip.className = `wf-explain-part ${st}${part.critical ? " critical" : ""}${part.id === node ? " on" : ""}`;
    const mark = { open: "▸", stale: "⟳", diving: "…", dive: "⊕", none: "" }[st];
    chip.textContent = `${part.critical ? "● " : ""}${part.id} ${part.title || ""}${mark ? ` ${mark}` : ""}`;
    chip.title = [
      part.summary,
      part.critical && part.why ? `Critical: ${part.why}` : "",
      {
        open: "Open this part's own level.",
        stale: "Open this part's level — drawn before the level above was redrawn. ⇧-click to redraw it.",
        diving: "Being explained right now.",
        dive: "Not explained yet — open what is known about it, and explain it deeper from there.",
        none: "Nothing below this part — open what is known about it.",
      }[st],
    ]
      .filter(Boolean)
      .join("\n");
    chip.onclick = (ev) => {
      if (st === "stale" && ev.shiftKey) wfDive(item, root, target, [part]);
      else if (part.id !== node) wfExplainGo(root, item, ts, which, part.id);
    };
    parts.appendChild(chip);
  }
  const critical = criticalToDive(item, target, level);
  if (critical.length) {
    const all = document.createElement("button");
    all.className = "wf-explain-critical";
    all.textContent = `⊕ Explain the critical parts (${critical.length})`;
    all.title = critical.map((p) => `${p.id} ${p.title || ""} — ${p.why || "critical"}`).join("\n");
    all.onclick = () => wfDive(item, root, target, critical);
    parts.appendChild(all);
  }
  if (parts.children.length) nav.appendChild(parts);
  return nav;
}

/// Move the tab to another level of the tree (`""` = the overview).
function wfExplainGo(root, item, ts, which, node) {
  ts.explainNodes = ts.explainNodes || {};
  ts.explainNodes[which] = node || "";
  buildWorkflowView(root, item.project, item.slug);
}

/// A part reached from the drawing or the write-up: open its page.
/// The last part activated and when: a click can reach here twice (the
/// frame's click listener, then its fragment poll or a restored navigation).
let wfLastExplainActivate = { id: "", at: 0 };

function wfExplainActivate(root, item, ts, which, target, tree, id) {
  const now = Date.now();
  if (wfLastExplainActivate.id === id && now - wfLastExplainActivate.at < 800) return;
  wfLastExplainActivate = { id, at: now };
  // Explained or not, a listed part has a page: its level, or what is known
  // about it with the ways to learn more (renderWfExplainPartPage).
  if (explainLevel(tree, id) || explainPartPreview(tree, id)) return wfExplainGo(root, item, ts, which, id);
  flashToast(`The explanation lists no part ${id}`);
}

const WF_DIVE_COST =
  "Spends tokens: the explainer reads that code and writes one more level — a write-up, a drawing and its parts. " +
  "When the session that drew the overview is still open the follow-up goes there, since it already has the code in context.";

/// The page of a part nobody has explained yet. A click on a box used to
/// start a dive outright (or, worse, follow a link out of the frame); what a
/// reader wants first is what is already known — the part's summary, why it
/// matters, what it exchanges with its neighbours, where it lives — and then
/// a deliberate way to learn more, with a question of their own.
function renderWfExplainPartPage(body, root, item, ts, which, target, tree, preview) {
  const { part } = preview;
  const st = explainPartState(item, target, part);
  body.innerHTML = "";
  body.appendChild(renderWfExplainNav(root, item, ts, which, target, tree, part.id));

  const page = document.createElement("div");
  page.className = "wf-part-page";
  const esc = escapeHtml;
  const badges = [
    part.isNew ? `<span class="wf-part-badge new">NEW</span>` : "",
    part.critical ? `<span class="wf-part-badge critical" title="${esc(part.why || "")}">● critical</span>` : "",
    {
      dive: `<span class="wf-part-badge">not explained yet</span>`,
      diving: `<span class="wf-part-badge busy">being explained…</span>`,
      none: `<span class="wf-part-badge">nothing deeper</span>`,
    }[st] || "",
  ].join("");
  page.insertAdjacentHTML(
    "beforeend",
    `<h2>${esc(part.id)} · ${esc(part.title || "Untitled part")} ${badges}</h2>` +
      `<p class="hint">Part of <b>${esc(preview.parentTitle)}</b>. ` +
      (st === "none"
        ? "The explainer judged it small enough that the level above says all there is."
        : st === "diving"
          ? "It is being explained right now; this page turns into its explanation when that lands."
          : "Nobody has explained it yet — here is what the level above already says about it.") +
      `</p>`
  );

  const section = (title) => {
    const box = document.createElement("section");
    box.className = "wf-part-section";
    box.appendChild(Object.assign(document.createElement("h3"), { textContent: title }));
    page.appendChild(box);
    return box;
  };

  const known = section("What we know");
  known.insertAdjacentHTML(
    "beforeend",
    `<p>${esc(part.summary || "The level above gives it no summary.")}</p>` +
      (part.critical && part.why ? `<p><b>Why it matters:</b> ${esc(part.why)}</p>` : "")
  );

  if (preview.incoming.length || preview.outgoing.length) {
    const links = section("How it connects");
    const row = (dir, e) => {
      const b = document.createElement("button");
      b.className = "wf-part-link";
      b.innerHTML =
        dir === "in"
          ? `<b>${esc(e.id)} ${esc(e.title)}</b> → <span>${esc(e.label || "talks to it")}</span> → this part`
          : `this part → <span>${esc(e.label || "talks to")}</span> → <b>${esc(e.id)} ${esc(e.title)}</b>`;
      b.title = `Open part ${e.id}`;
      b.onclick = () => wfExplainGo(root, item, ts, which, e.id);
      links.appendChild(b);
    };
    preview.incoming.forEach((e) => row("in", e));
    preview.outgoing.forEach((e) => row("out", e));
  }

  if (preview.files.length) {
    const where = section("Where it lives");
    const repo = (item.meta && (item.meta.worktree || item.meta.repoPath)) || "";
    for (const ref of preview.files) {
      const b = document.createElement("button");
      b.className = "wf-part-file";
      b.textContent = ref;
      b.title = repo ? "Open in an editor" : ref;
      b.disabled = !repo;
      b.onclick = (ev) =>
        openScratchInEditor(
          { path: `${repo}/${explainFilePath(ref)}`, title: ref },
          ev.clientX,
          ev.clientY
        );
      where.appendChild(b);
    }
  }

  // What is already readable, before spending anything.
  const read = section("Read what exists");
  const writeup = document.createElement("button");
  writeup.className = "wf-part-action";
  writeup.textContent = `☰ What the write-up of ${preview.parentId ? `part ${preview.parentId}` : "the overview"} says`;
  writeup.onclick = () => {
    ts.explainView = "text";
    ts.explainScrollTo = part.id;
    wfExplainGo(root, item, ts, which, preview.parentId);
  };
  read.appendChild(writeup);
  const back = document.createElement("button");
  back.className = "wf-part-action";
  back.textContent = `◫ Back to the drawing of ${preview.parentId ? `part ${preview.parentId}` : "the overview"}`;
  back.onclick = () => wfExplainGo(root, item, ts, which, preview.parentId);
  read.appendChild(back);

  if (st === "dive") {
    const more = section("Explain it deeper");
    more.insertAdjacentHTML(
      "beforeend",
      `<p class="hint">One more level: ${esc(preview.deeper)}. ${esc(WF_DIVE_COST)}</p>`
    );
    const ask = document.createElement("textarea");
    ask.className = "wf-part-focus";
    ask.rows = 2;
    ask.placeholder = "What do you want to understand about it? (optional — leads the explanation)";
    const chips = document.createElement("div");
    chips.className = "wf-part-chips";
    for (const q of explainFocusSuggestions(preview)) {
      const c = document.createElement("button");
      c.textContent = q;
      c.onclick = () => {
        ask.value = ask.value.trim() ? `${ask.value.trim()} ${q}` : q;
        ask.focus();
      };
      chips.appendChild(c);
    }
    const go = document.createElement("button");
    go.className = "primary";
    go.textContent = "⊕ Explain this part";
    go.onclick = () => busyButton(go, () => wfDive(item, root, target, [part], { focus: ask.value }));
    more.append(chips, ask, go);
  } else if (st === "diving") {
    const run = runningDive(item, target, part.id);
    if (run && run.sessionId) {
      const open = document.createElement("button");
      open.className = "wf-part-action";
      open.textContent = "▸ Watch the explainer work";
      open.onclick = () =>
        openSession(wfSid(item, run.sessionId), wfSessionName(item, `explain part ${part.id}`));
      section("Being explained").appendChild(open);
    }
  }

  if (preview.siblings.length) {
    const near = section("Next to it");
    for (const n of preview.siblings) {
      const b = document.createElement("button");
      b.className = "wf-part-link";
      b.textContent = `${n.critical ? "● " : ""}${n.id} ${n.title || ""}`;
      b.title = n.summary || "";
      b.onclick = () => wfExplainGo(root, item, ts, which, n.id);
      near.appendChild(b);
    }
  }
  body.appendChild(page);
}

/// Follow `<a href="#node-3">` links inside the drawn page. The frame runs no
/// script, so its clicks can't be listened to from inside; a followed link
/// changes the frame's fragment, which this side can read (same origin)
/// without anything executing in the page.
function wfWatchExplainFrame(frame, root, item, ts, which, target, tree) {
  // The last fragment acted on: if clearing it fails, the same part is not
  // re-opened every tick.
  let seen = "";
  const poll = setInterval(() => {
    if (!frame.isConnected) return clearInterval(poll);
    let w = null;
    try {
      w = frame.contentWindow;
    } catch (_) {
      return;
    }
    const hash = (w && w.location && w.location.hash) || "";
    if (hash === seen) return;
    seen = hash;
    const id = fragmentPartId(hash);
    if (!id) return;
    // Clear it so a second click on the same part (after a cancelled dive)
    // is seen again; the scroll position is kept.
    try {
      w.history.replaceState(null, "", w.location.href.split("#")[0]);
      seen = "";
    } catch (_) {
      /* kept in `seen` instead */
    }
    wfExplainActivate(root, item, ts, which, target, tree, id);
  }, 250);
}

/// Tie the write-up's `### 3. …` sections to their parts: each gets the same
/// way down as its chip in the strip.
function wfMarkExplainHeadings(md, root, item, ts, which, target, tree, level) {
  for (const h of md.querySelectorAll("h3")) {
    const id = headingPartId(h.textContent);
    const part = id && (level.nodes || []).find((n) => n.id === id);
    if (!part) continue;
    const st = explainPartState(item, target, part);
    if (st === "none") continue;
    const b = document.createElement("button");
    b.className = "wf-explain-inline";
    b.textContent = {
      open: "▸ inside",
      stale: "▸ inside (out of date)",
      diving: "… being explained",
      dive: "⊕ about this part",
    }[st];
    b.disabled = st === "diving";
    b.onclick = () => wfExplainActivate(root, item, ts, which, target, tree, id);
    h.appendChild(b);
  }
}

/// Explain one or more parts one level deeper. Each dive writes only that
/// part's level; when the session that drew the overview is still open the
/// backend queues the dive into it (it already holds the code), otherwise it
/// starts a fresh session.
/// `opts.focus` (a string, possibly empty) comes from the part page, which has
/// already shown the cost and asked for a focus, so nothing is asked again.
/// Signed-off waves with a kept copy of this tab's document, in plan order.
function wfKeptWaveDocs(item, which) {
  if (which !== "diff" && which !== "drift") return [];
  const docs = item.waveDocs || {};
  const key = which === "diff" ? "diff" : "drift";
  const order = ((item.waves && item.waves.waves) || []).map((w) => w.id);
  return Object.keys(docs)
    .filter((id) => docs[id][key] && (docs[id][key].md || docs[id][key].html))
    .sort((a, b) => (order.indexOf(a) + 1 || 999) - (order.indexOf(b) + 1 || 999));
}

/// What the current document covers, from the scope clash recorded at launch.
function wfDocScopeLabel(item, which) {
  const scope = (item.docScopes || {})[which === "diff" ? "explain-diff" : "drift"];
  if (!scope) return "Current";
  if (scope.whole) return "Whole project";
  if (scope.waves && scope.waves.length) return `Current · ${waveList(scope.waves)}`;
  return "Current · between waves";
}

/// The wave picker of a changes explanation / plan comparison on a waved
/// item: the current document, then each signed-off wave's kept copy.
function wfWaveDocPicker(item, which, kept, wave, onPick) {
  if (!kept.length && !(item.docScopes || {})[which === "diff" ? "explain-diff" : "drift"]) return null;
  const sel = document.createElement("select");
  sel.className = "wf-wave-doc-pick";
  sel.title = "Each wave's document is kept as it stood when the wave was signed off";
  const opt = (value, label) => {
    const o = document.createElement("option");
    o.value = value;
    o.textContent = label;
    sel.appendChild(o);
  };
  opt("", wfDocScopeLabel(item, which));
  for (const id of kept) opt(id, `${waveName(id)} · signed off`);
  sel.value = wave;
  sel.onchange = () => onPick(sel.value);
  return sel;
}

async function wfDive(item, root, target, parts, opts = {}) {
  if (wfFrozenDocView.get(root)) {
    flashToast("This is a signed-off wave's kept copy — switch to the current document to explain a part further");
    return;
  }
  const home = ws();
  const names = parts.map((p) => `${p.id} ${p.title || ""}`.trim());
  const cost = WF_DIVE_COST;
  let focus = "";
  if (typeof opts.focus === "string") {
    focus = opts.focus.trim();
  } else if (parts.length === 1) {
    const f = await uiPrompt(
      `Explain part ${names[0]} one level deeper?\n\n${cost}\n\nAnything specific to concentrate on? (optional)`,
      ""
    );
    if (f === null) return;
    focus = f.trim();
  } else if (
    !(await uiConfirm(`Explain ${parts.length} parts one level deeper?\n\n${names.join("\n")}\n\n${cost}`, "Explain"))
  ) {
    return;
  }
  const agent = await pickWfAgent(item, "explain");
  if (agent === null) return;
  let warm = 0;
  for (const part of parts) {
    try {
      const r = await invoke("start_workflow_dive", {
        project: item.project,
        slug: item.slug,
        target,
        node: part.id,
        focus: focus || null,
        agent,
        cols: 120,
        rows: 40,
      });
      if (r.warm) warm++;
      else {
        await refreshSessions();
        await openSession(r.sessionId, wfSessionName(item, `explain part ${part.id}`), { home });
      }
    } catch (e) {
      if (String(e).includes("already-launching:")) flashToast(String(e).replace(/^.*? — /, ""));
      else uiAlert(`Could not explain part ${part.id}: ${e}`);
    }
  }
  if (warm)
    flashToast(
      warm === 1
        ? "Queued into the explanation session — it already has the code in context"
        : `${warm} parts queued into the explanation session`
    );
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

/// Wrap the agent's HTML page in a document that inherits the app's theme.
///
/// The agent writes a fragment or a whole page; either works. The preamble
/// carries the *computed* theme colours (the iframe cannot see this document's
/// custom properties) and a neutral baseline, so a page that sets no colours
/// still reads as part of the app — and one that sets its own wins, because it
/// comes after.
function wfExplainFrameDoc(html) {
  const cs = getComputedStyle(document.documentElement);
  const v = (name, fallback) => (cs.getPropertyValue(name) || fallback).trim();
  const style = `
    :root { color-scheme: ${document.documentElement.classList.contains("theme-light") ? "light" : "dark"}; }
    body {
      margin: 0; padding: 18px;
      background: ${v("--bg", "#111")};
      color: ${v("--fg", "#eee")};
      font: 13px/1.55 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    }
    a { color: ${v("--accent", "#4a9")}; }
    svg { max-width: 100%; height: auto; }
    table { border-collapse: collapse; }
    td, th { border: 1px solid ${v("--border", "#333")}; padding: 4px 8px; }
    code, pre { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
    pre { overflow-x: auto; }
    .box, .node {
      border: 1px solid ${v("--border", "#333")};
      border-radius: 8px; padding: 8px 10px;
      background: ${v("--bg-raised", "#1a1a1a")};
    }
    /* A part drawn as a link opens its own level (see wfWatchExplainFrame). */
    a[href^="#node-"] { color: inherit; text-decoration: none; cursor: pointer; }
    a[href^="#node-"]:hover > * { filter: brightness(1.25); }
  `;
  // `<base href="about:srcdoc">` comes first so it wins over any base the page
  // sets: a srcdoc frame otherwise resolves links against *this* page, so the
  // drawing's `#node-3` meant `tauri://localhost/#node-3` and following it
  // loaded clash itself inside the frame.
  const head =
    `<base href="about:srcdoc"><meta name="clash-explain" content="1">` +
    `<meta charset="utf-8"><style>${style}</style>`;
  return withBreathingRoom(wfFrameWithHead(html, head));
}

/// Put `head` at the start of the page's <head> — creating one when a full
/// page has none — or wrap a fragment in a page.
function wfFrameWithHead(html, head) {
  if (/<head(\s[^>]*)?>/i.test(html)) return html.replace(/<head(\s[^>]*)?>/i, (m) => `${m}${head}`);
  if (/<html[\s>]/i.test(html)) return html.replace(/<html(\s[^>]*)?>/i, (m) => `${m}<head>${head}</head>`);
  return `<!doctype html><html><head>${head}</head><body>${html}</body></html>`;
}

/// Keep a drawn page in its frame. Its links are answered from here: a part
/// (`#node-3`) opens or dives, a web link goes through `openLink`, anything
/// else does nothing. Should a navigation slip through anyway (the listener
/// cannot run, a link resolves elsewhere), the frame is put back on its
/// drawing instead of showing whatever it loaded.
function wfGuardExplainFrame(frame, srcdoc, onPart) {
  // A page that keeps navigating itself (a meta refresh) is restored a few
  // times, then left alone rather than looped on.
  let restores = 0;
  frame.addEventListener("load", () => {
    let href = "";
    let doc = null;
    try {
      href = frame.contentWindow.location.href;
      doc = frame.contentDocument;
    } catch (_) {
      href = "";
    }
    const ours = doc && doc.querySelector('meta[name="clash-explain"]');
    if ((!explainFrameIntact(href) || !ours) && restores < 3) {
      restores += 1;
      dlog(`explain frame navigated away (${href || "cross-origin"}); restoring the drawing`);
      const id = fragmentPartId((/#.*$/.exec(href) || [""])[0]);
      frame.srcdoc = srcdoc;
      if (id && onPart) onPart(id);
      return;
    }
    if (!doc) return;
    markWideDrawings(doc);
    doc.addEventListener(
      "click",
      (ev) => {
        const a = ev.target && ev.target.closest ? ev.target.closest("a") : null;
        if (!a) return;
        const raw = a.getAttribute("href") || a.getAttribute("xlink:href") || "";
        const id = fragmentPartId(raw);
        if (id && onPart) {
          ev.preventDefault();
          onPart(id);
          return;
        }
        // An in-page anchor scrolls as usual; nothing else may navigate.
        if (raw.startsWith("#")) return;
        ev.preventDefault();
        if (/^(https?:|mailto:)/i.test(raw)) openLink(raw);
      },
      true
    );
  });
}

/// A PR as a small state chip: opens on click, its own menu on right-click.
function wfPrStateChip(item, root, pr) {
  const b = document.createElement("button");
  const st = prStateLabel(pr) || "open";
  b.className = `wf-chip wf-pr-state wf-pr-state-${st}`;
  b.textContent = `${prChipLabel(pr)} · ${st}`;
  const healthEl = wfPrHealthEl(pr);
  if (healthEl) b.appendChild(healthEl);
  const health = prHealthTitle(pr);
  b.title =
    `${pr.url}${health ? ` · ${health}` : ""}${pr.error ? ` — not refreshed: ${pr.error}` : ""}` +
    "; right-click for this PR's actions";
  if (pr.error) b.classList.add("wf-pr-state-stale");
  b.onclick = () => openLink(pr.url);
  b.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    showContextMenu(ev.clientX, ev.clientY, wfPrMenu(item, pr, root));
  };
  return b;
}

/// The wave decisions the bar offers, as buttons for the roadmap — the same
/// handlers, so the tab and the bar cannot disagree.
function wfWaveDecisionButtons(item, root) {
  const out = [];
  const bar = waveBarState(item);
  const parked = WF_PARKED_STATUSES.includes(item.meta.status);
  if (!bar || !parked) return out;
  const mk = (label, cls, fn, title) => {
    const b = document.createElement("button");
    if (cls) b.className = cls;
    b.textContent = label;
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    out.push(b);
  };
  // Sign-offs belong to the code stages, like the backend says.
  const codeStage = item.meta.status !== "plan-review";
  if (bar.kind === "approve" && codeStage) {
    mk(`✓ Sign off ${waveList(bar.review)} → next waves…`, "primary", () => wfApproveWaves(item, root), "Seal and pick what starts next");
    mk(`✓ Sign off ${waveList(bar.review)} only`, "", () => wfApproveWaves(item, root, { next: false }), "Seal and start nothing yet");
  } else if (bar.kind === "approve-last" && codeStage) {
    mk(`✓ Sign off ${waveList(bar.review)}`, "primary", () => wfApproveWaves(item, root, { next: false }), "Seal the last waves — the item closes only once every wave is signed off");
  } else if (bar.kind === "start") {
    const label = item.meta.status === "plan-review" ? "✓ Approve plan → start waves…" : "▶ Start next waves…";
    mk(label, "primary", () => wfStartWaves(item, root), "Pick the waves of the next round — spends tokens");
  }
  return out;
}

/// The roadmap's live panel (pure model: `waveLive` in wf-waves.js). Empty
/// when no wave is running.
function wfRenderWaveLive(el, item) {
  const m = waveLive(item, state.sessions);
  el.innerHTML = "";
  el.hidden = !m;
  if (!m) return;
  el.className = `wf-waves-live wf-tl-card live-${m.kind}`;
  const head = document.createElement("div");
  head.className = "wf-waves-live-head";
  const pulse = document.createElement("span");
  pulse.className = "wf-live-pulse";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = "Live";
  const title = document.createElement("span");
  title.className = "wf-waves-live-title";
  title.textContent = m.title;
  head.append(pulse, cap, title);
  el.appendChild(head);
  const chips = document.createElement("div");
  chips.className = "wf-waves-live-waves";
  for (const w of m.waves) {
    const c = document.createElement("span");
    c.className = "wf-chip wf-wave-chip wf-wave-chip-active";
    c.textContent = w.label;
    if (w.start) c.title = `Started at ${w.start}`;
    chips.appendChild(c);
  }
  el.appendChild(chips);
  if (m.shared) {
    const p = document.createElement("p");
    p.className = "wf-waves-live-shared dim";
    p.textContent = m.shared;
    el.appendChild(p);
  }
  const row = document.createElement("div");
  row.className = "wf-waves-live-row";
  const line = document.createElement("span");
  line.className = "wf-waves-live-line";
  line.textContent = m.activity ? `${m.line} · ${m.activity}` : m.line;
  row.appendChild(line);
  if (m.agentId && m.kind !== "gone" && m.kind !== "queued") {
    const open = document.createElement("button");
    open.type = "button";
    open.className = "icon-btn wide";
    open.textContent = m.kind === "stopped" ? "▶ Resume" : "Open session";
    open.title = m.agentName || "The agent's session";
    open.onclick = () => openSession(wfSid(item, m.agentId));
    row.appendChild(open);
  }
  el.appendChild(row);
}

/// Repaint every open roadmap's live panel from the latest session list.
function syncWaveLive() {
  for (const el of document.querySelectorAll(".wf-waves-live[data-key]")) {
    const [project, ...rest] = el.dataset.key.split("/");
    const item = wfItem(project, rest.join("/"));
    if (item) wfRenderWaveLive(el, item);
  }
}

/// A step's "start these together" decision, offered once for the step
/// when its ready waves may share a round (`waveActions` decides the set).
function wfStepTogether(item, root, step, prs) {
  for (const w of step.waves) {
    const a = waveActions(item, w, prs).find((x) => x.id === "start" && (x.ids || []).length > 1);
    if (!a) continue;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "primary";
    btn.textContent = a.label;
    btn.title = a.title;
    btn.onclick = () => busyButton(btn, () => wfStartWaves(item, root, { preselect: a.ids }));
    const row = document.createElement("div");
    row.className = "wf-inline-actions wf-actions-btns wf-step-together";
    row.appendChild(btn);
    return row;
  }
  return null;
}

/// One wave of the roadmap as a card: state, PR progress, summary, tickets,
/// PRs and its scheduling facts. `full` is the one-at-a-time view: the whole
/// summary and the facts unfolded.
function wfWaveCard(item, root, w, prs, { full = false, onShow = null, onDetails = null, grouped = false } = {}) {
  const c = wavePrs(w, prs);
  const wave = document.createElement("div");
  wave.className = `wf-tl-card wf-wave wf-wave-${w.state}`;
  wave.id = `wave-${w.id}`;
  const top = document.createElement("div");
  top.className = "wf-tl-head";
  const mark = document.createElement("span");
  mark.className = "wf-tl-dot";
  mark.textContent = w.state === "done" ? "✓" : w.state === "active" ? "◐" : w.state === "review" ? "●" : "○";
  const name = document.createElement("span");
  name.className = "wf-tl-title";
  name.textContent = waveLabel(w);
  const badge = document.createElement("span");
  badge.className = `wf-chip wf-wave-chip wf-wave-chip-${w.state}`;
  badge.textContent = waveStateLabel(w.state);
  const prog = document.createElement("span");
  prog.className = "wf-tl-date";
  prog.textContent = c.total ? `${c.merged}/${c.total} PRs merged` : "";
  top.append(mark, name, badge, prog);
  wave.appendChild(top);
  if (c.total) {
    const bar = document.createElement("div");
    bar.className = "wf-wave-progress";
    const fill = document.createElement("span");
    fill.style.width = `${Math.round((100 * (c.merged + c.closed)) / c.total)}%`;
    bar.appendChild(fill);
    wave.appendChild(bar);
  }
  if (w.summary) {
    const p = document.createElement("div");
    p.className = "wf-wave-summary";
    p.textContent = w.summary;
    // A planner's summary can run to a paragraph: three lines, then a
    // click shows the rest.
    if (!full && w.summary.length > 240) {
      p.classList.add("clamped");
      p.title = "Click to show the whole summary";
      p.onclick = () => {
        p.classList.toggle("clamped");
        p.title = p.classList.contains("clamped") ? "Click to show the whole summary" : "";
      };
    }
    wave.appendChild(p);
  }
  if (w.tickets && w.tickets.length) {
    const t = document.createElement("div");
    t.className = "wf-wave-tickets";
    for (const key of w.tickets) {
      const url = (w.ticketUrls || {})[key];
      const a = document.createElement(url ? "a" : "span");
      a.className = "wf-chip wf-wave-ticket";
      a.textContent = key;
      if (url) {
        a.href = url;
        a.onclick = (e) => {
          e.preventDefault();
          openLink(url);
        };
      }
      t.appendChild(a);
    }
    wave.appendChild(t);
  }
  // The overview lists only what still needs landing; the full view, all.
  const shown = full ? c.prs : c.prs.filter((p) => p.state !== "MERGED" && p.state !== "CLOSED");
  if (shown.length) {
    const list = document.createElement("div");
    list.className = "wf-wave-prs";
    for (const pr of shown) list.appendChild(wfPrStateChip(item, root, pr));
    wave.appendChild(list);
  }
  // What stands in its way, then what you can do about it — the same
  // handlers as the bar's buttons.
  // A signed-off wave says when, and where its work was sealed.
  if (w.state === "done" && (w.end || w.signedOffAt)) {
    const seal = document.createElement("div");
    seal.className = "wf-wave-seal";
    const when = w.signedOffAt ? new Date(w.signedOffAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) : "";
    const range = w.end ? `${w.start ? `${w.start.slice(0, 7)}..` : "up to "}${w.end.slice(0, 7)}` : "";
    seal.textContent = ["Signed off", when, range && `sealed ${range}`].filter(Boolean).join(" · ");
    seal.title = "Later agent rounds are told this work is accepted and to leave it alone";
    wave.appendChild(seal);
  }
  const blockers = waveBlockers(item, w, prs);
  // Waiting on another wave is the normal state of a chain: one quiet line,
  // the wave's name a link to it.
  for (const x of blockers.filter((b) => b.hard)) {
    const line = document.createElement("div");
    line.className = "wf-wave-wait";
    line.textContent = x.text;
    if (x.wave && onShow) {
      line.classList.add("link");
      line.title = `Go to ${waveName(x.wave)}`;
      line.onclick = () => onShow(x.wave);
    }
    wave.appendChild(line);
  }
  const soft = blockers.filter((b) => !b.hard);
  if (soft.length) {
    const box = document.createElement("div");
    box.className = `wf-wave-blockers${soft.some((x) => x.kind === "error") ? " err" : ""}`;
    const cap = document.createElement("div");
    cap.className = "wf-actions-caption";
    cap.textContent = w.state === "review" ? "Before you sign off" : "Needs attention";
    box.appendChild(cap);
    for (const x of soft) {
      const row = document.createElement("div");
      row.className = `wf-wave-blocker ${x.hard ? "hard" : "soft"} k-${x.kind}`;
      row.textContent = x.text;
      if (x.wave && onShow) {
        row.classList.add("link");
        row.onclick = () => onShow(x.wave);
      } else if (x.urls && x.urls.length) {
        row.classList.add("link");
        row.title = "Open them";
        row.onclick = () => openLinks(x.urls);
      }
      box.appendChild(row);
    }
    wave.appendChild(box);
  }
  // In a step that offers "together" once, each card keeps only its own.
  const acts = waveActions(item, w, prs).filter((a) => !(grouped && a.id === "start" && (a.ids || []).length > 1));
  if (grouped) for (const a of acts) if (a.id === "start") a.primary = false;
  if (!full && onDetails) {
    const more = document.createElement("button");
    more.type = "button";
    more.className = "wf-wave-details";
    more.textContent = "Details →";
    more.title = "This wave on its own, everything unfolded";
    more.onclick = () => onDetails(w.id);
    top.appendChild(more);
  }
  if (acts.length) {
    const row = document.createElement("div");
    row.className = "wf-inline-actions wf-actions-btns wf-wave-actions-row";
    for (const a of acts) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.textContent = a.label;
      if (a.primary) btn.className = "primary";
      if (a.title) btn.title = a.title;
      const run = {
        "approve-next": () => wfApproveWaves(item, root),
        approve: () => wfApproveWaves(item, root, { next: false }),
        start: () => wfStartWaves(item, root, { preselect: a.ids || [w.id] }),
        review: () => launchWfReview(item, root, { prUrls: a.urls }),
        "open-prs": () => openLinks(a.urls),
        session: () => item.meta.sessionId && openSession(wfSid(item, item.meta.sessionId)),
      }[a.id];
      btn.onclick = () => busyButton(btn, run);
      row.appendChild(btn);
    }
    wave.appendChild(row);
  }
  // The scheduling facts are reference, not the story: folded.
  const facts = [];
  if (w.blockedBy.length) facts.push(`Waits for ${waveList(w.blockedBy)}`);
  else if (w.dependsOn.length) facts.push(`After ${waveList(w.dependsOn)}`);
  if (w.compatibleWith.length) facts.push(`Can share a round with ${waveList(w.compatibleWith)}`);
  facts.push(w.areas.length ? `Touches ${w.areas.join(", ")}` : "No areas declared — runs alone");
  if (w.start) facts.push(`Started at ${w.start.slice(0, 8)}`);
  if (!full) return wave;
  const det = document.createElement("details");
  det.className = "wf-wave-facts";
  det.open = full;
  const sum = document.createElement("summary");
  sum.textContent = "Scheduling";
  det.appendChild(sum);
  for (const f of facts) {
    const d = document.createElement("div");
    d.className = "wf-wave-fact dim";
    d.textContent = f;
    det.appendChild(d);
  }
  wave.appendChild(det);
  return wave;
}

/// The Waves tab: a project's roadmap. It opens on what is happening and
/// what to do next (in sentences, `waveNarrative`), then walks the steps in
/// order — each wave with its state, what it delivers, its tickets and PRs
/// and how far those have landed — so the plan, the PRs and the decision in
/// front of you read as one story instead of three tabs.
function renderWfWavesView(body, root, item) {
  body.innerHTML = "";
  const prs = itemPrs(item.meta, item.prStack, item.prNames).map((p) => ({ ...p, error: (item.prErrors || {})[p.url] || "" }));
  const story = waveNarrative(item, prs);
  // All the waves as the steps they run in, or one at a time with the whole
  // of it unfolded — the tab remembers which, per item, across rebuilds.
  const ts = wfTabState.get(wfKey(item.project, item.slug)) || {};
  // Flow (steps left to right) is where a plan with parallel waves opens, a
  // straight chain reads best as a list; either way the choice is remembered.
  const parallelPlan = waveColumns(item).some((c) => c.waves.length > 1);
  const mode = ["flow", "all", "one"].includes(ts.waveMode) ? ts.waveMode : parallelPlan ? "flow" : "all";
  const focusId = mode === "one" ? waveFocus(item, ts.waveFocus) : null;
  // Cards like the Timeline's, so the tabs read as one product; the layout
  // follows the tab's own width (a container, not the window: a tab in a
  // split pane is narrow on a wide screen) — one column when narrow, the
  // now-panel beside the steps when there is room.
  body.classList.add("wf-wide-view");
  const layout = document.createElement("div");
  layout.className = "wf-waves-layout";
  body.appendChild(layout);
  const aside = document.createElement("div");
  aside.className = "wf-waves-aside";
  const main = document.createElement("div");
  main.className = "wf-waves-main";
  layout.append(aside, main);
  const card = document.createElement("div");
  card.className = "wf-tl-card wf-waves-now";
  if (story) {
    const now = document.createElement("p");
    now.className = "wf-waves-now-line";
    now.textContent = story.now;
    const next = document.createElement("p");
    next.className = "wf-waves-next-line";
    next.textContent = `Next: ${story.next}`;
    card.append(now, next);
  }
  const summary = waveSummary(item);
  if (summary) {
    const track = document.createElement("div");
    track.className = "wf-waves-track";
    for (const w of waveBoard(item).waves) {
      const dot = document.createElement("a");
      dot.className = `wf-chip wf-wave-chip wf-wave-chip-${w.state}`;
      dot.href = `#wave-${w.id}`;
      dot.title = `${waveLabel(w)} — ${waveStateLabel(w.state)}`;
      dot.textContent = waveName(w);
      dot.onclick = (e) => {
        e.preventDefault();
        if (mode === "one") {
          ts.waveFocus = w.id;
          renderWfWavesView(body, root, item);
          return;
        }
        body.querySelector(`#wave-${CSS.escape(w.id)}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
      };
      if (mode === "one" && w.id === focusId) dot.classList.add("focused");
      track.appendChild(dot);
    }
    card.appendChild(track);
  }
  const buttons = wfWaveDecisionButtons(item, root);
  if (buttons.length) {
    // The action bar's own buttons, so a decision looks the same wherever it
    // is offered.
    const row = document.createElement("div");
    row.className = "wf-inline-actions wf-actions-btns";
    row.append(...buttons);
    card.appendChild(row);
  }
  aside.appendChild(card);
  if (wavesIssue(item) || !summary) return;
  // The PRs at a glance, beside the story they belong to.
  if (prs.length) {
    const stats = document.createElement("div");
    stats.className = "wf-tl-card wf-waves-stats";
    const line = document.createElement("div");
    line.className = "wf-tl-title";
    line.textContent = prCountsText(prCounts(prs));
    const fresh = document.createElement("div");
    fresh.className = "wf-tl-date";
    fresh.textContent = checkedAgo(item.prCheckedAt);
    stats.append(line, fresh);
    if (prs.length > 1) {
      const open = document.createElement("button");
      open.className = "icon-btn wide";
      open.innerHTML = `${svgIcon("pr", 12)}<span>All pull requests</span>`;
      open.onclick = () => {
        const ts = wfTabState.get(wfKey(item.project, item.slug));
        if (ts) ts.subView = "prs";
        if (root) buildWorkflowView(root, item.project, item.slug);
      };
      stats.appendChild(open);
    }
    aside.appendChild(stats);
  }
  // Said in every mode: a PR no wave claims is invisible on the cards.
  const loose = (waveBoard(item).unassignedPrs || []).length;
  if (loose) {
    const p = document.createElement("p");
    p.className = "dim wf-waves-loose";
    p.textContent = `${loose} PR${loose === 1 ? " belongs" : "s belong"} to no wave: list ${loose === 1 ? "it" : "them"} in a wave's "prs" (or name a wave's ticket in the branch) to place ${loose === 1 ? "it" : "them"}.`;
    aside.appendChild(p);
  }

  // How waves work is reference: one click away, not a paragraph above the
  // waves every time the tab opens.
  const how = document.createElement("details");
  how.className = "wf-doc-caption wf-waves-how";
  const howSum = document.createElement("summary");
  howSum.textContent = "How waves work";
  const howText = document.createElement("p");
  howText.textContent =
    "Waves come from waves.json, written by the planner. Each is implemented and approved on its own, after the waves it depends on; waves of one step can share a round when they touch different code. Each wave gets its own branch and PRs; a PR belongs to every wave that lists it, else to the wave its branch or ticket names.";
  how.append(howSum, howText);
  aside.appendChild(how);

  // What is being built right now — the waves of the round in flight and
  // the agent on them. Repainted on every session refresh (syncWaveLive), so
  // it follows the agent without a rebuild.
  const live = document.createElement("div");
  live.className = "wf-waves-live";
  live.dataset.key = wfKey(item.project, item.slug);
  main.appendChild(live);
  wfRenderWaveLive(live, item);

  const bar = document.createElement("div");
  bar.className = "wf-waves-modes";
  for (const [m, label, title] of [
    ["flow", "Flow", "The steps left to right — waves that can run in parallel side by side"],
    ["all", "List", "Every wave, one step under the other"],
    ["one", "One at a time", "One wave at a time, unfolded — step through them"],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-seg${mode === m ? " on" : ""}`;
    b.textContent = label;
    b.title = title;
    b.setAttribute("aria-pressed", String(mode === m));
    b.onclick = () => {
      if (mode === m) return;
      ts.waveMode = m;
      renderWfWavesView(body, root, item);
    };
    bar.appendChild(b);
  }
  main.appendChild(bar);

  // A blocker's wave: scrolled to in the overview, opened on its own here.
  const details = (id) => {
    ts.waveMode = "one";
    ts.waveFocus = id;
    renderWfWavesView(body, root, item);
  };
  const show = (id) => {
    const el = body.querySelector(`#wave-${CSS.escape(id)}`);
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "center", inline: "center" });
      el.classList.add("flash");
      setTimeout(() => el.classList.remove("flash"), 1200);
    }
  };
  if (mode === "one" && focusId) {
    const ws = waveBoard(item).waves;
    const i = ws.findIndex((w) => w.id === focusId);
    const w = ws[i];
    const nav = document.createElement("div");
    nav.className = "wf-waves-nav";
    const go = (j) => {
      ts.waveFocus = ws[j].id;
      renderWfWavesView(body, root, item);
    };
    const prev = document.createElement("button");
    prev.type = "button";
    prev.className = "icon-btn wide";
    prev.textContent = "← Previous";
    prev.disabled = i <= 0;
    prev.onclick = () => go(i - 1);
    const where = document.createElement("span");
    where.className = "wf-waves-nav-where";
    const step = waveColumns(item).find((c) => c.waves.some((x) => x.id === w.id));
    // The wave's own name, never its position: "Wave 3" is w3 even when the
    // plan lists it second.
    const name = waveName(w);
    const pos = /^Wave \d+$/.test(name) ? `${name} of ${ws.length}` : `${name} · ${i + 1} of ${ws.length}`;
    where.textContent = `${pos}${step ? ` · ${step.title}` : ""}`;
    const next = document.createElement("button");
    next.type = "button";
    next.className = "icon-btn wide";
    next.textContent = "Next →";
    next.disabled = i >= ws.length - 1;
    next.onclick = () => go(i + 1);
    nav.append(prev, where, next);
    main.appendChild(nav);
    main.appendChild(wfWaveCard(item, root, w, prs, { full: true, onShow: details }));
    return;
  }

  if (mode === "flow") {
    // Steps as columns, in order; a step's waves stack in its column, and a
    // step whose waves may share a round says so — starting them together or
    // one by one is the cards' choice.
    const flow = document.createElement("div");
    flow.className = "wf-waves-flow";
    for (const step of waveColumns(item)) {
      const col = document.createElement("section");
      const par = step.waves.length > 1 && step.detail && !/^One at a time/.test(step.detail);
      col.className = `wf-flow-col${par ? " parallel" : ""}`;
      const head = document.createElement("div");
      head.className = "wf-flow-head";
      const t = document.createElement("span");
      t.className = "wf-actions-caption";
      t.textContent = step.title;
      head.appendChild(t);
      if (par) {
        const b = document.createElement("span");
        b.className = "wf-chip wf-flow-par";
        b.textContent = "⇉ parallel";
        b.title = step.detail;
        head.appendChild(b);
      }
      col.appendChild(head);
      if (step.detail) {
        const d = document.createElement("div");
        d.className = "wf-flow-detail dim";
        d.textContent = step.detail;
        col.appendChild(d);
      }
      const together = wfStepTogether(item, root, step, prs);
      if (together) col.appendChild(together);
      for (const w of step.waves)
        col.appendChild(wfWaveCard(item, root, w, prs, { onShow: show, onDetails: details, grouped: !!together }));
      flow.appendChild(col);
    }
    main.appendChild(flow);
    return;
  }

  for (const step of waveColumns(item)) {
    const sec = document.createElement("section");
    sec.className = "wf-waves-step";
    const h = document.createElement("div");
    h.className = "wf-actions-caption wf-waves-step-title";
    h.textContent = step.title;
    if (step.detail) {
      const d = document.createElement("span");
      d.className = "dim";
      d.textContent = ` — ${step.detail}`;
      h.appendChild(d);
    }
    sec.appendChild(h);
    // A step's waves side by side when the tab is wide enough.
    const grid = document.createElement("div");
    grid.className = "wf-waves-grid";
    sec.appendChild(grid);
    const together = wfStepTogether(item, root, step, prs);
    if (together) sec.insertBefore(together, grid);
    for (const w of step.waves)
      grid.appendChild(wfWaveCard(item, root, w, prs, { onShow: show, onDetails: details, grouped: !!together }));
    main.appendChild(sec);
  }
}

/// The Pull requests tab: every PR of the item in one list, grouped by wave
/// (else one group), each row saying its state, its threads, its place in a
/// stack and whether the last refresh reached it. Refresh asks the forge
/// about all of them at once — the header can no longer show ten chips, and
/// a list that only one refresh feeds has to say how fresh it is.
/// The decisions the workflow agent's hand-offs asked for (decisions.json):
/// each open one with its options as buttons, a free answer and Drop; the
/// answered and dropped ones folded below. Model: wf-decisions.js; contract:
/// docs/workflows.md → Decisions.
/// Inline markdown of an agent's one-line question: `code` and **bold**,
/// over escaped text.
function wfInlineMd(text) {
  return escapeHtml(text || "")
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
}

/// The Decisions sub-view: every question the agents asked in their
/// hand-offs, answered here once and handed to the next round. Model in
/// gui/dist/wf-decisions.js; contract in docs/workflows.md → Decisions.
async function renderWfDecisionsView(body, root, item, ts = {}) {
  const { project, slug } = item;
  body.innerHTML = "";
  body.classList.add("wf-wide-view");
  const m = decisionsModel(item);
  const sum = decisionsSummary(m);
  const iteration = (item.meta && item.meta.iteration) || 0;
  ts.decFilter = ts.decFilter || (m.open.length ? "open" : "all");
  ts.decQuery = ts.decQuery || "";

  const save = async (cmd, args, done) => {
    try {
      wfSelfWriteAt = Date.now();
      await invoke(cmd, { project, slug, ...args });
    } catch (e) {
      uiAlert(`Saving the decision failed: ${e}`);
      return false;
    }
    if (done) flashToast(done);
    return true;
  };
  const rebuild = async () => {
    await refreshWorkflows();
    buildWorkflowView(root, project, slug);
  };
  const answer = async (id, text) => {
    if (await save("answer_workflow_decision", { id, answer: text }, `${id} answered — it goes to the next round`)) await rebuild();
  };
  const drop = async (id) => {
    if (await save("drop_workflow_decision", { id }, `${id} dropped`)) await rebuild();
  };

  // ── Header: where the decisions stand, and the one bulk action.
  const head = document.createElement("div");
  head.className = "wf-dec-head";
  head.innerHTML =
    `<div class="wf-dec-headline"><span class="wf-dec-title">${escapeHtml(sum.headline)}</span>` +
    `<span class="wf-dec-counts">` +
    `<span class="wf-chip wf-changes">${sum.open} open</span>` +
    `<span class="wf-chip wf-done">${sum.answered} answered</span>` +
    (sum.delegated ? `<span class="wf-chip wf-pr">${sum.delegated} left to the agent</span>` : "") +
    (sum.dropped ? `<span class="wf-chip">${sum.dropped} dropped</span>` : "") +
    `</span></div>` +
    (sum.total
      ? `<div class="wf-dec-progress" title="${sum.percent}% settled"><span style="width:${sum.percent}%"></span></div>`
      : "") +
    `<p class="wf-dec-explain dim">The questions agents asked in their hand-offs, kept across rounds. ` +
    `An answer reaches the next round twice: in its kickoff, and under <code>### Decisions</code> in your next change request.` +
    (sum.next ? ` <strong>${escapeHtml(sum.next)}.</strong>` : "") +
    `</p>`;
  const bulk = document.createElement("div");
  bulk.className = "wf-inline-actions wf-dec-bulk";
  if (sum.acceptable) {
    const actions = bulk;
    const all = document.createElement("button");
    all.className = "primary";
    all.textContent = `✓ Accept ${sum.acceptable === 1 ? "the recommendation" : `all ${sum.acceptable} recommendations`}`;
    all.title = "Answer every open decision that has a recommended option with that option";
    all.onclick = () =>
      busyButton(all, async () => {
        const picks = m.open
          .map((d) => [d, d.options.find((o) => o.recommended)])
          .filter(([, o]) => o);
        if (!(await uiConfirm(`Answer ${picks.map(([d, o]) => `${d.id} with ${o.key}`).join(", ")}?`, "Accept"))) return;
        let saved = 0;
        for (const [d, o] of picks) {
          if (!(await save("answer_workflow_decision", { id: d.id, answer: o.label }, ""))) break;
          saved += 1;
        }
        if (saved) flashToast(`${saved} decision${saved === 1 ? "" : "s"} answered`);
        await rebuild();
      });
    actions.appendChild(all);
  }
  // Jev's picks: shown on each card, and answered only by this click.
  const jevPicks = (item.jev && item.jev.decisions) || {};
  const jevAnswers = m.open
    .map((d) => [d, jevPicks[d.id] && d.options.find((o) => o.key === jevPicks[d.id].label)])
    .filter(([, o]) => o);
  if (jevAnswers.length) {
    const take = document.createElement("button");
    take.className = "wf-dec-jev";
    take.textContent = `🧭 Take Jev's ${jevAnswers.length === 1 ? "pick" : `${jevAnswers.length} picks`}`;
    take.title = "Answer each open decision Jev is confident about with the option it picked";
    take.onclick = () =>
      busyButton(take, async () => {
        if (
          !(await uiConfirm(
            `Answer ${jevAnswers.map(([d, o]) => `${d.id} with ${o.key}`).join(", ")}, as Jev picked?`,
            "Answer"
          ))
        )
          return;
        let saved = 0;
        for (const [d, o] of jevAnswers) {
          if (!(await save("answer_workflow_decision", { id: d.id, answer: o.label }, ""))) break;
          saved += 1;
        }
        if (saved) flashToast(`${saved} decision${saved === 1 ? "" : "s"} answered with Jev's picks`);
        await rebuild();
      });
    bulk.appendChild(take);
  }
  if (sum.open) {
    const leave = document.createElement("button");
    leave.className = "wf-dec-delegate";
    leave.textContent = `🤖 Let the agent decide ${sum.open === 1 ? "it" : `all ${sum.open}`}`;
    leave.title =
      "Hand every open decision back to the agent: the next round chooses (the recommendation unless what it learns argues otherwise) and says which and why in its hand-off";
    leave.onclick = () =>
      busyButton(leave, async () => {
        if (
          !(await uiConfirm(
            `Let the agent decide ${m.open.map((d) => d.id).join(", ")}? The next round chooses each one itself and reports its choice in the hand-off.`,
            "Let it decide"
          ))
        )
          return;
        let saved = 0;
        for (const d of m.open) {
          if (!(await save("answer_workflow_decision", { id: d.id, answer: AGENT_DECIDES }, ""))) break;
          saved += 1;
        }
        if (saved) flashToast(`${saved} decision${saved === 1 ? "" : "s"} left to the agent`);
        await rebuild();
      });
    bulk.appendChild(leave);
  }
  if (bulk.children.length) head.appendChild(bulk);
  body.appendChild(head);

  if (!sum.total) {
    const empty = document.createElement("div");
    empty.className = "wf-dec-empty";
    empty.innerHTML =
      `<div class="wf-dec-empty-mark">❓</div><p>No decisions yet.</p>` +
      `<p class="dim">When an agent needs you to choose, it lists the question in its hand-off as ` +
      `<code>- [D1] question — options: a) … b) … — recommended: a</code>, and it lands here.</p>`;
    body.appendChild(empty);
    return;
  }

  // ── Filter + search.
  const tools = document.createElement("div");
  tools.className = "wf-dec-tools";
  const seg = document.createElement("div");
  seg.className = "wf-seg";
  for (const [key, label] of [
    ["open", `Open (${sum.open})`],
    ["answered", `Settled (${sum.answered + sum.dropped})`],
    ["all", `All (${sum.total})`],
  ]) {
    const b = document.createElement("button");
    b.textContent = label;
    if (ts.decFilter === key) b.classList.add("on");
    b.onclick = () => {
      if (ts.decFilter === key) return;
      ts.decFilter = key;
      buildWorkflowView(root, project, slug);
    };
    seg.appendChild(b);
  }
  const search = document.createElement("input");
  search.type = "search";
  search.className = "wf-dec-search";
  search.placeholder = "Search decisions…";
  search.value = ts.decQuery;
  tools.append(seg, search);
  body.appendChild(tools);

  const list = document.createElement("div");
  list.className = "wf-decisions";
  body.appendChild(list);
  const paint = () => {
    list.innerHTML = "";
    const rows = filterDecisions(m, ts.decFilter, ts.decQuery);
    if (!rows.length) {
      const none = document.createElement("p");
      none.className = "hint";
      none.textContent = ts.decQuery
        ? "No decision matches."
        : ts.decFilter === "open"
          ? "Nothing is waiting on you — every decision is settled."
          : "Nothing here yet.";
      list.appendChild(none);
      return;
    }
    for (const d of rows) list.appendChild(d.status === "open" ? openCard(d) : settledCard(d));
  };
  search.oninput = () => {
    ts.decQuery = search.value;
    paint();
  };

  function cardHead(d, extra = "") {
    const age = decisionAge(d, iteration);
    const h = document.createElement("div");
    h.className = "wf-decision-head";
    h.innerHTML =
      `<span class="wf-decision-id">${escapeHtml(d.id)}</span>` +
      `<span class="wf-decision-text">${wfInlineMd(d.text)}</span>` +
      extra;
    const meta = document.createElement("div");
    meta.className = "wf-decision-meta";
    if (age.text) {
      const a = document.createElement("span");
      a.textContent = age.text;
      if (age.stale && d.status === "open") a.className = "wf-decision-stale";
      meta.appendChild(a);
    }
    return [h, meta];
  }

  function openCard(d) {
    const card = document.createElement("section");
    card.className = "wf-decision open";
    const [h, meta] = cardHead(d);
    card.append(h, meta);
    if (d.options.length) {
      const opts = document.createElement("div");
      opts.className = "wf-decision-options";
      for (const o of d.options) {
        const b = document.createElement("button");
        b.type = "button";
        b.className = `wf-decision-option${o.recommended ? " recommended" : ""}`;
        b.innerHTML =
          `<span class="wf-decision-key">${escapeHtml(o.key)}</span>` +
          `<span class="wf-decision-option-text">${wfInlineMd(o.text)}</span>` +
          (o.recommended ? `<span class="wf-chip wf-done">recommended</span>` : "") +
          (jevPicks[d.id] && jevPicks[d.id].label === o.key
            ? `<span class="wf-chip wf-jev" title="Jev picks this option">Jev · ${Math.round(jevPicks[d.id].p * 100)}%</span>`
            : "");
        b.title = `Answer ${d.id} with ${o.key}`;
        b.onclick = () => busyButton(b, () => answer(d.id, o.label));
        opts.appendChild(b);
      }
      card.appendChild(opts);
    }
    if (d.recommendedText) {
      const rec = document.createElement("div");
      rec.className = "wf-decision-rec";
      rec.innerHTML = `<span class="wf-chip wf-done">recommended</span> ${wfInlineMd(d.recommendedText)}`;
      card.appendChild(rec);
    }
    const free = document.createElement("div");
    free.className = "wf-decision-free";
    const ta = document.createElement("textarea");
    ta.rows = 2;
    ta.placeholder = d.options.length ? "Or answer in your own words… (⌘↵)" : "Your answer… (⌘↵)";
    free.appendChild(ta);
    card.appendChild(free);

    const actions = document.createElement("div");
    actions.className = "wf-inline-actions wf-decision-actions";
    const send = document.createElement("button");
    send.className = "primary";
    send.textContent = "Answer";
    send.disabled = true;
    ta.oninput = () => (send.disabled = !ta.value.trim());
    send.onclick = () => busyButton(send, () => answer(d.id, ta.value.trim()));
    ta.onkeydown = (ev) => {
      if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey) && ta.value.trim()) {
        ev.preventDefault();
        send.click();
      }
    };
    const recOpt = d.options.find((o) => o.recommended);
    if (recOpt || d.recommendedText) {
      const take = document.createElement("button");
      take.textContent = "✓ Take the recommendation";
      take.title = recOpt ? `Answer with ${recOpt.label}` : `Answer: ${d.recommendedText}`;
      take.onclick = () => busyButton(take, () => answer(d.id, recOpt ? recOpt.label : d.recommendedText));
      actions.appendChild(take);
    }
    actions.appendChild(send);
    const delegate = document.createElement("button");
    delegate.className = "wf-dec-delegate";
    delegate.textContent = "🤖 Let the agent decide";
    delegate.title = "The next round chooses itself — the recommendation unless what it learns argues otherwise — and says which and why";
    delegate.onclick = () => busyButton(delegate, () => answer(d.id, AGENT_DECIDES));
    actions.appendChild(delegate);
    const talk = document.createElement("button");
    talk.textContent = "💬 Discuss…";
    talk.title = "Open a discussion about this decision with an agent that knows the item";
    talk.onclick = () => busyButton(talk, () => wfDiscuss(item, { topic: decisionTopic(d) }));
    const dropBtn = document.createElement("button");
    dropBtn.className = "wf-decision-drop";
    dropBtn.textContent = "Drop";
    dropBtn.title = "Nobody needs to answer this any more — it stops being handed to rounds";
    dropBtn.onclick = () => busyButton(dropBtn, () => drop(d.id));
    actions.append(talk, dropBtn);
    card.appendChild(actions);
    return card;
  }

  function settledCard(d) {
    const card = document.createElement("section");
    card.className = `wf-decision settled ${d.status}`;
    const pill =
      d.status === "dropped"
        ? `<span class="wf-chip">dropped</span>`
        : d.delegated
          ? `<span class="wf-chip wf-pr">agent decides · ${escapeHtml(d.state)}</span>`
        : `<span class="wf-chip ${d.deliveredIteration || d.state !== "goes to the next round" ? "wf-done" : "wf-review"}">${escapeHtml(d.state)}</span>`;
    const [h, meta] = cardHead(d, pill);
    card.append(h, meta);
    if (d.status === "answered") {
      const a = document.createElement("div");
      a.className = `wf-decision-answer${d.delegated ? " delegated" : ""}`;
      a.innerHTML = d.delegated
        ? `<span class="wf-decision-answer-mark">🤖</span> Left to the agent — it chooses and reports its choice in the hand-off`
        : `<span class="wf-decision-answer-mark">→</span> ${wfInlineMd(d.answer)}`;
      card.appendChild(a);
    }
    const actions = document.createElement("div");
    actions.className = "wf-inline-actions wf-decision-actions";
    const change = document.createElement("button");
    change.textContent = d.status === "answered" ? (d.delegated ? "Decide it myself…" : "Change answer…") : "Answer it after all…";
    change.onclick = () =>
      busyButton(change, async () => {
        const text = await uiTextPrompt(`${d.id}: ${d.text}`, d.delegated ? "" : d.answer, "Answer");
        if (text && text.trim()) await answer(d.id, text.trim());
      });
    actions.appendChild(change);
    card.appendChild(actions);
    return card;
  }

  paint();
}

async function renderWfPrsView(body, root, item) {
  body.innerHTML = "";
  const board = prBoard(item);
  body.classList.add("wf-wide-view");
  const bar = document.createElement("div");
  bar.className = "wf-doc-tools wf-itemprs-bar";
  const line = document.createElement("span");
  line.className = "wf-itemprs-summary-line";
  line.textContent = `${prCountsText(board.counts)} · ${checkedAgo(board.checkedAt)}`;
  if (board.errors) {
    const w = document.createElement("span");
    w.className = "wf-warn";
    w.textContent = ` · ${board.errors} not reached on the last refresh`;
    line.appendChild(w);
  }
  const refresh = document.createElement("button");
  refresh.className = "icon-btn wide";
  refresh.innerHTML = `${svgIcon("reload", 12)}<span>Refresh all</span>`;
  refresh.title = "Ask GitHub about every PR of this item now, several at a time";
  refresh.onclick = () =>
    busyButton(refresh, async () => {
      try {
        await invoke("refresh_workflow_pr", { project: item.project, slug: item.slug, force: true });
      } catch (e) {
        flashToast(`Refresh failed: ${e}`);
      }
      await refreshWorkflows();
      const fresh = wfItem(item.project, item.slug) || item;
      renderWfPrsView(body, root, fresh);
    });
  const openAll = document.createElement("button");
  openAll.className = "icon-btn wide";
  const live = board.groups.flatMap((g) => g.prs).filter((p) => p.state !== "MERGED" && p.state !== "CLOSED");
  openAll.innerHTML = `${svgIcon("external-link", 12)}<span>Open ${live.length} open PR${live.length === 1 ? "" : "s"}</span>`;
  openAll.disabled = !live.length;
  openAll.onclick = () => openLinks(live.map((p) => p.url));
  bar.append(line, refresh, openAll);
  body.appendChild(bar);
  // Groups flow into columns when the tab is wide enough.
  const grid = document.createElement("div");
  grid.className = "wf-itemprs-grid";
  body.appendChild(grid);

  for (const g of board.groups) {
    const sec = document.createElement("section");
    sec.className = "wf-tl-card wf-itemprs-group";
    if (g.title) {
      const h = document.createElement("div");
      h.className = "wf-tl-head";
      const t = document.createElement("span");
      t.className = "wf-tl-title";
      t.textContent = g.title;
      h.appendChild(t);
      if (g.state) {
        const b = document.createElement("span");
        b.className = `wf-chip wf-wave-chip wf-wave-chip-${g.state}`;
        b.textContent = waveStateLabel(g.state);
        h.appendChild(b);
      }
      const n = document.createElement("span");
      n.className = "wf-tl-date";
      n.textContent = `${g.prs.length} PR${g.prs.length === 1 ? "" : "s"}`;
      h.appendChild(n);
      sec.appendChild(h);
    }
    if (!g.prs.length) {
      const p = document.createElement("p");
      p.className = "dim";
      p.textContent = "No PR yet.";
      sec.appendChild(p);
    }
    for (const pr of g.prs) {
      const row = document.createElement("div");
      row.className = "wf-itemprs-row";
      row.appendChild(wfPrStateChip(item, root, pr));
      const facts = document.createElement("span");
      facts.className = "wf-itemprs-facts dim";
      const bits = [pr.primary ? "primary" : "linked"];
      if (pr.stack) bits.push(`stack ${prStackLabel(pr)}`);
      if (pr.headRef) bits.push(pr.baseRef ? `${pr.headRef} → ${pr.baseRef}` : pr.headRef);
      facts.textContent = bits.join(" · ");
      row.appendChild(facts);
      if (pr.unanswered > 0) {
        const t = document.createElement("span");
        t.className = "wf-itemprs-threads";
        t.textContent = `${pr.unanswered} thread${pr.unanswered === 1 ? "" : "s"} to answer`;
        row.appendChild(t);
      }
      if (pr.error) {
        const e = document.createElement("span");
        e.className = "wf-warn wf-itemprs-error";
        e.textContent = `not refreshed: ${pr.error}`;
        row.appendChild(e);
      }
      const more = document.createElement("button");
      more.className = "icon-btn mini";
      more.innerHTML = svgIcon("kebab", 14);
      more.title = "This PR's actions";
      more.onclick = (ev) => {
        ev.stopPropagation();
        const r = more.getBoundingClientRect();
        showContextMenu(r.left, r.bottom, wfPrMenu(item, pr, root));
      };
      row.appendChild(more);
      sec.appendChild(row);
    }
    grid.appendChild(sec);
  }
}
