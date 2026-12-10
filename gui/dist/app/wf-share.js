/// The share dialog: sections on the left, a live preview on the right, the
/// destinations underneath. The core rule it exists to keep: **the preview IS
/// the payload** — every destination sends exactly the markdown on screen
/// (the backend's pure builder composes it), so nothing leaves the machine
/// unseen. Section presets + availability are the pure model in wf-share.js.
/// The share destinations that post to a ticket, and the tracker each names.
const TRACKER_DESTS = new Map([
  ["jira", "Jira"],
  ["linear", "Linear"],
]);

async function wfShareDialog(item) {
  const home = ws();
  let settings = { slackWebhook: "", discordWebhook: "", notifyWebhook: "off" };
  try {
    settings = await invoke("get_workflow_share_settings");
  } catch (e) {
    void e; // webhooks just show as unconfigured
  }
  const forms = (which) => {
    const f = wfExplainFormsFor(item, which);
    return !!(f && f.md);
  };
  const model = shareModel({
    hasPlan: wfHasPlanPhase(item),
    has: {
      handoff: !!item.handoff,
      explainPlan: forms("plan"),
      explainDiff: forms("diff"),
      drift: forms("drift"),
    },
    chat: {
      slack: { via: settings.slackVia || "agent", skill: settings.slackSkill || "", clientConfigured: !!settings.slackWebhookSet },
      discord: { via: settings.discordVia || "agent", skill: settings.discordSkill || "", clientConfigured: !!settings.discordWebhookSet },
    },
    trackers: {
      primary: settings.primaryTracker || "jira",
      jira: {
        configured: !!settings.jiraSite,
        clientConfigured: !!(settings.jiraSite && settings.jiraEmail && settings.jiraTokenSet),
        via: settings.jiraVia || "agent",
        skill: settings.jiraSkill || "",
      },
      linear: {
        configured: !!settings.linearWorkspace,
        clientConfigured: !!settings.linearKeySet,
        via: settings.linearVia || "agent",
        skill: settings.linearSkill || "",
      },
    },
    preset: "packet",
  });

  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = document.createElement("div");
  box.className = "dialog-box wf-share-box";
  const msg = document.createElement("p");
  msg.textContent = `Share “${item.meta.title || item.slug}”`;
  box.appendChild(msg);

  const layout = document.createElement("div");
  layout.className = "wf-share-layout";
  const side = document.createElement("div");
  side.className = "wf-share-side";
  const preview = document.createElement("div");
  preview.className = "wf-share-preview wf-md";
  layout.append(side, preview);
  box.appendChild(layout);

  const checks = {};
  const checkboxes = {};
  let current = ""; // the latest composed markdown — what every send uses
  let buildSeq = 0;
  const sizeNote = document.createElement("span");
  sizeNote.className = "dim";
  const rebuild = async () => {
    const seq = ++buildSeq;
    try {
      const md = await invoke("build_workflow_share", {
        project: item.project,
        slug: item.slug,
        sections: sectionsFromChecks(checks),
      });
      if (seq !== buildSeq) return; // a newer rebuild superseded this one
      current = md;
      preview.innerHTML = "";
      renderMarkdown(preview, md);
      sizeNote.textContent = `${md.length.toLocaleString()} characters`;
    } catch (e) {
      if (seq === buildSeq) preview.innerHTML = `<p class="hint">failed: ${escapeHtml(e)}</p>`;
    }
  };

  // Preset picker — a preset just sets the checkboxes; they stay editable.
  const presetRow = document.createElement("label");
  presetRow.className = "wf-share-preset";
  presetRow.textContent = "Preset ";
  const presetSel = document.createElement("select");
  for (const p of model.presets) {
    const o = document.createElement("option");
    o.value = p.id;
    o.textContent = p.label;
    if (p.id === model.preset) o.selected = true;
    presetSel.appendChild(o);
  }
  presetSel.onchange = () => {
    const wanted = presetSections(presetSel.value);
    for (const s of model.sections) {
      if (s.disabled) continue;
      checks[s.id] = wanted[s.id];
      checkboxes[s.id].checked = wanted[s.id];
    }
    rebuild();
  };
  presetRow.appendChild(presetSel);
  side.appendChild(presetRow);

  for (const s of model.sections) {
    checks[s.id] = s.checked;
    const row = document.createElement("label");
    row.className = "wf-share-section" + (s.disabled ? " disabled" : "");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = s.checked;
    cb.disabled = !!s.disabled;
    cb.onchange = () => {
      checks[s.id] = cb.checked;
      rebuild();
    };
    checkboxes[s.id] = cb;
    const text = document.createElement("span");
    text.innerHTML =
      `<span class="wf-share-section-label">${escapeHtml(s.label)}</span>` +
      `<span class="dim">${escapeHtml(s.detail)}</span>`;
    row.append(cb, text);
    side.appendChild(row);
  }
  side.appendChild(sizeNote);

  // The explanation trees travel in the saved page only: the drawings need a
  // page to sit in, and every other destination carries the markdown.
  let explainDepth = "none";
  const explained = SHARE_EXPLAIN_PAIRS.some((p) => {
    const f = wfExplainFormsFor(item, p.which);
    return f && (f.md || f.html);
  });
  if (explained) {
    explainDepth = "all";
    const row = document.createElement("label");
    row.className = "wf-share-section wf-share-explain";
    const text = document.createElement("span");
    text.innerHTML =
      `<span class="wf-share-section-label">Explanation drawings</span>` +
      `<span class="dim">Drawings, views and write-ups, browsable like clash's explanation tab — in the saved .html only</span>`;
    const sel = document.createElement("select");
    for (const d of SHARE_EXPLAIN_DEPTHS) {
      const o = document.createElement("option");
      o.value = d.value;
      o.textContent = d.label;
      if (d.value === explainDepth) o.selected = true;
      sel.appendChild(o);
    }
    const outline = document.createElement("span");
    outline.className = "dim wf-share-outline";
    const showOutline = async () => {
      try {
        const groups = await wfShareExplanations(item, explainDepth, false);
        const lines = explainOutline(groups);
        outline.textContent = lines.length ? lines.join(" · ") : "nothing at this depth";
      } catch (e) {
        outline.textContent = `failed: ${e}`;
      }
    };
    sel.onchange = () => {
      explainDepth = sel.value;
      showOutline();
    };
    text.append(sel, outline);
    row.append(text);
    side.appendChild(row);
    showOutline();
  }

  const done = () => {
    backdrop.remove();
    if (typeof fitAll === "function") fitAll();
  };

  // Destinations: each sends `current` — the previewed document, nothing
  // else. The dialog stays open so one composition can go several places.
  const actions = document.createElement("div");
  actions.className = "modal-actions wf-share-actions";
  const closeBtn = document.createElement("button");
  closeBtn.textContent = "Close";
  closeBtn.onclick = done;
  actions.appendChild(closeBtn);
  for (const d of model.destinations) {
    const b = document.createElement("button");
    b.textContent = d.label;
    if (d.id === "clipboard") b.className = "primary";
    if (!d.enabled) {
      b.disabled = true;
      b.title = d.hint;
      actions.appendChild(b);
      continue;
    }
    b.onclick = () =>
      busyButton(b, async () => {
        try {
          if (d.id === "clipboard") {
            await invoke("clipboard_write_text", { text: current });
            flashToast("Markdown copied");
          } else if (d.id === "md" || d.id === "html") {
            let palette = null;
            if (d.id === "html") {
              const look = await pickShareExportTheme();
              if (look === null) return;
              palette = look;
            }
            const seed = await invoke("default_share_export_path", {
              project: item.project,
              slug: item.slug,
              format: d.id,
            });
            const path = await pickSavePath(
              seed,
              d.id === "html" ? "Save the share page" : "Save the share document",
              d.id === "html"
                ? [{ name: "Web page", extensions: ["html"] }]
                : [{ name: "Markdown", extensions: ["md"] }]
            );
            if (!path) return;
            let content = current;
            if (d.id === "html") {
              // One self-contained page: the document (markdown + mermaid →
              // inline SVG) plus the chosen explanation levels, browsed by the
              // page's own viewer (wf-share.js `shareViewer`).
              let explanations = [];
              try {
                showProgress("Rendering the page…");
                explanations = await wfShareExplanations(item, explainDepth, true);
                content = shareHtmlDocument(
                  item.meta.title || item.slug,
                  await renderMarkdownForExport(current),
                  explanations,
                  { palette: palette === "system" ? null : palette }
                );
              } finally {
                hideProgress();
              }
            }
            const written = await invoke("export_workflow_share", {
              project: item.project,
              slug: item.slug,
              format: d.id,
              content,
              path,
            });
            flashActionToast(`Saved ${written.split("/").pop()}`, [
              {
                label: navigator.platform.startsWith("Mac") ? "Reveal in Finder" : "Show in folder",
                run: () => invoke("explorer_reveal", { path: written }).catch((e) => uiAlert(`${e}`)),
              },
              { label: "Copy path", run: () => copyText(written, "path") },
            ]);
          } else if (d.route === "agent") {
            // clash hands the document to a Claude session and stops there —
            // through the named skill when there is one, otherwise through
            // whatever the session has connected. A tracker still needs a
            // ticket: nothing else can guess which one, and the prompt carries
            // the rest.
            let ticket = null;
            if (TRACKER_DESTS.has(d.id)) {
              const name = TRACKER_DESTS.get(d.id);
              const asked = await uiPrompt(
                d.skill
                  ? `Post to ${name} with the ${d.skill} skill — ticket key`
                  : `Post to ${name} from an agent session — ticket key`,
                item.meta.ticket ||
                  detectTicketKey(item.meta.title, item.meta.branch, item.slug)
              );
              if (!asked || !asked.trim()) return;
              ticket = asked.trim().toUpperCase();
            }
            // It spends tokens and posts something outward-facing with none of
            // clash's credentials behind it, so it asks first — once, naming
            // what will actually do the posting.
            const target = d.label.replace(/^(Send to|Post to) /, "").replace("…", "");
            if (
              !(await uiConfirm(
                `Send this to ${target} from an agent session? ` +
                  (d.skill
                    ? `It will use the ${d.skill} skill, falling back to the tools that session has connected.`
                    : "It will use the tools that session has connected — an MCP server for it, say.") +
                  " Spends tokens.",
                "Send"
              ))
            )
              return;
            const agent = await pickWfAgent(item, `share to ${d.id}`);
            if (agent === null) return;
            const sid = await invoke("share_workflow_via_agent", {
              project: item.project,
              slug: item.slug,
              destination: d.id,
              skill: d.skill || null,
              text: current,
              ticket,
              agent,
              cols: 120,
              rows: 40,
            });
            await refreshSessions();
            // Open it: the session is doing something outward-facing on your
            // behalf, and a post you cannot watch is a post you cannot check.
            await openSession(sid, wfSessionName(item, `share to ${d.id}`), { home });
            flashToast(
              d.skill
                ? `Handed the share to ${d.skill} — watch the session`
                : "Handed the share to an agent session — watch it post"
            );
            if (ticket && ticket !== (item.meta.ticket || "")) {
              item.meta.ticket = ticket;
              invoke("set_workflow_item_settings", {
                project: item.project,
                slug: item.slug,
                ticket,
              }).catch(() => {});
            }
          } else if (TRACKER_DESTS.has(d.id)) {
            // One comment on a ticket; the key is pre-filled from the item's
            // remembered ticket, else detected from title/branch/slug — and
            // remembered after a successful post so the next share is
            // one confirmation away.
            const ticket = await uiPrompt(
              `Post to ${TRACKER_DESTS.get(d.id)} — ticket key`,
              item.meta.ticket ||
                detectTicketKey(item.meta.title, item.meta.branch, item.slug)
            );
            if (!ticket || !ticket.trim()) return;
            const key = ticket.trim().toUpperCase();
            const truncated = await invoke("share_workflow_ticket", {
              tracker: d.id,
              ticket: key,
              text: current,
            });
            flashToast(`Posted to ${key}${truncated ? " (truncated to fit)" : ""}`);
            if (key !== (item.meta.ticket || "")) {
              item.meta.ticket = key; // this dialog's own pre-fill
              invoke("set_workflow_item_settings", {
                project: item.project,
                slug: item.slug,
                ticket: key,
              }).catch(() => {}); // remembering is best-effort, never the send
            }
          } else {
            // slack / discord — the backend truncates to the service limit
            // and says so, rather than letting the tail vanish silently.
            const truncated = await invoke("share_workflow_webhook", {
              kind: d.id,
              text: current,
            });
            flashToast(`Sent to ${d.label.replace("Send to ", "")}${truncated ? " (truncated to fit)" : ""}`);
          }
        } catch (e) {
          uiAlert(`${d.label} failed: ${e}`);
        }
      });
    actions.appendChild(b);
  }
  box.appendChild(actions);
  // What the outward destinations rest on, and whether each works. Coming
  // back from Settings reopens the dialog, so its buttons follow the change.
  const needs = connHintsEl(
    model.destinations.filter((d) => d.route !== "local").map((d) => d.id),
    {
      backdrop,
      repaint: () => {
        done();
        wfShareDialog(item);
      },
    }
  );
  if (needs) box.appendChild(needs);

  backdrop.appendChild(box);
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  wireBackdropDismiss(backdrop, () => done());
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") done();
  });
  setTimeout(() => closeBtn.focus(), 0);
  rebuild();
}

/// The explanation trees for the saved share page, one chapter each
/// (`shareExplanationChapter`). Reads only through the explanation readers,
/// which serve whitelisted documents — nothing of clash's own bookkeeping can
/// come through here. `render` fetches and renders each level's two forms;
/// without it only the outline is known.
/// Which colours a saved `.html` page uses: one clash theme (the one on
/// screen first), or the reader's OS light/dark. Resolves to a
/// `shareThemePalette` result, "system", or null when cancelled.
async function pickShareExportTheme() {
  const current = THEMES[state.settings.theme] ? state.settings.theme : "clash-dark";
  const others = Object.keys(THEMES).filter((id) => id !== current);
  const picked = await uiListChoice({
    message: "Colours of the saved page?",
    items: [
      { label: `${THEMES[current].label} — the theme clash is using`, value: current },
      { label: "Follow the reader's system", detail: "Light or dark, with a toggle on the page", value: "system" },
      ...others.map((id) => ({ label: THEMES[id].label, detail: `${THEMES[id].dark ? "dark" : "light"}${THEMES[id].gradient ? (THEMES[id].gradient.fx ? " animated" : " gradient") : ""}`, value: id })),
    ],
  });
  if (picked === null || picked === "system") return picked;
  return shareThemePalette(picked, THEMES[picked]);
}

async function wfShareExplanations(item, depth, render) {
  const groups = [];
  for (const pair of SHARE_EXPLAIN_PAIRS) {
    const forms = wfExplainFormsFor(item, pair.which);
    const hasOverview = !!(forms && (forms.md || forms.html));
    let tree = [];
    try {
      tree = (await invoke("get_workflow_explain_tree", { project: item.project, slug: item.slug, target: pair.target })) || [];
    } catch (_) {
      tree = [];
    }
    const levels = explainLevelsToShare(tree, depth, hasOverview);
    if (!levels.length) continue;
    const docs = {};
    if (render) {
      const files = WF_DOC_PAIRS[pair.which];
      for (const l of levels) {
        const read = async (form) => {
          if (l.node)
            return invoke("get_workflow_explain_node", {
              project: item.project,
              slug: item.slug,
              target: pair.target,
              node: l.node,
              form,
            });
          const doc = form === "html" ? files.html : files.md;
          const text = await invoke("get_workflow_doc", { project: item.project, slug: item.slug, doc });
          if (form === "md" && !text.trim() && files.legacy)
            return invoke("get_workflow_doc", { project: item.project, slug: item.slug, doc: files.legacy });
          return text;
        };
        const md = (await read("md")) || "";
        const views = {};
        for (const v of l.views || []) {
          try {
            views[v.id] = await invoke("get_workflow_explain_node", {
              project: item.project,
              slug: item.slug,
              target: pair.target,
              node: l.node,
              form: "html",
              view: v.id,
            });
          } catch (e) {
            dlog(`share: view ${v.id} of ${pair.target}/${l.node || "overview"} unreadable: ${e}`);
          }
        }
        const anchor = shareAnchor(pair.target, l.node);
        docs[l.node] = {
          bodyHtml: md.trim() ? await renderMarkdownForExport(md, `${anchor}--`) : "",
          frameHtml: (await read("html")) || "",
          views,
        };
      }
    }
    groups.push(shareExplanationChapter(pair, levels, docs));
  }
  return groups;
}

/// The review-round composer: one dialog holding the whole shape of the round
/// — what will be reviewed, how deep, where the findings go — before anything
/// launches. Replaces two stacked uiChoice dialogs, which never showed the
/// publish question and the depth question on the same screen. Pure model in
/// wf-review.js. Resolves { depth, publish } or null on cancel.
/// `target` overrides the derived one for `drift`, and `self-review` opens
/// the code review with "post a verdict" picked. Plan/diff stay derived — the
/// backend ignores an explicit value for them anyway, so asking would be
/// theatre.
function wfComposeReviewRound(item, { prUrls = null, target = null, refresh = [] } = {}) {
  return new Promise((resolve) => {
    const t = target === "self-review" && !wfCanSelfReview(item) ? null : target;
    const own = t || wfReviewTarget(item);
    const model = reviewRoundModel({
      round: wfNextReviewRound(item, own === "self-review" ? "diff" : own),
      target: own,
      canVerdict: wfCanSelfReview(item),
      verdictRound: wfNextReviewRound(item, "self-review"),
      hasPr: wfHasPr(item),
      prNumber: item.meta.pr ? item.meta.pr.number : 0,
      prDraft: !!(item.meta.pr && item.meta.pr.draft),
      // Which changes the round reads is a dimension of the round on a
      // multi-repo item, so it belongs in this dialog rather than in a second
      // one nobody would find.
      prs: itemPrs(item.meta, item.prStack, item.prNames),
      // A launch that already named its PRs (a per-PR menu, a re-open) opens
      // with those rows checked — the dialog still shows the choice, so the
      // scope of the round is never something the human has to remember
      // having picked. A stacked item's code round reads the whole stack.
      prUrls:
        prUrls ||
        (own === "diff" || own === "drift"
          ? prStackUrls(itemPrs(item.meta, item.prStack, item.prNames))
          : null),
      interactionDefault: item.meta.interactionDefault || "",
      // Remember the last round's answer for this item: someone who wants the
      // loop hands-off wants it every round, and someone who reads findings
      // first always does.
      autoApplyDefault: !!(item.meta.review && item.meta.review.autoApply),
    });

    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review";
    const msg = document.createElement("p");
    msg.textContent = model.title;
    box.appendChild(msg);
    const intro = document.createElement("p");
    intro.className = "dialog-detail";
    intro.textContent = model.intro;
    box.appendChild(intro);
    // Shown while the round ends in a verdict: what will be posted where,
    // and the two cases GitHub changes.
    const notice = document.createElement("p");
    notice.className = "dialog-detail";
    notice.hidden = true;
    if (model.verdict) notice.textContent = model.verdict.notice;
    box.appendChild(notice);
    // The choices scroll, the actions don't: a multi-repo item adds a scope
    // group with a row per PR, and the fourth group was enough to push
    // "Launch round" off the bottom of a short window.
    const body = document.createElement("div");
    body.className = "wf-review-body";
    box.appendChild(body);

    const buildGroup = (group, name) => {
      const fs = document.createElement("fieldset");
      fs.className = "wf-review-group";
      const lg = document.createElement("legend");
      lg.textContent = group.legend;
      fs.appendChild(lg);
      for (const c of group.choices) {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "radio";
        input.name = name;
        input.value = c.value;
        input.checked = c.value === group.default;
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = c.label;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = c.detail;
        text.appendChild(label);
        text.appendChild(detail);
        row.appendChild(input);
        row.appendChild(text);
        fs.appendChild(row);
      }
      body.appendChild(fs);
      return fs;
    };
    /// The scope group is checkboxes, not radios: a cross-repo change is one
    /// change, so "the API PR and the web PR" is a legitimate round. The
    /// local-diff row is the "no PR scope" state made visible — checking it
    /// clears the PRs and checking a PR clears it, because reading your own
    /// branch and reading a PR's diff from the forge are alternative sources
    /// for the same repository's change.
    const buildScope = (group) => {
      const fs = document.createElement("fieldset");
      fs.className = "wf-review-group";
      const lg = document.createElement("legend");
      lg.textContent = group.legend;
      fs.appendChild(lg);
      const rows = [];
      const mk = (c, local) => {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.value = c.value;
        input.checked = !!c.checked;
        input.dataset.local = local ? "1" : "";
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = c.label;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = c.detail;
        text.append(label, detail);
        row.append(input, text);
        fs.appendChild(row);
        rows.push({ input, local, linked: !!c.linked, label, detail, text, el: row });
        return input;
      };
      mk(group.local, true);
      // The PRs as a compact grid of `repo#n · state` tiles: ten full-width
      // rows of the same sentence buried the one choice that differs.
      const grid = document.createElement("div");
      grid.className = "wf-scope-grid";
      fs.appendChild(grid);
      const folded = [];
      for (const c of group.choices) {
        mk(c, false);
        const row = rows[rows.length - 1];
        const el = row.el;
        el.classList.add("wf-scope-tile");
        el.title = `${c.value}\n${c.detail}`;
        row.detail.textContent = "";
        row.detail.hidden = true;
        if (c.state) {
          const st = document.createElement("span");
          st.className = `wf-chip wf-pr-state wf-pr-state-${c.state}`;
          st.textContent = c.state;
          row.text.appendChild(st);
        }
        grid.appendChild(el);
        if (c.settled && !c.checked) {
          el.hidden = true;
          folded.push(el);
        }
      }
      if (folded.length) {
        const more = document.createElement("button");
        more.type = "button";
        more.className = "wf-scope-more";
        more.textContent = `+ ${folded.length} merged or closed`;
        more.onclick = () => {
          for (const el of folded) el.hidden = false;
          more.remove();
        };
        fs.appendChild(more);
      }
      fs.addEventListener("change", (e) => {
        const hit = rows.find((r) => r.input === e.target);
        if (!hit) return;
        if (hit.local && hit.input.checked) {
          for (const r of rows) if (!r.local) r.input.checked = false;
        } else if (!hit.local && hit.input.checked) {
          for (const r of rows) if (r.local) r.input.checked = false;
        }
        // Nothing checked is not a round: fall back to the local diff, which
        // is what an unscoped code round has always read.
        if (!rows.some((r) => r.input.checked)) {
          const local = rows.find((r) => r.local);
          if (local) local.input.checked = true;
        }
      });
      body.appendChild(fs);
      return { fs, rows };
    };

    // A null group means the dimension has one real answer — render nothing
    // and use the fallback, instead of offering a choice that isn't one.
    // Scope goes first: it decides *what* is reviewed, and the rest of the
    // dialog is how.
    const scope = model.prScope ? buildScope(model.prScope) : null;
    // Asked second, beside the other dimensions — as a dropdown at the bottom
    // of a scrolling body it was a question nobody saw being asked.
    const agentGroup = wfAgentGroup(item);
    body.appendChild(agentGroup.fs);
    const depthGroup = model.depth ? buildGroup(model.depth, "wf-review-depth") : null;
    // A code review or verdict may run as a read-only team (docs/teams.md):
    // a deep round defaults to it, and the default follows the depth until
    // the group is touched. Claude Code only, so it hides for other agents.
    const teamModel =
      own === "diff" || own === "self-review"
        ? reviewTeamGroup({ presets: state.teamPresets || [], enabled: teamsOn() })
        : null;
    const teamGroup = teamModel
      ? buildGroup(
          { ...teamModel, default: teamModel.defaultFor(model.depth ? model.depth.default : "standard") },
          "wf-review-team"
        )
      : null;
    const isClaude = () => (agentGroup.value() || "claude") === "claude";
    if (teamGroup) {
      let touched = false;
      teamGroup.addEventListener("change", () => (touched = true));
      const syncTeam = () => (teamGroup.hidden = !isClaude());
      agentGroup.fs.addEventListener("change", syncTeam);
      wfAgentSettings().then(syncTeam, () => {});
      if (depthGroup)
        depthGroup.addEventListener("change", () => {
          if (touched) return;
          const want = teamModel.defaultFor(picked(depthGroup, "standard"));
          const el = teamGroup.querySelector(`input[value="${want}"]`);
          if (el) el.checked = true;
        });
    }
    const publishGroup = model.publish ? buildGroup(model.publish, "wf-review-publish") : null;
    const interactionGroup = buildGroup(model.interaction, "wf-review-interaction");
    const picked = (fs, fallback) => {
      const el = fs && fs.querySelector("input:checked");
      return el ? el.value : fallback;
    };
    const scopeUrls = () =>
      scope ? scope.rows.filter((r) => !r.local && r.input.checked).map((r) => r.input.value) : [];
    const isVerdict = () => picked(publishGroup, "local") === "verdict";
    // Scoping a round to a *linked* PR moves the findings' only sane
    // destination: that PR's files are in another repository, so they cannot
    // be annotations on this item's diff. Pre-select "post to the PR" rather
    // than let the round end with findings nobody can see — the human can
    // still change it back.
    if (scope && publishGroup) {
      scope.fs.addEventListener("change", () => {
        if (!scope.rows.some((r) => r.linked && r.input.checked)) return;
        // A verdict already posts on the PRs it is about.
        if (isVerdict()) return;
        const post = publishGroup.querySelector('input[value="pr-comments"]');
        if (post) post.checked = true;
      });
    }

    // One checkbox rather than a fourth radio group: it is a yes/no
    // pre-authorization, and the round's report is what decides whether
    // anything actually gets applied.
    const applyRow = document.createElement("label");
    applyRow.className = "wf-review-opt wf-review-apply";
    const applyBox = document.createElement("input");
    applyBox.type = "checkbox";
    applyBox.checked = !!model.autoApply.default;
    const applyText = document.createElement("span");
    applyText.className = "wf-review-opt-text";
    const applyLabel = document.createElement("span");
    applyLabel.className = "wf-review-opt-label";
    applyLabel.textContent = model.autoApply.label;
    const applyDetail = document.createElement("span");
    applyDetail.className = "wf-review-opt-detail";
    applyDetail.textContent = model.autoApply.detail;
    applyText.append(applyLabel, applyDetail);
    applyRow.append(applyBox, applyText);
    body.appendChild(applyRow);

    // A verdict is the same round ending differently: its own numbering
    // (verdict rounds are counted among themselves), the notice, and what
    // "no PR picked" means in the scope group.
    const localRow = scope ? scope.rows.find((r) => r.local) : null;
    const syncOutcome = () => {
      const v = isVerdict() && model.verdict;
      msg.textContent = v ? model.verdict.title : model.title;
      notice.hidden = !v;
      applyLabel.textContent = v ? model.verdict.autoApplyLabel : model.autoApply.label;
      if (launch) launch.textContent = v ? model.verdict.launchLabel : model.launchLabel;
      if (localRow) {
        localRow.label.textContent = v ? model.prScope.local.verdictLabel : model.prScope.local.label;
        localRow.detail.textContent = v ? model.prScope.local.verdictDetail : model.prScope.local.detail;
      }
    };
    if (publishGroup) publishGroup.addEventListener("change", syncOutcome);
    let launch = null;

    const refreshBoxes = refresh.map((r) => {
      const row = document.createElement("label");
      row.className = "wf-review-opt";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = true;
      box.value = r.target;
      const text = document.createElement("span");
      text.className = "wf-review-opt-text";
      const label = document.createElement("span");
      label.className = "wf-review-opt-label";
      label.textContent = `Refresh the ${r.label} alongside`;
      const detail = document.createElement("span");
      detail.className = "wf-review-opt-detail";
      detail.textContent =
        "It describes an earlier iteration than the one being compared. Runs in parallel — the comparison does not wait for it. Spends tokens.";
      text.append(label, detail);
      row.append(box, text);
      body.appendChild(row);
      return box;
    });

    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    launch = document.createElement("button");
    launch.className = "primary";
    launch.textContent = model.launchLabel;
    syncOutcome();
    launch.onclick = () =>
      done({
        depth: picked(depthGroup, "standard"),
        // No group = one real answer: local.
        publish: picked(publishGroup, "local"),
        interactive: interactiveParam(picked(interactionGroup, "ask")),
        autoApply: applyBox.checked,
        agent: agentGroup.value(),
        team: teamGroup && !teamGroup.hidden && isClaude() ? picked(teamGroup, "") : "",
        // Empty = the item's own diff (no PR scope); URLs pin the round to
        // those PRs, however many. A verdict is always about PRs: the ticked
        // ones, else every open PR of the item.
        prUrls: isVerdict()
          ? wfVerdictUrls(item, scope ? scopeUrls() : prUrls || [])
          : scope
            ? scopeUrls()
            : [],
        refresh: refreshBoxes.filter((b) => b.checked).map((b) => b.value),
      });
    actions.appendChild(cancel);
    actions.appendChild(launch);
    box.appendChild(actions);
    backdrop.appendChild(box);
    // Native browser webviews paint over the DOM and would hide the dialog —
    // drop them while it's up; fitAll() (in done) brings them back.
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => launch.focus(), 0);
  });
}

/// Post the latest agent-review round to the PR as one comment — the recovery
/// path for findings that stayed local: publish is otherwise only choosable
/// when launching a round, so sharing an already-written round meant burning
/// a whole new one.
async function publishWfReview(item, { scope = null, confirmed = false } = {}) {
  const r = item.lastAgentReview;
  const prs = itemPrs(item.meta, null, item.prNames);
  // Which PRs, then the confirmation — a multi-repo round is legitimately
  // posted to all of them or to the one repo it found something in, and
  // "posted to the PR" was never true of an item with three. A caller that
  // already picked (the per-PR menu) skips the picker, never the confirm:
  // publishing on GitHub is the thing being confirmed, not the choice of PR.
  const picked = scope || (await pickPrScope(item, "post"));
  if (!picked) return;
  const n = prScopeSummary(picked, prs);
  if (
    !confirmed &&
    !(await uiConfirm(
      `Post agent review round ${r ? r.round : ""} to ${n} as a comment? This publishes the findings on GitHub.`,
      "Post"
    ))
  )
    return;
  try {
    const out = await invoke("publish_workflow_review", {
      project: item.project,
      slug: item.slug,
      prs: picked.urls,
    });
    flashToast(`Review round ${out.round} posted to ${prScopeSummary({ urls: out.posted }, prs)}`);
    if (out.failed.length) uiAlert(`Some PRs did not take the comment:\n${out.failed.join("\n")}`);
  } catch (e) {
    // PR-identity gaps recover in place. The retry re-picks rather than
    // reusing the scope: recovery re-attaches the PR, so the URL that failed
    // is no longer one the item tracks.
    if (await wfPrRecovery(item, e, (fresh) => publishWfReview(fresh, { confirmed: true })))
      return;
    uiAlert(wfGhHint(e) || `Post to PR failed: ${e}`);
  }
}

/// Put a wedged review round back where it came from. The gated `reviewing`
/// state is the one place a dead agent could strand the item with its Approve
/// button disabled, so this escape hatch is always reachable.
/// Forget an explainer round that will never finish (`end_workflow_explainer`),
/// so its button is offered again. The session is left alone, like End round.
async function endWfExplainer(item, root, target) {
  try {
    await invoke("end_workflow_explainer", { project: item.project, slug: item.slug, target });
    await refreshWorkflows();
    if (root) buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    uiAlert(`Could not end the explanation round: ${e}`);
  }
}

/// Ids of the running agent sessions working on `item`: its recorded agent,
/// its running explainers, and any session the registry ties to it. The
/// recorded agent counts while the item says it is alive, which covers a
/// launch the session list has not caught up with yet.
function wfLiveAgents(item) {
  const key = `${item.project}/${item.slug}`;
  const ids = new Set(
    (item.explainers || []).filter((e) => e.running).map((e) => wfSid(item, e.sessionId))
  );
  const working = ["planning", "implementing", "reviewing"].includes(item.meta.status);
  if (working && item.agentAlive && item.meta.sessionId) ids.add(wfSid(item, item.meta.sessionId));
  for (const s of state.sessions)
    if (s.is_running && s.workflow_item === key) ids.add(s.id);
  return [...ids];
}
