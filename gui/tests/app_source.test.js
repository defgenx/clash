// node --test gui/tests/ — invariants over the frontend source itself.
//
// `app.js` is a plain script against the Tauri globals, so it cannot be
// `require`d in isolation. These are the properties worth pinning anyway: they
// are the ones whose violation is silent at runtime and expensive to debug.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const { extractFunction } = require("./extract-fn.js");

const APP = require("./app-src").appSource();
const APP_BYTES = Buffer.from(APP, "utf8");

test("app.js contains no NUL bytes", () => {
  // A single NUL makes grep treat the whole file as binary: `grep -n BROWSE
  // app.js` silently returns nothing without `-a`, so every future reader loses
  // time to a search that appears to prove the symbol doesn't exist.
  //
  // This assertion is only safe now that the repo picker's "Browse…" sentinel is
  // a Symbol. Deleting the byte while the sentinel was still "\x00browse" would
  // have demoted it to the plausible-as-a-path string "browse" — a weaker
  // invariant locked in by a passing test.
  const indexes = [];
  for (let i = 0; i < APP_BYTES.length; i++) {
    if (APP_BYTES[i] === 0) indexes.push(i);
  }
  assert.deepEqual(indexes, [], `NUL byte(s) at offset(s) ${indexes.join(", ")}`);
});

test("the repo picker sentinel is a Symbol, not a string", () => {
  // A string sentinel can collide with something a user types or pastes; the
  // picker compares by identity, so a Symbol cannot.
  assert.match(APP, /const BROWSE = Symbol\("browse"\)/);
  assert.doesNotMatch(APP, /const BROWSE = "/);
});

test("cross-frontend settings are not persisted in the GUI blob", () => {
  // The 7 shared settings live in config.toml from the migration onward. If the
  // blob kept a copy, a stale gui-state.json — or WKWebView's localStorage,
  // which resolves the real user home even under an isolated HOME — would
  // overwrite a hand-edited config.toml on the next boot.
  assert.match(APP, /settings: guiLocalSettings\(\)/);
  assert.doesNotMatch(APP, /^\s+settings: state\.settings,$/m);
  assert.match(APP, /function guiLocalSettings\(\)/);
});

test("only a disk blob may seed the settings migration", () => {
  // localStorage is a same-session fallback and is not HOME-isolated, so it must
  // never be a migration source.
  assert.match(APP, /applyWorkspacesData\(JSON\.parse\(raw\), \{ migratable: true \}\)/);
  assert.match(APP, /applyWorkspacesData\(JSON\.parse\(raw\), \{ migratable: false \}\)/);
});

test("settings are resolved from the backend before the first paint", () => {
  // applyTheme and syncSettingsUi both read state.settings; loading settings
  // after them would flash the default palette.
  const loadSettings = APP.indexOf("await loadSettings();");
  const applyTheme = APP.indexOf("applyTheme(currentTheme());\n  applyMonoFont();");
  assert.ok(loadSettings > 0, "boot must await loadSettings()");
  assert.ok(applyTheme > 0, "boot must apply the theme");
  assert.ok(loadSettings < applyTheme, "loadSettings() must precede applyTheme()");
});

test("a config reload coalesces refits to one animation frame", () => {
  // A reload can push xterm options to every open terminal and refit each one.
  // At the default 200ms watcher debounce, an editor saving per keystroke would
  // otherwise become a burst of refits across every pane.
  assert.match(APP, /function queueRefit\(\)/);
  assert.match(APP, /requestAnimationFrame\(\(\) => \{\s*refitQueued = false;/);
  // And the refit path is entered only for the keys the backend flagged.
  assert.match(APP, /payload\.refit && payload\.refit\.length\) queueRefit\(\)/);
});

test("shared settings persist through config.toml, GUI-local ones through the blob", () => {
  assert.match(APP, /function persistSetting\(key\)/);
  assert.match(APP, /if \(!sharedSettingKeys\.has\(key\)\) \{\s*saveWorkspaces\(\);/);
  assert.match(APP, /invoke\("config_set", \{ key, value: state\.settings\[key\] \}\)/);
  // The generic binders route through it rather than writing the blob directly.
  assert.match(APP, /else persistSetting\(key\);/);
});

test("the hand-written per-key settings validation is gone", () => {
  // One Rust validator now covers both frontends; these were the JS duplicates
  // of the schema's own range checks.
  assert.doesNotMatch(APP, /function numSetting\(/);
  assert.doesNotMatch(APP, /typeof s\.confirmKill === "boolean"/);
  assert.doesNotMatch(APP, /s\.embedLinks \? "embedded" : "external"/);
});

test("an early flush cannot persist unresolved defaults", () => {
  // blur/pagehide fire on any click away, including before boot finishes. At
  // that point state.settings still holds the in-code defaults, so persisting
  // them would let the next boot migrate defaults over the user's real values.
  assert.match(APP, /if \(!settingsResolved\) return loadedSettingsBlob \|\| \{\};/);
  assert.match(APP, /settingsResolved = true;/);
});

test("approving a diff never requires a draft PR", () => {
  // The only primary action at diff-review used to be "Approve & create draft
  // PR", which is a dead end for any repo that merges to its default branch
  // without one. `→ done` must always be offered, and the PR path must be
  // reachable only as a separate, optional action.
  const diffReview = APP.slice(
    APP.indexOf('case "diff-review": {'),
    APP.indexOf('case "pr-draft": {')
  );
  assert.ok(diffReview.length > 0, "the diff-review case must exist");
  assert.match(diffReview, /✓ Approve → done/);
  assert.match(diffReview, /wfTransition\(item, root, "done"\)/);
  // No approve action creates a PR as part of approving.
  assert.doesNotMatch(diffReview, /Approve & create draft PR/);
  // Creating a PR is its own opt-in button, offered only when none exists.
  assert.match(diffReview, /add\("Create draft PR…"/);
});

test("the PR draft stage always has a way forward", () => {
  // Its one advancing button, "Mark PR ready", hides itself once nothing is a
  // draft — which is exactly the state a PR flipped on GitHub leaves behind.
  // An item with two ready PRs then had an empty Continue zone: no PR READY,
  // no done. Both moves are legal in the forward table and must be offered.
  // Other switches have a "pr-ready" case too: look for the one after this case.
  const start = APP.indexOf('case "pr-draft": {');
  const prDraft = APP.slice(start, APP.indexOf('case "pr-ready":', start));
  assert.ok(start >= 0 && prDraft.length > 0, "the pr-draft case must exist");
  // The primary is already ready → record it, no gh call.
  assert.match(prDraft, /primaryPrReady\(prs\)/);
  assert.match(prDraft, /✓ PR is ready → PR ready/);
  assert.match(prDraft, /wfTransition\(item, root, "pr-ready"\)/);
  // Closing is always possible, as it is at PR READY.
  assert.match(prDraft, /✓ Mark done/);
  assert.match(prDraft, /wfTransition\(item, root, "done"\)/);
});

test("requesting changes uses the composer, not a one-line prompt", () => {
  // The note is appended verbatim to review.md and read by the agent as its
  // instructions for the next round — a single-line <input> could not hold it,
  // and could not contain a newline at all.
  assert.match(APP, /function wfComposeChangeRequest\(/);
  // Both the plan and the diff path go through the one requestChanges flow
  // (composer + workflow_request_changes, which snapshots the iteration);
  // they used to be two divergent inline prompts, and the plan path used to
  // skip the snapshot entirely.
  assert.match(APP, /wfComposeChangeRequest\(\{\s*item,\s*target,\s*annotations,\s*onJump[\s\S]{0,80}\}\)/);
  assert.match(APP, /requestChanges\("plan"\)/);
  assert.doesNotMatch(APP, /uiPrompt\("What should change in the plan\?"\)/);
  assert.doesNotMatch(APP, /Request changes — describe what to change/);
});

test("every dialog backdrop attaches its box", () => {
  // A dialog builder that forgets `backdrop.appendChild(box)` still "works":
  // the backdrop dims the screen, the handlers run, nothing throws — but the
  // dialog itself is invisible and the app looks frozen. This shipped once
  // (the change-request composer), so pin the pairing: one box attach per
  // backdrop creation.
  const backdrops = APP.match(/className = "dialog-backdrop"/g) || [];
  const attaches = APP.match(/backdrop\.appendChild\(box\)/g) || [];
  assert.ok(backdrops.length > 0, "dialog builders must exist");
  assert.equal(
    attaches.length,
    backdrops.length,
    "every `dialog-backdrop` needs a matching `backdrop.appendChild(box)`"
  );
});

test("PR-identity errors recover in place instead of dead-ending", () => {
  // The backend prefixes identity-shaped failures (no-pr: / pr-number-unknown:)
  // and the frontend must answer them by asking for the PR URL, attaching it
  // and retrying — never by a bare alert the user can't act on.
  assert.match(APP, /async function wfPrRecovery\(item, err, retry\)/);
  assert.match(APP, /msg\.startsWith\("pr-number-unknown:"\)/);
  // Every surface that demands a PR identity goes through the recovery:
  // Mark ready, Post round to PR, and a check run's failed pass.
  const uses = APP.match(/await wfPrRecovery\(/g) || [];
  assert.ok(uses.length >= 3, `expected ≥3 wfPrRecovery call sites, got ${uses.length}`);
  // A stacked PR whose parent is unclear asks for the branch, saves it as
  // the diff base and retries the creation.
  const stack = extractFunction(APP, "wfStackRecovery");
  assert.match(stack, /msg\.startsWith\("stack-unclear:"\)/);
  assert.match(stack, /set_workflow_item_settings", \{ project: item\.project, slug: item\.slug, base:/);
  assert.match(APP, /if \(await wfStackRecovery\(item, e, createNow\)\) return;/);
  // A run's no-pr failure offers the local downgrade, not just attach.
  assert.match(extractFunction(APP, "wfRunRecover"), /Run it locally instead/);
  assert.match(extractFunction(APP, "wfRunRecover"), /op: "local", pass: i/);
});

test("a dismissed composer keeps the draft", () => {
  // Losing a paragraph to a stray Esc or backdrop click is the failure this
  // guards; a recorded round clears it so the next one starts empty.
  assert.match(APP, /const wfDrafts = new Map\(\)/);
  assert.match(APP, /const dismiss = \(\) => \{\s*keepDraft\(\);/);
  // Submitting keeps the draft: the backend can still refuse the round
  // (item moved, diff unreadable), and the note must survive that.
  assert.match(APP, /keepDraft\(\);\s*done\(\{\s*clearDraft: \(\) => wfDrafts\.delete\(key\),\s*note,/);
  // Only a recorded round clears it.
  assert.match(APP, /appliedKeys,\s*\}\);\s*req\.clearDraft\(\);/);
});

test("no dialog dismisses on a bare backdrop click", () => {
  // `click` fires on the nearest common ancestor of the mousedown and mouseup
  // targets, so drag-selecting text in a dialog field and releasing past the
  // box edge targets the backdrop — a bare `e.target === backdrop` handler read
  // that as an outside click and cancelled the dialog mid-edit (renaming a
  // session, selecting the old name). Every scrim goes through the helper,
  // which requires the press and the release to both land on the scrim.
  assert.match(APP, /function wireBackdropDismiss\(backdrop, dismiss, hits =/);
  assert.doesNotMatch(APP, /e\.target === backdrop/);
  assert.doesNotMatch(APP, /e\.target === \$\("modal-backdrop"\)/);
  // One wiring per dialog builder (plus the new-session modal, the tour
  // scrim and the settings modal, whose backdrops are not `.dialog-backdrop`).
  const backdrops = (APP.match(/className = "dialog-backdrop"/g) || []).length;
  const wired = (APP.match(/^\s*(?:if \(cancelable\) )?wireBackdropDismiss\(/gm) || []).length;
  assert.equal(wired, backdrops + 3, "every backdrop needs one wireBackdropDismiss");
  assert.match(APP, /wireBackdropDismiss\(\$\("settings-modal"\), closeSettings\)/);
});

test("a click inside the already-focused pane repaints nothing", () => {
  // renderPanes detaches every pane element before re-appending it, and
  // detaching an ancestor of the focused node blurs it. A pane-level click
  // handler that repaints unconditionally therefore drops the caret on every
  // click, which makes a text field in a view tab (the workflow ⚙ Settings
  // knobs) impossible to type into — it looks like a broken input, not a
  // layout repaint.
  assert.match(APP, /pane\.onclick = \(\) => \{\s*if \(w\.focused === i\) \{/);
  // And the repaints that do happen hand focus back, scoped to the pane that
  // still holds it so a pane switch doesn't drag focus to the pane we left.
  assert.match(APP, /const wasFocused = document\.activeElement;/);
  assert.match(APP, /focusedEl\?\.contains\(wasFocused\)/);
});

test("a workflow tab rebuild never lands on a field being edited", () => {
  // The watcher fires on every meta write, including clash's own. A rebuild
  // replaces the tab's DOM, so it must defer while anything on the tab is
  // being typed into — not just the comment composer, which was the only
  // protected surface while ⚙ Settings shipped its first text fields.
  const guard = APP.slice(APP.indexOf("function rebuildOpenWorkflowTabs("));
  assert.match(guard, /active\.tagName === "TEXTAREA"/);
  assert.match(guard, /composer\.contains\(active\)/);
  // Our own save echoing back is not "changed on disk".
  assert.match(guard, /wfSelfWriteAt < 3000/);

  // And the per-item settings save does not rebuild the view at all: nothing
  // on that tab is derived from the values being edited, and the rebuild
  // landed after `change` had already moved focus to the next field.
  const settings = APP.slice(
    APP.indexOf('if (ts.subView === "settings") {'),
    APP.indexOf('// diff sub-view')
  );
  assert.ok(settings.length > 0, "the settings sub-view must exist");
  assert.doesNotMatch(settings, /buildWorkflowView\(/);
  assert.match(settings, /Object\.assign\(committed, patch\)/);
});

test("the queued-follow-up UI mirrors the backend rather than guessing", () => {
  // The queue lives in the backend, which delivers on its own schedule. If the
  // frontend tracked it locally, a delivery would leave the row claiming a
  // prompt is still pending — so every change re-reads the whole map.
  assert.match(APP, /async function refreshQueuedPrompts\(/);
  assert.match(APP, /state\.queued = await invoke\("list_queued_prompts"\)/);
  // Queued, cancelled, delivered: all three paths end in a re-read.
  const reads = APP.match(/refreshQueuedPrompts\(/g) || [];
  assert.ok(reads.length >= 5, `expected ≥5 refreshQueuedPrompts sites, got ${reads.length}`);
  assert.match(APP, /listen\("prompt-delivered"/);
  // The composer is multi-line: the text is a message to Claude, and a
  // single-line field cannot hold a prompt with a list in it.
  assert.match(APP, /await uiTextPrompt\(\s*`Follow-up for/);
});

test("applying a review round goes through the change-round flow", () => {
  // A path that revised the plan without recording a round would leave the
  // revision untraceable and unversioned — which is exactly what the
  // snapshotting flow exists to prevent. So "Apply review" must compose a note
  // and call the same command the composer does, never a shortcut of its own.
  assert.match(APP, /const applyReview = async \(\) => \{/);
  // Keyed on "the latest section", not on a round number: numbers restart per
  // phase, so a by-number lookup can name two different rounds.
  assert.match(APP, /applyReviewNote\(round, latestAgentRoundFindings\(md\), target\)/);
  assert.doesNotMatch(APP, /roundFindings\(md, round\.round\)/);
  const apply = APP.slice(
    APP.indexOf("const applyReview = async () => {"),
    APP.indexOf("const applyReviewButton = ")
  );
  // The note and the recording both come from the shared helpers, so the click
  // path and the pre-authorized path cannot diverge.
  assert.match(apply, /await wfApplyReviewNoteFor\(item, round, target\)/);
  assert.match(apply, /await wfRecordAndRevise\(item, root, note\)/);
  // And the second way out is the composer, pre-filled with the same note.
  assert.match(apply, /requestChanges\(target, note\)/);
  assert.match(APP, /function wfComposeChangeRequest\(\{ item, target, annotations, onJump, prefill = "" \}\)/);
  // A kept draft outranks the prefill: one is the human's unfinished sentence.
  assert.match(APP, /const seeded = draftHasContent\(wfDrafts\.get\(key\)\) \? "" : prefill;/);
});

test("going back a stage is one mechanism, offered from two places", () => {
  // Backwards used to be two hardcoded buttons at two stages (pr-draft →
  // diff-review, Reopen at done); everywhere else the pipeline was one-way.
  // Both entry points — the Item-zone action and a click on a passed stepper
  // node — must go through the same helper, and only that helper may call the
  // command, or one of them ends up skipping its validation.
  assert.match(APP, /async function wfMoveBack\(item, root, status = null\)/);
  const calls = [...APP.matchAll(/invoke\("rewind_workflow_item"/g)].length;
  assert.equal(calls, 1, "only wfMoveTo (wfMoveBack's mover) may invoke rewind_workflow_item");
  assert.match(APP, /"↩ Move to…",\n        "",\n        \(\) => wfMoveBack\(item, root\)/);
  // The picker offers every stage; the stepper only the suggested ones.
  assert.match(APP, /const targets = wfAllMoveTargetsOf\(item\);/);
  assert.match(APP, /node\.onclick = \(\) => wfMoveBack\(item, el, to\)/);
  // What may be clicked comes from the shared rule, never from a status list
  // written out at the call site.
  assert.match(APP, /wfNodeRewindStatus\(n\.id, back\)/);
  assert.match(APP, /const back = wfMoveTargets\(item\);\n    model\.nodes/);
  // A working item's agent is stopped (stashed) before the item moves: it
  // owns the files while it works.
  const mover = APP.slice(APP.indexOf("async function wfMoveTo("));
  assert.ok(
    mover.indexOf('invoke("stash_session"') < mover.indexOf('invoke("rewind_workflow_item"'),
    "the agent must be stopped before the move"
  );
  // The stage-specific back button is gone — it was the thing this replaces.
  assert.doesNotMatch(APP, /"↩ Back to diff review"/);
});

test("the action zones say which of them moves the item", () => {
  // Three labeled zones already grouped the buttons; the captions still left
  // "which one advances this?" to be inferred from the labels.
  assert.match(APP, /\["step", "This step · stays here"/);
  assert.match(APP, /\["advance", "Continue · moves the item"/);
  assert.match(APP, /\["item", "Item · back, park, share"/);
});

test("the drawing can take the whole tab, and can always give it back", () => {
  // ⤢ hides the item header, the pipeline stepper and the action bar. The zoom
  // button lives in the graphic form only, so the mode must be gated on that
  // drawing existing — a stale `explainBig` on an item with no HTML form would
  // otherwise hide the chrome with no button left to undo it.
  assert.match(
    APP,
    /const bigDrawing = !!\([\s\S]*?ts\.explainBig &&[\s\S]*?explainForms\.html &&[\s\S]*?ts\.explainView !== "text"/
  );
  assert.match(APP, /if \(!bigDrawing\) el\.appendChild\(head\)/);
  assert.match(APP, /if \(!bigDrawing\) \{\s*const model = wfPipelineModel/);
  assert.match(APP, /if \(!bigDrawing\) \{\s*const actions = document\.createElement/);
  // The sub-view bar always survives: it is the way out of the mode.
  assert.match(APP, /bar\.className = "wf-subbar";/);
  // Nothing above the document restates what the tab label already says.
  assert.doesNotMatch(APP, /wf-doc-caption dim";\s*caption\.textContent =\s*which === "plan"/);
});

test("every workflow sub-view renderer is actually reachable", () => {
  // This is the test that was missing: `renderWfPlanView` shipped defined but
  // never called, so the Plan tab still rendered the plain document and the
  // whole version reader was dead code — while a test asserting the function
  // *existed* passed, and a smoke test calling it directly passed too.
  // Existence is not reachability.
  const defined = [...APP.matchAll(/^async function (renderWf\w*View)\(/gm)].map((m) => m[1]);
  assert.ok(defined.length >= 4, `expected several sub-view renderers, got ${defined}`);
  for (const name of defined) {
    const calls = (APP.match(new RegExp(`${name}\\(`, "g")) || []).length;
    // Definition + at least one call that is not its own recursion.
    assert.ok(calls >= 2, `${name} is defined but never called`);
    const dispatch = new RegExp(`return ${name}\\(|${name}\\(body`);
    assert.match(APP, dispatch, `${name} is never dispatched from a sub-view router`);
  }
  // And the two plan readers are wired to their own sub-views.
  assert.match(APP, /if \(ts\.subView === "plan"\) return renderWfPlanView\(/);
  assert.match(APP, /if \(ts\.subView === "revisions"\) return renderWfRevisionsView\(/);
  // The generic doc branch must not claim the plan any more, or it would win.
  const generic = APP.slice(APP.indexOf('ts.subView === "review" ||'));
  assert.doesNotMatch(generic.slice(0, 400), /ts\.subView === "plan"/);
  // The tab exists, so the view is reachable by a human and not just by code.
  assert.match(APP, /\["revisions", "◫ Revisions"\]/);
});

test("the plan has one version reader, not three views", () => {
  // The Timeline's drill-downs and the Plan tab used to render the same data
  // three ways; two of them are retired and the diff colouring lives once.
  assert.match(APP, /async function renderWfPlanView\(/);
  assert.match(APP, /function renderUnifiedDiff\(container, text\)/);
  assert.doesNotMatch(APP, /ts\.subView === "planAt"\)? \{/);
  // The plan is versioned continuously, so the reader asks the revision store
  // rather than the round snapshots — a plan written between rounds, or edited
  // by hand, has no round to be found under.
  assert.match(APP, /invoke\("list_workflow_plan_versions"/);
  assert.match(APP, /invoke\("get_workflow_plan_version", \{ project, slug, n: sel\.n \}\)/);
  assert.doesNotMatch(APP, /get_workflow_history_plan/);
  // A Timeline plan link resolves iteration → revision when clicked, because
  // the answer changes while the card is on screen.
  assert.match(APP, /planVersionForIteration\(versions, iteration\)/);
  assert.doesNotMatch(APP, /if \(ts\.subView === "planDiff"\)/);
  // A tab persisted before the consolidation still lands on the plan.
  assert.match(APP, /if \(ts\.subView === "planAt" \|\| ts\.subView === "planDiff"\)/);
  // One `pd-` renderer: the class assignments appear in exactly one function.
  const hunks = APP.match(/span\.className = "pd-hunk"/g) || [];
  assert.equal(hunks.length, 1, "the unified-diff colouring must exist once");
});

test("a check run's findings are applied through the one change-round mechanism", () => {
  // Two entry points — the button and the pre-authorized run — must not
  // become two implementations, or one of them ends up skipping the snapshot
  // that versions the plan.
  assert.match(
    APP,
    /async function wfRecordAndRevise\(item, root, note, agent = undefined, appliedKeys = null, home = ws\(\)\)/
  );
  const mech = APP.slice(
    APP.indexOf("async function wfRecordAndRevise("),
    APP.indexOf("// ── Check runs (the driver)")
  );
  assert.match(mech, /invoke\("workflow_request_changes"/);
  // Stamping the run's keys in the request's own meta write is what closes
  // the run as applied.
  assert.match(mech, /park: null,\n\s+appliedKeys,/);
  assert.match(mech, /launchWfAgent\(fresh, changeRoundPhase\(item\.meta\.status\)/);
  // def + the single-round Apply button (and its retry after a worktree
  // recovery) + the run's apply.
  assert.equal((APP.match(/wfRecordAndRevise\(/g) || []).length, 4);
  const apply = extractFunction(APP, "wfApplyRun");
  // Claimed before anything is recorded, so two drivers cannot both start the
  // change round, and handed back to the human when it fails.
  assert.ok(
    apply.indexOf('invoke("workflow_run_begin_apply"') < apply.indexOf("wfRecordAndRevise("),
    "the apply must be claimed before it is recorded"
  );
  assert.match(apply, /invoke\("workflow_run_abort_apply"/);
  assert.match(apply, /combinedApplyNote\(md, keys\)/);
  // The no-click path keeps the run's agent; only a human click asks.
  assert.match(apply, /let agent = batch\.agent \|\| null;\n\s+if \(human\) \{/);
  // Nothing applies from an event any more: a hand-back only advances the
  // run, which is what makes an apply survive a restart.
  assert.doesNotMatch(APP, /wfMaybeAutoApplyReview|shouldAutoApply|wfAutoApplying/);
  // The launch surfaces pass the checkbox through to the run.
  assert.match(extractFunction(APP, "launchWfReview"), /autoApply: picked\.autoApply,/);
  assert.match(extractFunction(APP, "wfComposeChecks"), /autoApply: picked\.autoApply,/);
  assert.match(extractFunction(APP, "wfStartRun"), /invoke\("workflow_run_start", \{[\s\S]*autoApply,/);
});

test("the recommender owns the primary button and only autopilot acts on it", () => {
  // One owner of "which button is primary": the bar renders, then the
  // recommender picks among what it rendered.
  assert.match(APP, /const step = wfRenderNextStep\(bar, item\);\n\s+wfRenderJevStrip\(bar, item\);\n\s+wfRenderQueueStrip\(bar, item\);\n\s+wfRenderMove\(bar, item\);\n\s+return step;\n\}/);
  const strip = extractFunction(APP, "wfRenderNextStep");
  assert.match(strip, /available: new Set\(buttons\.map\(\(b\) => b\.dataset\.act\)\)/);
  // The suggested action is the bar's own button, moved beside its reason —
  // never a copy (two labels for one action), never left in its zone.
  assert.match(strip, /strip\.append\(cap, why, target\);/);
  assert.doesNotMatch(strip, /go\.onclick = \(\) => target\.click\(\)/);
  // A run in flight is the next step, and nothing is recommended over it.
  assert.match(strip, /if \(item\.run\) \{\n\s+bar\.prepend\(wfRunStrip\(item\)\);\n\s+return null;/);
  // Checks are recommended as a set the strip can untick, never one by one.
  assert.match(strip, /passes: ctx\.canReview \? new Set\(availablePasses\(ctx\)\) : null/);
  assert.match(strip, /recommendedSelection\(step, wfStaleExplanations\(item\)\)/);
  // Every hand-back advances the item's run first, then reaches autopilot.
  assert.equal((APP.match(/^\s*wfAfterHandBack\(project, slug\);$/gm) || []).length, 2);
  assert.match(
    extractFunction(APP, "wfAfterHandBack"),
    /await wfDriveRun\(project, slug\);\n\s+await wfAutopilot\(project, slug\);/
  );
  // Runs resume without an event: every workflow refresh drives the open ones,
  // and boot refreshes the list even with the Workflows section collapsed.
  assert.match(extractFunction(APP, "refreshWorkflows"), /wfScheduleRunDrives\(\);/);
  const boot = APP.slice(APP.indexOf("await restoreWorkspaceSessions();"), APP.indexOf("frontend booted: "));
  assert.match(boot, /\n\s+await refreshWorkflows\(\);/);
  // Autopilot is bounded by a budget kept on disk, starts only checks that
  // post nothing, never while a run is open, and a human click resets it.
  // One hand-back is acted on once: a second call for the item is dropped.
  assert.match(extractFunction(APP, "wfAutopilot"), /if \(wfAutoBusy\.has\(key\)\) return;\n\s+wfAutoBusy\.add\(key\);/);
  const auto = extractFunction(APP, "wfAutopilotStep");
  assert.match(auto, /if \(!item \|\| item\.run \|\| !runsChecks\(item, state\.wfAssist\)\) return;/);
  // The one thing an item on its own does past its checks: build a plan its
  // reviews agree on. Nothing here approves code, flips a PR or posts.
  assert.match(auto, /const build = autoApproval\(item, step, state\.wfAssist\);/);
  assert.match(auto, /await wfAutoLaunch\(item, "implement", build\.waves\);/);
  assert.doesNotMatch(auto + extractFunction(APP, "wfDispatch") + extractFunction(APP, "wfAutoLaunch"), /wfTransition|update_workflow_status|approve_workflow_waves|mark_workflow_pr_ready|publish_workflow_review/);
  // The dispatcher starts drafts on the plan phase only, quietly.
  assert.match(extractFunction(APP, "wfDispatch"), /wfAutoLaunch\(it, "plan"\)/);
  assert.match(extractFunction(APP, "wfAutoLaunch"), /quiet: true/);
  // Parked plans go before drafts, drafts are picked one at a time from the
  // fresh list, and an automatic launch names the status it decided on.
  const dispatch = extractFunction(APP, "wfDispatch");
  assert.ok(dispatch.indexOf("await wfAutopilot(it.project, it.slug)") < dispatch.indexOf("dispatchPicks("));
  assert.match(dispatch, /launching: new Set\(\[\.\.\.wfLaunching, \.\.\.wfAutoBusy\]\),\n\s+skip,/);
  assert.match(extractFunction(APP, "wfAutoLaunch"), /expectStatus: item\.meta\.status,/);
  const launch = extractFunction(APP, "launchWfAgent");
  assert.match(launch, /expectStatus: opts\.expectStatus \|\| null,/);
  assert.ok(launch.indexOf('msg.includes("already-launching:")') < launch.indexOf("if (opts.quiet) {"));
  assert.match(auto, /if \(!step \|\| step\.kind !== "check"\) return;/);
  assert.match(auto, /autopilotSelection\(/);
  assert.match(auto, /\(item\.autopilotSteps \|\| 0\) >= WF_AUTOPILOT_BUDGET/);
  assert.match(auto, /autoApply: true,\n\s+agent: null,\n\s+by: "autopilot",/);
  assert.doesNotMatch(APP, /wfAutopilotRuns/);
  assert.match(APP, /invoke\("workflow_run_reset_autopilot"/);
  // The recommender and the catalogue are loaded before app.js reads them.
  const html = fs.readFileSync(path.join(__dirname, "../dist/index.html"), "utf8");
  for (const mod of ["wf-next.js", "wf-checks.js", "wf-queue.js"])
    assert.ok(html.indexOf(mod) > 0 && html.indexOf(mod) < html.indexOf('src="app/'), mod);
});

test("a session share hands off without leaking credentials or the payload's shape", () => {
  // The third route exists to reach destinations clash has no client for —
  // with a named skill, or with whatever the session has connected. Three
  // properties matter: it goes through a session (so clash holds no
  // credentials for that route), an unnamed skill is sent as null rather than
  // an empty string the backend would have to interpret, and the human can
  // watch it.
  assert.match(APP, /invoke\("share_workflow_via_agent", \{/);
  const send = APP.slice(
    APP.indexOf('} else if (d.route === "agent") {'),
    APP.indexOf('} else if (TRACKER_DESTS.has(d.id)) {')
  );
  assert.match(send, /destination: d\.id/);
  assert.match(send, /skill: d\.skill \|\| null/);
  // It spends tokens and carries none of clash's credentials, so it asks —
  // naming whichever of the two will do the posting.
  assert.match(send, /await uiConfirm\(/);
  assert.match(send, /It will use the \$\{d\.skill\} skill/);
  assert.match(send, /tools that session has connected/);
  assert.match(send, /await openSession\(sid/, "the session opens so the post can be checked");
  // The Jira API token is write-only: nothing reads it back into the webview.
  assert.doesNotMatch(APP, /\.value = s\.jiraApiToken/);
  assert.match(APP, /\["set-wf-jira-token", "jiraApiToken", "jiraTokenSet", "API token"\]/);
  assert.match(APP, /\$\(id\)\.placeholder = s\[flag\] \? "•••••• \(stored\)" : empty/);
  // A webhook URL is a credential too: only its flag crosses.
  assert.doesNotMatch(APP, /\.value = s\.(slack|discord)Webhook\b/);
});

test("explain runs alongside other agents, gated only on its own artifact", () => {
  // It judges nothing and writes only its own document pair, so neither "is
  // this parked on my decision" nor "is another agent working" is its gate —
  // only canExplain (wf-plan.js, mirroring WorkflowStatus::can_explain).
  const ctx = extractFunction(APP, "wfChecksCtx");
  assert.match(ctx, /planned && canExplain\(item, "explain-plan"\) && !runningExplainer\(item, "explain-plan"\)/);
  assert.match(ctx, /canExplainDiff: canExplain\(item, "explain-diff"\) && !runningExplainer\(item, "explain-diff"\)/);
  // A run in flight still offers them on their own, beside it.
  assert.match(extractFunction(APP, "wfSoloChecks"), /\.filter\(\(id\) => !item\.run \|\| explains\(id\)\)/);
  // A running explainer is its own button, beside whatever else is offered.
  const bar = APP.slice(
    APP.indexOf("const explainRunning = () => {"),
    APP.indexOf("// The item's PRs are one set")
  );
  assert.match(bar, /runningExplainer\(item, target\)/);
  assert.match(bar, /openSession\(wfSid\(item, running\.sessionId\)\)/);
  assert.match(bar, /endWfExplainer\(item, root, target\)/);
  // Called once, outside the switch — not remembered per case.
  assert.equal((APP.match(/^\s*explainRunning\(\);$/gm) || []).length, 1);
  assert.equal((APP.match(/^\s*checkButtons\(\);$/gm) || []).length, 1);
  // Its finish changes no status, so the list refresh announces it.
  const refresh = APP.slice(
    APP.indexOf("async function refreshWorkflows() {"),
    APP.indexOf("function wfItem(")
  );
  assert.match(refresh, /explainersFinished\(prev, state\.workflows\)/);
});

test("each workflow document says what it is", () => {
  // "Review" and "Agent reviews" as bare tab labels left the difference to be
  // inferred from the contents.
  assert.match(APP, /\["review", `Change requests\$\{/);
  assert.match(APP, /className = "wf-doc-caption dim"/);
  // The generic doc branch's caption — the explanations have their own below.
  const generic = APP.indexOf("async function renderWfSubView(");
  const cap = APP.slice(
    APP.indexOf("caption.textContent =", generic),
    APP.indexOf("body.appendChild(caption)", generic)
  );
  assert.match(cap, /Your change requests/);
  assert.match(cap, /What the agent review rounds found/);
  // The document pairs carry their own captions, in the table that also owns
  // their filenames — one place per pair, so a new pair cannot ship rendered
  // by a tab that has no words for it.
  const pairs = APP.slice(
    APP.indexOf("const WF_DOC_PAIRS = {"),
    APP.indexOf("async function renderWfExplainView(")
  );
  assert.match(pairs, /What this plan is going to do/);
  assert.match(pairs, /What this change actually does/);
  assert.match(pairs, /It judges nothing/);
  // Every pair in the table has all four facts; a missing caption is a tab
  // with a blank tooltip and a missing md/html is a tab that cannot load.
  for (const which of ["plan:", "diff:", "drift:"]) {
    const at = pairs.indexOf(which);
    assert.ok(at >= 0, `WF_DOC_PAIRS must hold ${which}`);
    const entry = pairs.slice(at, pairs.indexOf("},", at));
    for (const field of ["md:", "html:", "legacy:", "caption:"])
      assert.ok(entry.includes(field), `${which} entry is missing ${field}`);
  }
  // The drift report is the one pair that judges, and its caption must say
  // so: read as a third explanation, its graded problems look like prose.
  const drift = pairs.slice(pairs.indexOf("drift:"));
  assert.match(drift, /it judges/i);
  assert.doesNotMatch(drift, /judges nothing/);
});

test("the drift round is gated and applied as a review, never as an explainer", () => {
  // It grades each divergence and files the problems as annotations, so its
  // findings have to reach the executor through the same Request-changes
  // mechanism as any other round. Its gates are pinned against the real code
  // in wf_drift_smoke.test.js; here, only how it launches.
  //
  // Standalone it goes through the shared composer with the target pinned,
  // so depth, publish, interaction and auto-apply are the same questions as
  // any other round rather than a second dialog that drifts from it.
  assert.match(extractFunction(APP, "wfSoloChecks"), /drift: \(\) => launchWfReview\(item, root, \{ target: "drift" \}\)/);
  // …and that composer starts a one-pass check run, the pass named by target.
  const launch = extractFunction(APP, "launchWfReview");
  assert.match(launch, /const id = opts\.target === "drift" \? "drift" : "review";/);
  assert.match(launch, /await wfStartRun\(item, passes,/);
  // The pure side must not treat it as an explanation.
  const plan = fs.readFileSync(
    path.join(__dirname, "..", "dist", "wf-plan.js"),
    "utf8"
  );
  const isExplain = extractFunction(plan, "isExplainTarget");
  assert.doesNotMatch(isExplain, /drift/);

  // Its own tab, dispatched from the sub-view router. `renderWfPlanView`
  // shipped defined-but-never-dispatched once and the whole reader was dead
  // code behind a passing existence test, so reachability is pinned per tab.
  assert.match(APP, /\["drift", "⇄ Plan vs changes"\]/);
  assert.match(
    APP,
    /if \(ts\.subView === "drift"\) return renderWfExplainView\(body, root, item, ts, "drift"\);/
  );
  // A tab restored from a layout written before any comparison ran must not
  // render a document with no tab to leave it by.
  assert.match(APP, /ts\.subView === "drift" && !wfExplainAny\(item\.driftReport\)/);
  // The full-tab zoom knows the third pair too, or ⤢ on it would hide the
  // chrome with nothing to undo it.
  assert.match(APP, /ts\.subView === "drift"\s*\?\s*"drift"/);
});

test("every PR-scoped action asks which PR, through one picker", () => {
  // Multi-repo items carry several PRs, and each of these actions used to act
  // on a hardcoded set: Open opened all of them, Mark ready flipped the
  // primary (plus, optionally, every linked draft), Post went to the primary
  // alone. The scope question now has exactly one implementation — a second
  // one is how two surfaces end up disagreeing about what "all" means.
  assert.match(APP, /async function pickPrScope\(item, action/);
  for (const fn of [
    "openWorkflowPr",
    "wfMarkPrReady",
    "publishWfReview",
    "launchWfReviewRespond",
  ]) {
    const src = extractFunction(APP, fn);
    assert.ok(
      /pickPrScope\(/.test(src),
      `${fn} must resolve its PR scope through pickPrScope`
    );
  }
  // The two mutating commands are invoked from their own action only: a
  // direct invoke elsewhere would bypass the picker and the confirmation.
  for (const cmd of ["mark_workflow_pr_ready", "publish_workflow_review"]) {
    const calls = APP.split(`invoke("${cmd}"`).length - 1;
    assert.equal(calls, 1, `${cmd} must have exactly one call site, found ${calls}`);
  }
  // Open no longer fans out on its own — the fan-out is a row in the picker.
  assert.doesNotMatch(APP, /openLinks\(\s*prs\.map\(/);
});

test("a PR's own actions are one menu, shown wherever a PR chip is", () => {
  // The action bar answers "what happens to this item"; the per-repo
  // decisions of a multi-repo item have no home there, so they hang off the
  // PR itself — and must be the same list on every surface that shows one.
  assert.match(APP, /function wfPrMenu\(item, pr, root\)/);
  const uses = APP.split("wfPrMenu(item, pr").length - 1;
  assert.ok(uses >= 2, `expected wfPrMenu on ≥2 PR surfaces, found ${uses}`);
  // Its entries reuse the bar's actions rather than reimplementing them.
  const menu = extractFunction(APP, "wfPrMenu");
  for (const call of ["wfMarkPrReady(item, root", "launchWfReview(item, root", "publishWfReview(item"]) {
    assert.ok(menu.includes(call), `wfPrMenu must delegate to ${call}…)`);
  }
});

test("a review round's PR scope is a row in the composer, not a second dialog", () => {
  // The composer exists because the round's whole shape must be on one
  // screen: the last thing hidden in a stacked second dialog ("answer PR
  // comments") was invisible even to the person who asked for it.
  const composer = extractFunction(APP, "wfComposeReviewRound");
  assert.ok(composer.includes("model.prScope"), "the composer must render the scope group");
  assert.ok(
    composer.includes("prs: itemPrs(item.meta, item.prStack, item.prNames)"),
    "the model needs the item's PRs, in stack order"
  );
  assert.match(composer, /prUrls: isVerdict\(\)[\s\S]*: scope\s*\? scopeUrls\(\)/, "the launch payload must carry the picks");
  // The scope is a SET — checkboxes, not radios: a cross-repo change is one
  // change, and reviewing the API PR without the web PR that consumes it
  // leaves the contract between them unchecked.
  assert.match(composer, /input\.type = "checkbox";\n\s+input\.value = c\.value/);
  // Scoping to a linked PR moves the findings' only reachable destination to
  // that PR — the composer pre-selects it rather than let a round end with
  // findings nobody can see.
  assert.ok(
    /scope\.rows\.some\(\(r\) => r\.linked && r\.input\.checked\)/.test(composer),
    "picking a linked PR must pre-select posting to it"
  );
});

test("the PR scope dialog is multi-select, and an empty set is not an answer", () => {
  // One-or-all could not say "these two of the four", which is the normal
  // shape of a multi-repo change where three repos are ready and one is not.
  assert.match(APP, /function uiCheckChoice\(\{/);
  const dialog = extractFunction(APP, "uiCheckChoice");
  assert.ok(dialog.includes('cb.type = "checkbox"'), "rows must be checkboxes");
  assert.ok(dialog.includes("allBox.indeterminate"), "a partial set must not read as none");
  assert.ok(dialog.includes("ok.disabled = n === 0"), "confirm must require a selection");
  // The picker uses it, and hands back the pure model's ordered selection.
  const pick = extractFunction(APP, "pickPrScope");
  assert.ok(pick.includes("uiCheckChoice("), "pickPrScope must use the multi-select dialog");
  assert.ok(pick.includes("prScopeSelection(model, picked)"), "order comes from the model");
  // Native browser webviews paint over all DOM — every dialog must drop them.
  assert.ok(dialog.includes("hideBrowserWebviews"), "the dialog must hide browser webviews");
  assert.ok(dialog.includes("wireBackdropDismiss"), "the dialog must use the shared scrim guard");
});

test("the two explanations are separate, and each has two forms", () => {
  // The plan and the diff are different artifacts: "what this is going to do"
  // and "what it did" are both worth keeping, so a round on one never
  // overwrites the other's documents.
  const solo = extractFunction(APP, "wfSoloChecks");
  assert.match(solo, /"explain-plan": \(\) => wfLaunchExplain\(item, root, "explain-plan"\)/);
  assert.match(solo, /"explain-diff": \(\) => wfLaunchExplain\(item, root, "explain-diff"\)/);
  // Running one again says so.
  assert.match(solo, /wfExplainAny\(again\[id\]\) \? " again" : ""/);
  // The plan explanation needs a plan; the diff one needs a diff to exist —
  // the latter is canExplain's rule (wf_plan.test.js pins it).
  assert.match(extractFunction(APP, "wfChecksCtx"), /const planned = wfHasPlanPhase\(item\) && !!item\.hasPlan;/);
  // A focus is asked per run and rides the round — no stored verdict state —
  // and so does the detail, the round's cost knob, offered setting-first.
  const launch = extractFunction(APP, "wfLaunchExplain");
  assert.match(launch, /spawnWfExplainer\(item, root, target, focus\.trim\(\) \|\| null, detail\)/);
  assert.match(launch, /explainDetailChoices\(setting\)/);

  // One tab per artifact, each dispatched from the sub-view router.
  assert.match(APP, /\["explainPlan", "◫ Plan explained"\]/);
  assert.match(APP, /\["explainDiff", "◫ Changes explained"\]/);
  assert.match(APP, /if \(ts\.subView === "explainPlan"\) return renderWfExplainView\(body, root, item, ts, "plan"\);/);
  assert.match(APP, /if \(ts\.subView === "explainDiff"\) return renderWfExplainView\(body, root, item, ts, "diff"\);/);
  // Tab names persisted before the split still land somewhere real.
  assert.match(APP, /ts\.subView === "structure" \|\| ts\.subView === "explain"\) ts\.subView = "explainDiff"/);

  // The switch between the two forms is a real segmented control, not the
  // `.wf-round-nav` pill row it used to borrow: that row is a heading
  // jump-nav with no style at all for its `.on` class, so the most-used
  // control on the tab was both the smallest thing on it and gave no sign of
  // which form you were reading.
  assert.match(APP, /seg\.className = "wf-seg"/);
  // Its tabs (drawing, extra views, write-up) come from the pure model.
  assert.match(APP, /const tabs = explainViewTabs\(forms, views\);/);
  const css = fs.readFileSync(path.join(__dirname, "..", "dist", "style.css"), "utf8");
  assert.match(css, /\.wf-seg button\.on/, "the active segment must be styled");

  // The graphical page is generated markup, so it is rendered in a frame that
  // cannot run scripts and cannot reach this document's Tauri bridge — never
  // injected with innerHTML.
  const ex = APP.slice(
    APP.indexOf("async function renderWfExplainView("),
    APP.indexOf("async function renderWfSubView(")
  );
  assert.match(ex, /frame\.setAttribute\("sandbox", "allow-same-origin"\)/);
  assert.doesNotMatch(ex, /"sandbox", "[^"]*allow-scripts/);
  assert.match(ex, /const srcdoc = wfExplainFrameDoc\(text\);\s*frame\.srcdoc = srcdoc;/);
  // A srcdoc frame resolves links against this page, so `#node-3` used to
  // load clash itself into the frame. The base keeps fragments in the frame,
  // and the guard answers links from here and restores a frame that left.
  assert.match(extractFunction(APP, "wfExplainFrameDoc"), /<base href="about:srcdoc">/);
  assert.match(ex, /wfGuardExplainFrame\(frame, srcdoc, onPart\)/);
  const guard = extractFunction(APP, "wfGuardExplainFrame");
  assert.match(guard, /explainFrameIntact\(href\)/);
  assert.match(guard, /frame\.srcdoc = srcdoc;/);
  assert.match(guard, /openLink\(raw\)/);
  // The written form still renders its mermaid like every other document.
  assert.match(ex, /renderMermaidIn\(md\)/);

  // The accept/reject ceremony is gone: no verdict, no demoted approve.
  assert.doesNotMatch(APP, /wfBlueprintDecisionBar|blueprintState|blueprintPending/);
  assert.doesNotMatch(APP, /set_workflow_blueprint_decision/);
});

test("a launch narrates its set-up instead of just spinning", () => {
  // A launch is a sequence of set-up steps, and the worktree one is a full
  // checkout — 28k files and the better part of a minute on a large monorepo.
  // The only sign of any of it used to be a disabled button, which reads as
  // "loading forever, the agent never started", so every step says what it is
  // doing and the long one carries git's own counters.
  const launch = extractFunction(APP, "launchWfAgent");
  // Acknowledged before the backend's first step can possibly land.
  assert.match(launch, /wfLaunching\.add\(key\)/);
  assert.match(launch, /showProgress\(`Setting up \$\{wfSessionName\(item, phase\)\}…`\)/);
  // Cleared on every exit — a status line surviving a failure is worse than
  // no status line at all.
  assert.match(
    launch,
    /\} finally \{\s*wfLaunching\.delete\(key\);\s*if \(!wfLaunching\.size\) hideProgress\(\);/
  );

  // The event repaints only a launch someone is watching, so a worktree
  // session created elsewhere reports under its own key and cannot take over.
  assert.match(APP, /listen\("launch-stage"/);
  assert.match(APP, /if \(!wfLaunching\.has\(p\.key\)\) return;/);

  // The sticky line is its own element: pinning #gui-toast would let any
  // flashToast overwrite it and re-arm the timer that hides it.
  assert.match(APP, /function showProgress\(msg\)/);
  assert.match(APP, /function hideProgress\(\)/);
  assert.match(APP, /el\.id = "gui-progress"/);
  const css = fs.readFileSync(path.join(__dirname, "..", "dist", "style.css"), "utf8");
  assert.match(css, /#gui-progress\.show/, "the progress line needs a visible state");

  // The branch-name retry recurses under the SAME key, so it must be awaited:
  // a bare `return launchWfAgent(...)` lets this function's `finally` run
  // before the retry finishes (proven: the finally fires between the retry's
  // first await and its end), deleting the key the retry just registered —
  // and the retry then reports no progress at all, which is the original bug
  // for anyone whose branch name was taken.
  assert.match(launch, /return await launchWfAgent\(item, phase, root, name, opts\)/);

  // The other launches carry the same line — a check run and an
  // explanation (same sequence minus the worktree) and a worktree session
  // (the same checkout).
  for (const fn of ["wfStartRun", "spawnWfExplainer", "createSession"]) {
    const body = extractFunction(APP, fn);
    assert.match(body, /wfLaunching\.add\(/, `${fn} must report its set-up`);
    assert.match(body, /hideProgress\(\)/, `${fn} must clear its line`);
  }
});

test("every stage the backend reports has words in the frontend", () => {
  // Both ends of the event, checked against each other. A stage the frontend
  // has no case for falls through to a generic "Setting up…", and a renamed
  // event or field is silent at runtime — the listener simply never fires and
  // the symptom is the original bug back again.
  const line = extractFunction(APP, "launchStageLine");
  const SRC = ["main.rs", "workflows.rs"]
    .map((f) => fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", f), "utf8"))
    .join("\n");

  assert.match(SRC, /"launch-stage"/, "the backend must emit the event");
  const emitted = new Set();
  // `launch_stage(app, key, "<stage>", …)` plus the one struct literal that
  // carries the checkout counters.
  for (const m of SRC.matchAll(/launch_stage\(\s*&?app,\s*&?key,\s*"([a-z]+)"/g))
    emitted.add(m[1]);
  for (const m of SRC.matchAll(/stage:\s*"([a-z]+)"/g)) emitted.add(m[1]);
  assert.ok(emitted.size >= 5, `expected the whole sequence, found ${[...emitted]}`);
  for (const stage of emitted)
    assert.match(line, new RegExp(`case "${stage}":`), `no wording for stage "${stage}"`);

  // The payload the wording reads must be the payload the backend sends.
  const payload = SRC.slice(
    SRC.indexOf("struct LaunchStage {"),
    SRC.indexOf("/// Announce a launch step")
  );
  for (const field of ["key", "stage", "branch", "percent", "files", "total"])
    assert.match(payload, new RegExp(`\\b${field}:`), `payload must carry ${field}`);
});

test("a second launch of the same item is refused, not reported as a failure", () => {
  // The backend owns the refusal (`already-launching:`): the per-button click
  // lock does not survive the action bar being rebuilt under it, and during a
  // first launch the item still reads `draft` for the whole checkout — so a
  // rebuild in between hands back a fresh, clickable "Start planning". Two
  // agents on one item is what the phase-ownership split forbids, and the
  // second one overwrites the first's sessionId, orphaning a live agent.
  for (const fn of ["launchWfAgent", "wfStartRun", "spawnWfExplainer"]) {
    const body = extractFunction(APP, fn);
    assert.match(body, /already-launching:/, `${fn} must recognize the refusal`);
    assert.match(body, /flashToast\(/, `${fn} must say so without alerting`);
  }
});

test("a renamed session's ownership transfers immediately, and only the drop waits", () => {
  // `/clear` re-keys the registry and `claude --resume` forks the
  // conversation, so a session carries on under a NEW id. The old id merely
  // stops being listed — which is also what a killed session looks like, and
  // the two need opposite treatment: a rename must move ownership at once
  // (the new id is already in the list, already showing under UNASSIGNED),
  // while dropping ownership is irreversible and keeps the 3-cycle grace.
  const body = extractFunction(APP, "refreshSessionsOnce");
  // The probe cannot be gated on the grace alone, or the rename is invisible
  // for three ticks — which is the whole reported symptom.
  assert.match(
    body,
    /if \(vanished\.size \|\| \(missing\.length && unowned\.length\)\)/,
    "the rename probe must also run before the grace expires"
  );
  // A live row can move back to its older PTY id, so the unowned rows are
  // resolved too and handed to the transfer decision.
  assert.match(
    body,
    /resolve_session_ids", \{ ids: \[\.\.\.missing, \.\.\.unowned\] \}/,
    "unowned rows must be resolved alongside the missing ids"
  );
  // Only expired ids are dropped; moved ids are rewritten in place.
  assert.match(
    body,
    /const gone = new Set\(\[\.\.\.vanished, \.\.\.moved\.keys\(\)\]\)/,
    "the prune set must be the expired plus the moved, never all missing ids"
  );
  assert.ok(
    !/pruneOwnership\(state\.workspaces,\s*new Set\(missing\)/.test(body),
    "a missing id below the grace must never be dropped"
  );
});

test("a change round is launched on the phase clash decided, never a hardcoded revise", () => {
  // `revise` is the plan-revision phase: the agent updates plan.md and hands
  // the item back at plan-review. Launching every change round on it made a
  // code round decide from the note's wording — so a change requested on a
  // draft PR rewrote the plan and came back asking for a plan review, with
  // the code untouched. The phase follows the stage instead, and the two
  // stages that cannot derive it read what clash recorded.
  for (const fn of ["wfRequestChanges", "wfRecordAndRevise"]) {
    const src = extractFunction(APP, fn);
    assert.match(
      src,
      /launchWfAgent\(\s*fresh,\s*changeRoundPhase\(item\.meta\.status\)/,
      `${fn} must derive the phase from the stage the changes were requested at`
    );
  }
  // `changes-requested` says a round is queued without saying about what, and
  // `implementing` is where a plan approval and a code round both land — both
  // read `meta.phase`, with the pre-field behaviour as the fallback.
  const bar = extractFunction(APP, "renderWfActions");
  assert.match(bar, /recordedPhase\(item\.meta, "revise"\)/);
  assert.match(
    bar,
    /recordedPhase\(\s*item\.meta,\s*st === "planning" \? "plan" : "implement"\s*\)/
  );
  // No launch site may name the phase outright any more.
  assert.ok(
    !/launchWfAgent\(\s*[\w.]+,\s*"revise"/.test(APP),
    'a launch hardcoding "revise" is the bug this test exists for'
  );
});

test("every workflow start names its agent, and an unavailable one is greyed", () => {
  // A launch that forgot the field would silently run on the item's old
  // agent — the pick the human just made would be ignored.
  for (const cmd of ["start_workflow_agent", "start_workflow_review_agent", "share_workflow_via_agent"]) {
    const at = APP.indexOf(`invoke("${cmd}", {`);
    assert.ok(at >= 0, cmd);
    const call = APP.slice(at, APP.indexOf("});", at));
    assert.match(call, /\bagent\b/, `${cmd} must pass the picked agent`);
  }
  // Asked only under `ask`: otherwise every start runs on the set agent.
  const pick = extractFunction(APP, "pickWfAgent");
  assert.match(pick, /if \(!wfAgentAsks\(item\.meta\.agentSetting, settings\)\)/);
  assert.match(extractFunction(APP, "wfAgentSelect"), /sel\.hidden = !asks;/);
  assert.match(extractFunction(APP, "wfAgentGroup"), /fs\.hidden = !asks;/);
  // Shown, not hidden: the picker disables a missing binary with its reason.
  assert.match(APP, /disabled: !c\.available,/);
  assert.match(APP, /o\.disabled = !c\.available;/);
});

test("every user-facing reload goes through the busy-session confirm", () => {
  // `reloadSession` stops the session outright; a menu wired straight to it
  // drops an in-flight turn with no question asked.
  assert.doesNotMatch(APP, /action: \(\) => reloadSession\(/);
  assert.match(APP, /\(s \? reloadSessionInteractive\(s\) : reloadSession\(sid\)\)/);
});

test("a verdict needs an open PR and a built change, and has no local fallback", () => {
  const gate = extractFunction(APP, "wfCanSelfReview");
  assert.match(gate, /if \(!wfCanReview\(item\)\) return false;/);
  assert.match(gate, /\["draft", "plan-review"\]\.includes\(item\.meta\.status\)/);
  // It posts a verdict, so no open PR means no verdict — but no plan is fine:
  // review-only items are its most common customer.
  assert.match(gate, /prActionCandidates\(itemPrs\(item\.meta, null, item\.prNames\), "selfReview"\)\.length > 0/);
  assert.doesNotMatch(gate, /hasPlan/);
  assert.match(extractFunction(APP, "wfChecksCtx"), /canSelfReview: wfCanSelfReview\(item\),/);
  // The no-PR recovery must not offer a local verdict (or a local reply to a
  // thread): their output is the post, so that choice would loop.
  const recover = extractFunction(APP, "wfRunRecover");
  assert.match(recover, /const local = passIdOf\(p\) === "review" && p\.publish === "pr-comments";/);
  assert.match(recover, /\.\.\.\(local \? \[\{ label: "Run it locally instead"/);
  assert.match(recover, /op: "retry", pass: i/);
});

test("a verdict is how a code review ends, not a reviewer of its own", () => {
  // One reviewer, one row: no menu or checklist lists the verdict beside the
  // code review — it is the review's "post a verdict" outcome.
  const solo = extractFunction(APP, "wfSoloChecks");
  assert.match(solo, /return listedPasses\(ctx\)/);
  assert.doesNotMatch(solo, /"self-review"/);
  const checks = extractFunction(APP, "wfComposeChecks");
  assert.match(checks, /const ids = listedPasses\(ctx\)/);
  assert.match(checks, /\["verdict", "Post a verdict on the PR — approve or request changes"\]/);
  // A PR chip's "post a verdict" opens the same composer with it picked.
  const launch = extractFunction(APP, "launchWfSelfReview");
  assert.match(launch, /launchWfReview\(item, root, \{ target: "self-review", prUrls: scope \? scope\.urls : null \}\)/);
  assert.match(extractFunction(APP, "wfPrMenu"), /launchWfSelfReview\(item, root, \{ scope \}\)/);
  // The composer posts a verdict on the ticked PRs, else every open one, and
  // asks the agent as one of its groups rather than a dropdown under the fold.
  const compose = extractFunction(APP, "wfComposeReviewRound");
  assert.match(compose, /canVerdict: wfCanSelfReview\(item\),/);
  assert.match(compose, /wfVerdictUrls\(item, scope \? scopeUrls\(\) : prUrls \|\| \[\]\)/);
  assert.match(compose, /const agentGroup = wfAgentGroup\(item\);/);
  assert.match(compose, /agent: agentGroup\.value\(\),/);
  assert.doesNotMatch(compose, /wfAgentSelect/);
});

test("the action bar's handlers take the click, so none is a bare function reference", () => {
  // `add()` hands its handler the click event, because a button that opens a
  // menu must stop that click — otherwise it reaches the document listener
  // that closes every menu, and the menu closes in the same click it opened
  // in. A bare reference would receive the event as its first argument:
  // `requestChanges(target = "diff")` would take it for the target.
  const bar = extractFunction(APP, "renderWfActions");
  assert.match(bar, /b\.onclick = \(ev\) => \{[\s\S]*?busyButton\(b, \(\) => fn\(ev\)\)/);
  const bare = [];
  for (const m of bar.matchAll(/\badd\(/g)) {
    let depth = 1;
    let i = m.index + m[0].length;
    const args = [];
    let cur = "";
    for (; i < bar.length && depth; i++) {
      const c = bar[i];
      if ("([{".includes(c)) depth++;
      else if (")]}".includes(c)) depth--;
      if (depth === 1 && c === ",") {
        args.push(cur.trim());
        cur = "";
      } else if (depth > 0) cur += c;
    }
    args.push(cur.trim());
    if (args.length >= 3 && /^[A-Za-z_$][\w$.]*$/.test(args[2])) bare.push(args[2]);
  }
  assert.deepEqual(bare, [], "wrap each handler in an arrow function");
  // The ▾ menu stops its click (wf_drift_smoke.test.js runs it).
  assert.match(bar, /ev\.stopPropagation\(\); \/\/ the same click would bubble to hideContextMenu/);
});

test("a launch opens its session in the workspace it was clicked in", () => {
  // A launch can take a minute (worktree checkout); a session claimed by
  // whichever workspace is on screen when it lands is in the wrong one.
  for (const fn of [
    "launchWfAgent",
    "spawnWfExplainer",
    "wfAfterRunStep",
    "wfShareDialog",
    "openShellAt",
    "openShellTerminal",
  ]) {
    const body = extractFunction(APP, fn);
    const opens = body.match(/openSession\([^;]*\);/g) || [];
    assert.ok(opens.length, `${fn} opens a session`);
    for (const o of opens) assert.match(o, /\{ home(: opts\.home)? \}/, `${fn}: ${o}`);
  }
});

test("tabs never mix across workspaces", () => {
  // An unowned tab used to be drawn in every workspace's strip, and view tabs
  // (workflow items, inbox, board) were never claimed — so they all were.
  const strip = extractFunction(APP, "renderTabs");
  assert.match(strip, /enforceTabOwnership\(\);/);
  assert.match(strip, /if \(tabWorkspace\(id\) !== state\.activeWs\) continue;/);
  assert.match(extractFunction(APP, "renderPanes"), /enforceTabOwnership\(\);/);
  // Every way a tab comes into being claims it for a workspace.
  assert.match(extractFunction(APP, "openViewTab"), /claimSession\(key\)/);
  assert.match(extractFunction(APP, "openSession"), /claimSession\(sid,/);
  assert.match(extractFunction(APP, "openBrowserTab"), /claimSession\(id\)/);
  // An open tab keeps its owner through a session-list prune.
  assert.match(APP, /pruneOwnership\(state\.workspaces, gone, moved, isOpen\)/);
});

test("dragging a tab never starts a text selection", () => {
  const src = extractFunction(APP, "makePaneDragSource");
  const press = src.slice(src.indexOf('"mousedown"'), src.indexOf("const onMove"));
  assert.match(press, /ev\.preventDefault\(\);/);
});

test("closing a workspace kills its sessions instead of handing them to another", () => {
  const close = extractFunction(APP, "closeWorkspace");
  // One confirm names the cost, then every owned session is killed and its
  // terminal dropped — an orphan would be adopted by whatever is on screen.
  assert.match(close, /uiConfirm\(/);
  assert.match(close, /invoke\("kill_session", \{ sessionId: sid \}\)/);
  assert.match(close, /for \(const sid of sessions\) dropTerminal\(sid\)/);
  // Its other tabs (shells, browser, views) close too.
  assert.match(close, /await detachSession\(id\)/);
  // Sessions clash did not start are never killed.
  assert.match(close, /source !== "Wild"/);
});

test("a mermaid syntax error never draws into the app's body", () => {
  // mermaid's default on a parse error is a "Syntax error in text" bomb
  // appended to <body>, under the whole UI — and its staging nodes stay there
  // when render throws.
  const fn = extractFunction(APP, "renderMermaidIn");
  assert.match(fn, /suppressErrorRendering: true/);
  assert.match(fn, /mermaid\.parse\(src, \{ suppressErrors: true \}\)/);
  assert.match(fn, /finally \{\s*removeMermaidLeftovers\(id\);/);
  const sweep = extractFunction(APP, "removeMermaidLeftovers");
  assert.match(sweep, /parentNode === document\.body/, "only strays under <body>, never the placed svg");
});

test("a terminal's PTY follows every resize, including those during open_session", () => {
  // The layout's real fit lands while `open_session` is awaited; a resize hook
  // wired after the await missed it and left Claude drawn in part of the pane.
  const body = extractFunction(APP, "openSession");
  const hook = body.indexOf("term.onResize(");
  const fit = body.indexOf("fitAddon.fit()");
  const open = body.indexOf('invoke("open_session"');
  assert.ok(hook >= 0 && fit >= 0 && open >= 0, "openSession still fits, opens and hooks resizes");
  assert.ok(hook < fit && hook < open, "term.onResize is wired before the first fit and the open");
  assert.match(
    body.slice(open),
    /invoke\("resize_session"/,
    "the size is re-sent once the attach completes"
  );
});

test("a drawn mermaid fence keeps its source behind a CSS-only Diagram / Source switch", () => {
  // The saved page may carry no script, so the switch is two radios and
  // :checked rules (style.css and wf-share.js DOC_STYLE), never a handler.
  const render = extractFunction(APP, "renderMermaidIn");
  assert.match(render, /replaceWith\(mermaidFigure\(id, drawn, code\)\)/);
  const fig = extractFunction(APP, "mermaidFigure");
  assert.match(fig, /radio\.type = "radio"/);
  assert.match(fig, /code\.cloneNode\(true\)/, "the source travels with the diagram");
  assert.ok(!/onclick|addEventListener/.test(fig), "the switch must work without script");
  const css = fs.readFileSync(path.join(__dirname, "..", "dist", "style.css"), "utf8");
  assert.ok(css.includes(".wf-mmd > .wf-mmd-s:checked ~ .wf-mmd-src { display: block; }"));
});

test("a saved page draws each diagram in both themes, ids scoped per drawing", () => {
  // The reader can switch the page's theme after the colours are baked, and
  // mermaid's fixed defs ids (`arrowhead`) would point the visible drawing at
  // the hidden one's markers.
  assert.match(extractFunction(APP, "renderMarkdownForExport"), /renderMermaidIn\(stage, \{ themes: \["default", "dark"\] \}\)/);
  const fig = extractFunction(APP, "mermaidFigure");
  assert.match(fig, /wf-mmd-dark/);
  assert.match(fig, /scopeSvgIds\(root, root\.id\)/);
});

test("the sidebar's arrangement goes through the layout adapter only", () => {
  // Every layout must be able to answer "show this view" and "the header was
  // clicked" its own way; a direct toggle or collapse would only ever do what
  // Classic means by it.
  for (const [header, view] of [
    ["wf-toggle", "workflows"],
    ["notes-toggle", "scratches"],
    ["keepers-toggle", "keepers"],
  ]) {
    assert.ok(
      APP.includes(`$("${header}").onclick = () => sidebarToggle("${view}");`),
      `${header} must route through sidebarToggle`
    );
  }
  // Revealing a section is sidebarShow's job, never a bare toggle.
  assert.doesNotMatch(APP, /if \(!state\.(wfOpen|notesOpen|keepersOpen)\) (await )?toggle(Workflows|Notes|Keepers)\(\)/);
  // ⌘B and the rail fold the panel through one function, which folds Split's
  // right-hand sidebar with it.
  const folds = APP.match(/classList\.(toggle|remove|add)\("collapsed"/g) || [];
  assert.equal(folds.length, 1, "only setSidebarCollapsed folds the sidebars");
  const set = extractFunction(APP, "setSidebarCollapsed");
  assert.match(set, /sides = \["left", "right"\]/, "both sides unless told otherwise");
  assert.match(set, /\$\(SIDEBAR_IDS\[side\]\)\.classList\.toggle\("collapsed", collapsed\)/);
  assert.match(extractFunction(APP, "sidebarCollapse"), /setSidebarCollapsed\(/);
  // Showing a view unfolds its own side, and Rail Split's left side is Sessions.
  const show = extractFunction(APP, "sidebarShow");
  assert.match(show, /setSidebarCollapsed\(false, \[viewSide\(id\)\]\)/);
  assert.match(extractFunction(APP, "viewSide"), /SidebarLayout\.sideOf\(currentLayout\(\)\.id, id, \{ stack: !!state\.settings\.railStack, sides: stackSides \}\)/);
  assert.match(show, /if \(!\(layout\.place === "split" && id === "sessions"\)\) sidebarView = id;/);
  assert.match(extractFunction(APP, "syncSidebarRail"), /SidebarLayout\.railLit\(plan,/);
  // Stack's icons toggle through the pure rule, ⌥ solos, and the stack is saved.
  assert.match(extractFunction(APP, "syncSidebarRail"), /if \(stacks\) return stackClick\(item\.id, ev\.altKey\);/);
  assert.match(extractFunction(APP, "stackClick"), /SidebarLayout\.stackToggle\(stackViews, id, \{ solo, sides: stackSides, hidden: sidebarHidden\(\) \}\)/);
  // A view moves sides through the pure rule, from the right-click menu or a drag.
  assert.match(extractFunction(APP, "moveViewToSide"), /SidebarLayout\.stackMove\(stackViews, stackSides, id, side\)/);
  assert.match(extractFunction(APP, "railViewMenu"), /moveViewToSide\(id, "left"\)[\s\S]*moveViewToSide\(id, "right"\)/);
  // Every rail icon has a right-click menu (its view's actions, then placement), stacking or not.
  assert.match(extractFunction(APP, "syncSidebarRail"), /b\.oncontextmenu = \(ev\) => railViewMenu\(ev, item\.id\);/);
  for (const id of ["sessions", "workflows", "keepers", "teams", "scratches"]) assert.match(APP.slice(APP.indexOf("const RAIL_VIEW_ACTIONS")), new RegExp(`\\n  ${id}: \\[`), id);
  assert.match(extractFunction(APP, "dragViewToSide"), /SidebarLayout\.stackDropSide\(ev\.clientX, window\.innerWidth\)/);
  assert.match(extractFunction(APP, "sidebarPersistState"), /stackSides,/);
  assert.match(extractFunction(APP, "restoreSidebarState"), /stackSides = SidebarLayout\.normalizeSides\(savedSidebar\.stackSides\);/);
  assert.match(extractFunction(APP, "sidebarPersistState"), /stack: stackViews,/);
  assert.match(extractFunction(APP, "restoreSidebarState"), /stackViews = SidebarLayout\.normalizeStack\(savedStack\);/);
  // Stack's dividers are its own: built from the stack, sized by its weights,
  // never Classic's section resizers or saved heights.
  assert.match(extractFunction(APP, "applySidebarLayout"), /placeStackDividers\(plan\.stacked\);/);
  const dividers = extractFunction(APP, "placeStackDividers");
  assert.match(dividers, /SidebarLayout\.stackDividers\(stacked, stackSides\)/);
  assert.doesNotMatch(dividers, /initSectionResizer|applySectionHeight|savePanelSize/);
  const drag = extractFunction(APP, "dragStackDivider");
  assert.match(drag, /SidebarLayout\.stackResize\(start, above, below,/);
  assert.doesNotMatch(drag, /savePanelSize/, "Stack's sizes are not Classic's heights");
  assert.match(extractFunction(APP, "sidebarPersistState"), /stackWeights,/);
  // What reaches the CSS is per-side normalized, never a raw weight.
  // (over the plan's stack, which leaves out a view turned off).
  assert.match(extractFunction(APP, "applyStackWeights"), /SidebarLayout\.stackFlex\(stacked, stackSides, stackWeights\)/);
  assert.match(extractFunction(APP, "placeStackDividers"), /applyStackWeights\(!!stacked, stacked \|\| stackViews\)/);
  assert.match(extractFunction(APP, "restoreSidebarState"), /stackWeights = SidebarLayout\.normalizeStackWeights\(savedSidebar\.stackWeights\);/);
  // The layout is applied at boot, after the saved sections are restored.
  const boot = APP.slice(APP.indexOf("await restoreSidebarState();"));
  assert.match(boot.slice(0, 120), /await applySidebarLayout\(\);/);
  // Topbar's drop-down paints over the panes: native browser webviews must hide.
  assert.match(extractFunction(APP, "applySidebarLayout"), /hideBrowserWebviews\(\)/);
  // Split's work lists are moved, and moved back, by the one painter.
  assert.match(extractFunction(APP, "applySidebarLayout"), /placeSplitViews\(plan\);/);
  const place = extractFunction(APP, "placeSplitViews");
  // The plan says which views go right; each side is kept in catalogue order,
  // and an already-right order moves nothing (a move would blur a focused field).
  assert.match(place, /plan\.right\.includes\(v\.id\)/);
  assert.match(place, /arrange\(sidebar, nodes\(false\), footer\)/, "back above the footer, in order");
  assert.match(place, /now\.every\(\(c, i\) => c === els\[i\]\)\) return;/);
  // Dock's height is its own size, set by the sidebar's handle while docked.
  assert.match(APP, /when: \(\) => currentLayout\(\)\.place === "bottom",\n  key: "dock",/);
});

test("both workflow item views come from one sub-view list, and More clicks the real buttons", () => {
  const view = extractFunction(APP, "buildWorkflowView");
  // One list, two renderings: a document added to subViews appears in both.
  assert.match(view, /wfRenderOutline\(subViews, ts\.subView, selectSubView\)/);
  assert.match(view, /for \(const \[id, label\] of subViews\)/);
  assert.match(view, /WfOutline\.itemViewOf\(state\.settings\.workflowView\)/);
  // The folded Item zone re-dispatches to the bar's own buttons, so busy
  // state, confirmations and handlers are never duplicated.
  const fold = extractFunction(APP, "wfFoldItemZone");
  assert.match(fold, /action: \(\) => btns\[it\.index\]\.click\(\)/);
  assert.doesNotMatch(fold, /invoke\(/);
});

test("the tour reaches every anchor under every layout and leaves the sidebar as it was", () => {
  // Topbar hides its panel and ⌘B folds the sidebars: a step anchored inside
  // one would ring an invisible element.
  const anchor = extractFunction(APP, "tourAnchorFor");
  assert.match(anchor, /el\.closest\("#sidebar, #sidebar-right"\)/);
  assert.match(anchor, /setSidebarCollapsed\(false\)/);
  assert.match(anchor, /layout\.overlay && !panelOut/);
  assert.match(anchor, /"layout-rail"/, "the workspaces step points at the rail when there is one");
  const tour = extractFunction(APP, "startGuiTour");
  assert.match(tour, /const layoutBefore = \{/);
  assert.match(tour, /sidebarView = layoutBefore\.view;/);
  assert.match(tour, /panelOut = layoutBefore\.panelOut;/);
});

test("the item tour runs once on its own, inside the item's tab, and can be replayed", () => {
  const item = extractFunction(APP, "startItemTour");
  assert.match(item, /root\.querySelector\(step\.selector\)/, "anchors are found inside that tab");
  assert.match(item, /itemTourSeen = true/);
  const view = extractFunction(APP, "buildWorkflowView");
  assert.match(view, /if \(!itemTourSeen && tourSeen && !bigDrawing\)/, "never on top of the window tour");
  assert.match(view, /tourBtn\.onclick = \(\) => startItemTour\(el\)/, "the ? in the header replays it");
  assert.match(APP, /tour: \{ seen: tourSeen, itemSeen: itemTourSeen \}/, "the flag persists like the window tour's");
  // Both tours share one overlay engine.
  assert.match(extractFunction(APP, "startGuiTour"), /return runTour\(windowTourSteps\(currentLayout\(\)\.stacking \? "railstack" : currentLayout\(\)\.id\),/);
  assert.match(item, /return runTour\(itemTourSteps\(view\),/);
});

test("both right panels open through the layout's rule, and no overlay lets a webview paint over it", () => {
  // Files and the inspector both make room the way the layout says (stack /
  // one at a time / drawer); an opener that skipped it would stack panels in
  // Rail or dock one in Topbar.
  assert.match(extractFunction(APP, "openDetailsPanel"), /rightPanelOpening\("details"\)/);
  assert.match(extractFunction(APP, "toggleFilesPanel"), /rightPanelOpening\("files"\)/);
  assert.match(extractFunction(APP, "rightPanelOpening"), /SidebarLayout\.rightPanelsAfterOpen\(/);
  // Native browser webviews paint over all DOM: the sync must stand down for
  // the Settings modal and the layouts' overlays, not only `.dialog-backdrop`.
  assert.match(extractFunction(APP, "syncBrowserWebviews"), /overlayOut\(\)\) return;/);
  const over = extractFunction(APP, "overlayOut");
  assert.match(over, /settings-backdrop:not\(\.hidden\)/);
  assert.match(over, /panelOut/);
  assert.match(over, /rightDrawerOpen\(\)/);
  assert.match(over, /railSettingsOpen/, "the rail's ⚙ popover paints over the panes too");
});

test("the rail layouts keep the quick settings behind the rail's ⚙, not under the open view", () => {
  // The layout says where they live; the same nodes move, bindings and all.
  assert.match(extractFunction(APP, "applySidebarLayout"), /placeQuickSettings\(plan\.quickSettings\)/);
  assert.match(extractFunction(APP, "placeQuickSettings"), /\$\("rail-settings"\)/);
  // The rail's gear opens the popover rather than jumping to the full modal.
  const rail = extractFunction(APP, "syncSidebarRail");
  assert.match(rail, /svgIcon\("gear", 18\)/);
  assert.match(rail, /\(\) => toggleRailSettings\(\)/);
  assert.doesNotMatch(rail, /=> openSettings\(\)/);
  assert.match(extractFunction(APP, "tourAnchorFor"), /"rail-settings"/);
});

test("workspaces reorder by drag in every layout, through TabOrder's rule", () => {
  // Chips (Classic, Tabbed, Dock, Split) and rail buttons (Rail, Topbar) share one drag.
  assert.match(extractFunction(APP, "renderWorkspaceBar"), /wireWorkspaceDrag\(chip, i, "x"\)/);
  // The rail runs down the side in Rail and across the top in Topbar.
  assert.match(extractFunction(APP, "syncSidebarRail"), /wireWorkspaceDrag\(b, i, currentLayout\(\)\.place === "top" \? "x" : "y"\)/);
  assert.match(extractFunction(APP, "workspaceOrderAfter"), /TabOrder\.moveKey\(/);
  // The active workspace is tracked by index: it must follow its object.
  const reorder = extractFunction(APP, "reorderWorkspace");
  assert.match(reorder, /const active = ws\(\);/);
  assert.match(reorder, /state\.activeWs = state\.workspaces\.indexOf\(active\);/);
  assert.match(reorder, /saveWorkspaces\(\)/);
  // A drag's release must not also switch workspace.
  assert.match(extractFunction(APP, "wireWorkspaceDrag"), /addEventListener\("click", swallow/);
});

test("the diff viewer talks only to registered commands, and the session tab uses it", () => {
  const start = APP.indexOf("// ── Diff viewer ──");
  const end = APP.indexOf("// ── Details panel ──");
  assert.ok(start > 0 && end > start);
  const section = APP.slice(start, end);
  const main = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "main.rs"), "utf8");
  const handler = main.slice(main.indexOf("generate_handler!["));
  const used = [...section.matchAll(/invoke\("([a-z_]+)"/g)].map((m) => m[1]);
  assert.deepEqual([...new Set(used)].sort(), ["diff_dir", "git_blame", "git_log", "git_refs"]);
  for (const cmd of used) assert.match(handler, new RegExp(`\\b${cmd},`), `${cmd} is not registered`);
  assert.match(extractFunction(APP, "openDiffTab"), /openDiffViewer\(\{ key: `view:diff:\$\{s\.id\}`/);
  // Preferences persist next to the tour flags and are validated on load.
  assert.match(APP, /diffView: diffPrefs,/);
  assert.match(APP, /DiffView\.diffPrefsFrom\(data\.diffView\)/);
  // The workflow diff shares the navigator and the word marks.
  assert.match(extractFunction(APP, "renderWfDiffView"), /wfDiffTools\(head, layout, container, files\)/);
  assert.match(extractFunction(APP, "wfFillFileBody"), /DiffView\.hunkWordMarks\(h\.lines\)/);
});

test("only on-screen terminals hold a WebGL renderer, and releasing one frees its context", () => {
  // Every open tab of every workspace used to keep its own WebGL context —
  // Retina-sized drawing buffers plus glyph atlases — which was most of the
  // web view's footprint. The layout pass reconciles them.
  assert.match(extractFunction(APP, "fitAll"), /syncTerminalRenderers\(\)/);
  const sync = extractFunction(APP, "syncTerminalRenderers");
  assert.match(sync, /isConnected\) attachWebgl\(/);
  assert.match(sync, /else releaseWebgl\(/);
  // The addon's dispose never loses the context; without this the buffers wait for a GC.
  const release = extractFunction(APP, "releaseWebgl");
  assert.ok(release.indexOf("webgl.dispose()") < release.indexOf("loseContext()"), "dispose first, so the addon's own loss handler is gone");
  // attachWebgl is the only constructor of the addon.
  assert.equal((APP.match(/new WebglAddon\.WebglAddon\(\)/g) || []).length, 1);
  assert.match(extractFunction(APP, "attachWebgl"), /entry\.webgl \|\| entry\.webglGaveUp\) return/);
});

test("terminal output is pulled through pty_drain, never listened for as an event", async () => {
  // Tauri delivers an event by evaluating a script that embeds the payload,
  // and WebKit kept every one: the web view grew by all the output it received.
  assert.doesNotMatch(APP, /listen\("pty-output"/);
  assert.doesNotMatch(APP, /listen\("pty-exited"/);
  const vm = require("node:vm");
  const calls = [];
  let n = 0;
  const ctx = {
    calls,
    invoke: async (cmd) => {
      assert.equal(cmd, "pty_drain");
      if (n++ === 0)
        return [
          { kind: "output", session_id: "a", data: "aGk=" },
          { kind: "exited", session_id: "a", exit_code: 0 },
          { kind: "output", session_id: "b", data: "eA==" },
        ];
      return new Promise(() => {}); // the next long-poll never returns in the test
    },
    onPtyOutput: (sid, data) => calls.push(["out", sid, data]),
    onPtyExited: (sid, code) => calls.push(["exit", sid, code]),
    dlog: () => {},
    console,
    setTimeout,
  };
  vm.createContext(ctx);
  vm.runInContext(extractFunction(APP, "pumpPtyOutput") + "\npumpPtyOutput();", ctx);
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(calls, [
    ["out", "a", "aGk="],
    ["exit", "a", 0],
    ["out", "b", "eA=="],
  ]);
  assert.equal(n, 2, "it asks again right after a batch");
});

test("a repaint that changes nothing leaves the panes mounted, and hidden workflow tabs rebuild when shown", () => {
  const rp = extractFunction(APP, "renderPanes");
  const skip = rp.indexOf("last.sig === sig");
  assert.ok(skip > 0 && skip < rp.indexOf("entry.el.remove()"), "the no-op check runs before anything is detached");
  assert.match(rp, /lastPaneRender = \{ w, sig, root \}/);
  assert.match(rp, /rebuildWhenShown[\s\S]*rebuildViewTab\(p, e\)/);
  const rebuild = extractFunction(APP, "rebuildOpenWorkflowTabs");
  assert.match(rebuild, /if \(entry\.el\.isConnected\) rebuildViewTab\(key, entry\);\s*else entry\.rebuildWhenShown = true;/);

  // A scoped watcher event rebuilds only the items it names (plus the
  // board and the PR dashboard, which span every item).
  assert.match(rebuild, /only && key\.startsWith\("view:workflow:"\) && !only\.has\(/);
  assert.match(APP, /listen\("workflows-changed", async \(ev\) => \{[\s\S]*?new Set\(p\.items\)/);
});

test("every item can be discussed, and a discussion is a session, not a round", () => {
  // Outside the status switch: questions come up at every stage.
  const bar = extractFunction(APP, "renderWfActions");
  const at = bar.indexOf('"💬 Discuss…"');
  assert.ok(at > 0 && at > bar.lastIndexOf("switch (st)"), "offered after the per-stage switch");
  const fn = extractFunction(APP, "wfDiscuss");
  assert.match(fn, /invoke\("start_workflow_discussion"/);
  assert.match(fn, /pickWfAgent\(item, "discuss"\)/);
  assert.doesNotMatch(fn, /update_workflow_status|workflow_request_changes/, "it moves nothing");
});

test("session polls never overlap, and an unchanged list rebuilds no sidebar", () => {
  // A scan slower than the poll used to start a second one behind it, and
  // every tick rebuilt every session row whether anything had changed.
  const outer = extractFunction(APP, "refreshSessions");
  assert.match(outer, /if \(sessionRefreshRunning\)/);
  assert.match(outer, /while \(sessionRefreshAgain\)/);
  const once = extractFunction(APP, "refreshSessionsOnce");
  assert.match(once, /if \(key !== sidebarPaintKey\) renderSidebar\(\)/);
  // Direct callers always repaint, and record what they painted.
  assert.match(extractFunction(APP, "renderSidebar"), /^function renderSidebar\(\) \{\n  sidebarPaintKey = sidebarKey\(\);/);
});

test("a new item lives in the workspace unless tied to one repository", () => {
  // Only a review names its repository up front; everything else asks where
  // the work happens, the workspace first.
  assert.match(APP, /mode === "review-only" \? await pickWorkflowRepo\(\) : await pickWorkflowHome\(\)/);
  const home = APP.slice(APP.indexOf("async function pickWorkflowHome("));
  assert.ok(home.indexOf('value: "ws"') < home.indexOf('value: "repo"'), "the workspace is offered first");
  // A workspace item's PRs are the agent's: one per repository.
  const pr = APP.slice(APP.indexOf('add("Create draft PR…"'));
  assert.ok(pr.indexOf("item.repos && item.repos.length") < pr.indexOf('invoke("workflow_create_pr"'));
});

test("workflow items can be selected and deleted together", () => {
  // ⌘/⇧-click (or any click while selecting) ticks instead of opening.
  assert.match(APP, /if \(e\.metaKey \|\| e\.ctrlKey \|\| e\.shiftKey \|\| state\.wfSelecting\) \{/);
  // One dialog and one cleanup path for one item or many.
  assert.match(APP, /async function wfRemoveItem\(item\) \{\n  return wfRemoveItems\(\[item\]\);\n\}/);
  const bulk = APP.slice(APP.indexOf("async function wfRemoveItems("));
  assert.ok(bulk.indexOf("workflow_cleanup_preview") < bulk.indexOf("uiCheckChoice"), "preview before asking");
  assert.ok(bulk.indexOf("uiCheckChoice") < bulk.indexOf('invoke("remove_workflow_item"'), "ask before removing");
  // A selection never outlives its items.
  assert.match(APP, /for \(const k of \[\.\.\.state\.wfSelected\]\) if \(!keys\.has\(k\)\) state\.wfSelected\.delete\(k\);/);
});

test("the review composer is only ever opened by something that launches its answer", () => {
  // wfComposeReviewRound resolves the round's shape and launches nothing; a
  // caller that drops its answer is a button that does nothing (a wave
  // card's "Review its PRs…" did exactly that).
  const calls = [...APP.matchAll(/wfComposeReviewRound\(/g)].map((m) => APP.slice(Math.max(0, m.index - 40), m.index));
  const uses = calls.filter((pre) => !/function\s+$/.test(pre));
  assert.equal(uses.length, 1, "launchWfReview is the composer's only caller");
  assert.match(uses[0], /const picked = await $/);
  assert.match(APP, /review: \(\) => launchWfReview\(item, root, \{ prUrls: a\.urls \}\)/);
});

test("WebKit's own context menu never shows, whatever a handler stops", () => {
  // Capture phase: a bubble-phase guard is skipped by any handler that calls
  // stopPropagation (a dozen do), and the native menu then shows there.
  assert.match(APP, /^document\.addEventListener\("contextmenu", \(e\) => e\.preventDefault\(\), true\);$/m);
});

test("every GUI theme is a theme the config accepts, and gradients have flat fallbacks", () => {
  const table = APP.slice(APP.indexOf("const THEMES = {"), APP.indexOf("function themeGradients("));
  const gui = [...table.matchAll(/^  "?([a-z-]+)"?: \{$/gm)].map((m) => m[1]);
  const schema = fs.readFileSync(path.join(__dirname, "../../src/infrastructure/config/schema.rs"), "utf8");
  const list = schema.slice(schema.indexOf("const THEMES: &[&str] = &["));
  const rust = [...list.slice(0, list.indexOf("];")).matchAll(/"([a-z-]+)"/g)].map((m) => m[1]);
  assert.deepEqual(gui.sort(), rust.sort(), "THEMES in app.js and schema.rs must list the same ids");
  assert.ok(gui.includes("aubergine"));
  // A theme without a gradient keeps its flat look: every variable the CSS
  // reads is set either way.
  const fn = extractFunction(APP, "themeGradients");
  const css = fs.readFileSync(path.join(__dirname, "../dist/style.css"), "utf8");
  for (const v of new Set([...css.matchAll(/var\(--(grad-[a-z]+)\)/g)].map((m) => m[1]))) {
    assert.equal((fn.match(new RegExp(`"${v}"`, "g")) || []).length, 2, `${v} needs a flat and a gradient value`);
  }
});

test("design mode pastes a page's element as data, and never presses Enter", () => {
  const pane = extractFunction(APP, "buildBrowserPaneEl");
  assert.match(pane, /btn\("target", "Design mode[^"]*", \(\) => browserPickElement\(entry, pickBtn\)\)/);
  const send = extractFunction(APP, "sendPickedElement");
  // The message is Rust's (cleaned, framed as data); the frontend never builds one.
  assert.match(send, /invoke\("design_pick_message", \{ pick, note: note\.value \}\)/);
  assert.match(send, /entry\.term\.paste\(await message\(\)\)/);
  assert.doesNotMatch(send, /send_input|\\r|\\n"/, "a pick is pasted, never typed or submitted");
  assert.match(send, /hideBrowserWebviews\(\)/, "the native webview would paint over the dialog");
  assert.match(send, /wireBackdropDismiss\(backdrop, close\)/);
  const main = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "main.rs"), "utf8");
  for (const cmd of ["browser_pick_start", "browser_pick_poll", "browser_pick_cancel", "design_pick_message"]) {
    assert.match(main, new RegExp(`design_mode::${cmd}\\b`), `${cmd} is registered`);
  }
});

test("every view tab the save keeps comes back at boot", () => {
  // One list (tab-order.js) decides what is saved and what is rebuilt; a tab
  // listed there with no branch in restoreViewTab is saved and then dropped.
  const T = require("../dist/tab-order.js");
  const saved = extractFunction(APP, "workspacesJson");
  assert.match(saved, /TabOrder\.restorableView\(id\)/);
  const rebuild = extractFunction(APP, "restoreViewTab");
  for (const id of T.RESTORED_VIEWS) assert.ok(rebuild.includes(`"${id}"`), `${id} has no rebuild`);
  for (const p of T.RESTORED_VIEW_PREFIXES) {
    if (p === "view:workflow:") continue; // the fall-through branch
    assert.ok(rebuild.includes(`"${p}"`), `${p}… has no rebuild`);
  }
});

test("a restart reopens every tab of a workspace, not only the ones in a pane", () => {
  const restore = extractFunction(APP, "restoreWorkspaceSessions");
  assert.match(restore, /TabOrder\.backgroundTabs\(pendingTabOrder, shown\)/);
  assert.match(restore, /openingBehind\.add\(id\)/);
  assert.match(restore, /finally \{\s*openingBehind\.delete\(id\)/, "a failed reopen must not leave its id behind");
  assert.match(restore, /await restoreViewTab\(id, savedView\(id\)\)/, "a keeper tab's load is awaited inside the guard");
  // Behind the panes: the tab joins the strip and takes no pane.
  const assign = extractFunction(APP, "assignToFocusedPane");
  assert.match(assign, /^function assignToFocusedPane\(sid\) \{\s*if \(openingBehind\.has\(sid\)\) \{\s*renderTabs\(\);\s*return;/);
});

test("the inbox's attention statuses are the core's", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/domain/entities.rs"), "utf8");
  const body = rust.match(/fn needs_attention\(&self\) -> bool \{([\s\S]*?)\n    \}/)[1];
  const core = [...body.matchAll(/Self::(\w+)/g)].map((m) => m[1]).sort();
  const src = fs.readFileSync(path.join(__dirname, "../dist/attention.js"), "utf8");
  const js = src.match(/const SESSION_ATTENTION = \[([^\]]*)\]/)[1];
  assert.deepEqual([...js.matchAll(/"(\w+)"/g)].map((m) => m[1]).sort(), core);
});

test("the reload guard's mid-turn statuses are the core's", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/domain/entities.rs"), "utf8");
  const body = rust.match(/fn is_mid_turn\(&self\) -> bool \{([\s\S]*?)\n    \}/)[1];
  const core = [...body.matchAll(/Self::(\w+)/g)].map((m) => m[1]).sort();
  const js = APP.match(/const WORKING_STATUSES = new Set\(\[([^\]]*)\]\)/)[1];
  const gui = [...js.matchAll(/"(\w+)"/g)].map((m) => m[1]).sort();
  assert.deepEqual(gui, core);
});

test("a session tab switches faces through one function, and reading never resumes", () => {
  const src = require("./app-src").appSource();
  const body = (name) => {
    const at = src.indexOf(`function ${name}(`);
    assert.ok(at >= 0, `${name} exists`);
    return src.slice(at, src.indexOf("\n}\n", at));
  };
  assert.ok(!src.includes("openConversationTab"), "the conversation is a face, not a tab of its own");
  const writers = src.split("sessionFaces = ").length - 1;
  assert.equal(writers, 4, "declared, loaded, set by setSessionFace and by the new-session dialog");
  assert.match(body("focusTerm"), /entry\.conv/, "a conversation face takes the focus instead of the terminal");
  assert.match(body("dropTerminal"), /entry\.conv\.ctl\.stop\(\)/, "closing the tab stops its poll");
  assert.match(body("applySessionFace"), /sessionConversation\(/);
});

test("a tab's actions live behind one ⋯ that shows its right-click menu", () => {
  const src = require("./app-src").appSource();
  const body = (name) => {
    const at = src.indexOf(`function ${name}(`);
    assert.ok(at >= 0, `${name} exists`);
    return src.slice(at, src.indexOf("\n}\n", at));
  };
  const tabs = body("renderTabs");
  assert.match(tabs, /tab-more[\s\S]*tabMenuItems\(id\)/, "the ⋯ opens the tab's menu");
  assert.match(body("tabContextMenu"), /tabMenuItems\(sid\)/, "right-click shows the same list");
  assert.ok(!/setSessionFace|reloadSession/.test(tabs), "no face or reload icon of its own on the tab");
  const items = body("tabMenuItems");
  assert.ok(items.indexOf("faceMenuItems(") < items.indexOf("Rename session"), "a session's face comes first");
  assert.ok(items.indexOf("Reload (") < items.indexOf("Rename session"), "then its reload");
});

test("the window's / shortcut leaves every text field alone, the composer's textarea included", () => {
  const at = APP.indexOf('if (e.key === "/" && !inInput)');
  assert.ok(at > 0, "the / shortcut is guarded by inInput");
  const guard = APP.slice(APP.lastIndexOf("const inInput", at), at);
  for (const field of ['"TEXTAREA"', '"INPUT"', '"SELECT"', "isContentEditable"]) assert.ok(guard.includes(field), field);
});

test("the theme picker groups Dark, Light, Gradient and Animated, and every theme lands in exactly one", () => {
  const themeGroups = new Function(`${extractFunction(APP, "themeGroups")}; return themeGroups;`)();
  const table = APP.slice(APP.indexOf("const THEMES = {"), APP.indexOf("/// The theme picker's groups"));
  const THEMES = new Function(`${table}; return THEMES;`)();
  const groups = themeGroups(THEMES);
  assert.deepEqual(groups.map((g) => g.label), ["Dark", "Light", "Gradient", "Animated"]);
  const all = groups.flatMap((g) => g.ids);
  assert.deepEqual([...all].sort(), Object.keys(THEMES).sort(), "each theme once");
  assert.equal(groups[0].ids[0], "clash-dark");
  assert.equal(groups[1].ids[0], "clash-light");
  const grad = groups[2].ids;
  assert.ok(grad.every((id) => THEMES[id].gradient), "only gradient themes in Gradient");
  const firstLight = grad.findIndex((id) => !THEMES[id].dark);
  assert.ok(firstLight > 0 && grad.slice(firstLight).every((id) => !THEMES[id].dark), "dark gradients first");
  for (const id of ["dusk", "aurora", "nebula", "sunset", "glacier", "sorbet", "lavender", "seafoam", "blossom", "vaporwave", "mango"]) assert.ok(grad.includes(id), id);
  assert.ok(grad.every((id) => !THEMES[id].gradient.fx), "no animated theme in Gradient");
  const fx = groups[3].ids;
  assert.ok(fx.length && fx.every((id) => THEMES[id].gradient.fx), "only animated themes in Animated");
  for (const id of ["lava-lamp", "disco", "unicorn"]) assert.ok(fx.includes(id), id);
});

test("an animated theme moves a backdrop the stylesheet knows, and every other theme switches it off", () => {
  const table = APP.slice(APP.indexOf("const THEMES = {"), APP.indexOf("/// The theme picker's groups"));
  const code = `${table}; ${APP.slice(APP.indexOf("const FX_MOTIONS = {"), APP.indexOf("/// The backdrop custom properties"))}; ${extractFunction(APP, "themeFx")}; return { THEMES, FX_MOTIONS, themeFx };`;
  const { THEMES, FX_MOTIONS, themeFx } = new Function(code)();
  const css = fs.readFileSync(path.join(__dirname, "../dist/style.css"), "utf8");
  // The rule reads exactly the variables themeFx sets.
  const read = [...new Set([...css.matchAll(/var\(--(fx-[a-z-]+)/g)].map((m) => m[1]))].sort();
  assert.deepEqual(read, Object.keys(themeFx(THEMES["clash-dark"])).sort());
  for (const anim of Object.values(FX_MOTIONS).flat().flatMap((m) => m.split(", "))) {
    assert.ok(css.includes(`@keyframes ${anim.split(" ")[0]} `), `${anim} has keyframes`);
  }
  assert.match(css, /prefers-reduced-motion: reduce\) \{\s*#fx-backdrop > div \{ animation: none !important; \}/);
  for (const [id, t] of Object.entries(THEMES)) {
    const vars = themeFx(t);
    if (!(t.gradient && t.gradient.fx)) {
      assert.ok(Object.values(vars).every((v) => v === "none"), `${id} has no backdrop`);
      continue;
    }
    assert.ok(FX_MOTIONS[t.gradient.fx.motion], `${id}: unknown motion`);
    // The middle layer is optional, and moves exactly when it is drawn.
    assert.equal(vars["fx-mid"] === "none", vars["fx-motion-m"] === "none", `${id}: a middle layer needs its motion, and only it`);
    // The phone takes the look through lookVars: short, plain values only.
    for (const [k, v] of Object.entries(vars)) {
      if ((k === "fx-mid" || k === "fx-motion-m") && v === "none") continue;
      assert.ok(v !== "none" && v.length < require("../dist/remote-model.js").LOOK_VAR_MAX && !/[;{}]/.test(v), `${id}: ${v}`);
    }
  }
  // The chrome is see-through only where a backdrop is behind it.
  const grads = new Function(`${extractFunction(APP, "themeGradients")}; return themeGradients;`)();
  assert.match(grads(THEMES["lava-lamp"])["grad-chrome"], /#3a12308c, #4a1a128c/);
  assert.match(grads(THEMES.vaporwave)["grad-chrome"], /#3a1c6e, #0f4a5c\)/);
});

test("the theme follows the system's light and dark only when asked, and falls back on an unknown pick", () => {
  const table = APP.slice(APP.indexOf("const THEMES = {"), APP.indexOf("/// The theme picker's groups"));
  const themeFor = new Function(`${table}; ${extractFunction(APP, "themeFor")}; return themeFor;`)();
  const s = { theme: "nord", themeFollow: false, themeDark: "synthwave", themeLight: "unicorn" };
  assert.equal(themeFor(s, true), "nord");
  assert.equal(themeFor(s, false), "nord");
  assert.equal(themeFor({ ...s, themeFollow: true }, true), "synthwave");
  assert.equal(themeFor({ ...s, themeFollow: true }, false), "unicorn");
  assert.equal(themeFor({ ...s, theme: "gone" }, true), "clash-dark");
  assert.equal(themeFor({ ...s, themeFollow: true, themeDark: "gone", themeLight: "gone" }, true), "clash-dark");
  assert.equal(themeFor({ ...s, themeFollow: true, themeDark: "gone", themeLight: "gone" }, false), "clash-light");
  // Everything that paints or names the theme in force reads it through one path.
  assert.doesNotMatch(APP, /applyTheme\(state\.settings\.theme\)/);
  assert.match(APP, /SYSTEM_DARK\.addEventListener\("change", \(\) => state\.settings\.themeFollow && paintTheme\(\)\)/);
});

test("every kind of field in the new-session dialog has the dialog's look", () => {
  const html = fs.readFileSync(path.join(__dirname, "../dist/index.html"), "utf8");
  const css = fs.readFileSync(path.join(__dirname, "../dist/style.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const modal = html.slice(html.indexOf('<div id="new-session-modal">'), html.indexOf("<script"));
  const kinds = new Set([...modal.matchAll(/<(input|textarea|select)\b([^>]*)>/g)]
    .filter(([, , attrs]) => !/type="(radio|checkbox)"/.test(attrs))
    .map(([, tag]) => tag));
  assert.ok(kinds.has("textarea"), "the first message is a textarea");
  for (const tag of kinds) {
    const styled = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].some(
      ([, sel, body]) => sel.split(",").some((s) => s.trim() === `#new-session-modal ${tag}`) && /width:\s*100%/.test(body) && /background:/.test(body),
    );
    assert.ok(styled, `#new-session-modal ${tag} has no full-width themed rule`);
  }
});

test("no animated theme draws a picture", () => {
  // A backdrop reads by its motion: glows and dots, never a drawn shape
  // (a flame, a fish, a petal). Dots may be an inline SVG of circles.
  const layers = APP.match(/^\s+(?:back|mid|front): ".*",$/gm) || [];
  assert.ok(layers.length >= 12, "the animated themes' layers");
  for (const l of layers) assert.doesNotMatch(l, /<path|<use|<ellipse|<polygon|<rect|<image/, l.slice(0, 80));
  // Every tile that falls or rises is a quarter or an eighth of the layer tall.
  for (const l of layers.filter((x) => !x.includes("data:image"))) {
    for (const [, h] of l.matchAll(/ \/ [\d.]+% ([\d.]+)%/g)) assert.ok(["25", "12.5"].includes(h), `${h}% tile in ${l.slice(0, 60)}`);
  }
});

test("a status change refreshes the list at once, spaced from the last refresh", () => {
  const decls = APP.slice(APP.indexOf("const LIVE_REFRESH_GAP_MS"), APP.indexOf("function refreshSessionsLive("));
  const run = new Function(
    "sessionRefreshAt", "Date", "setTimeout", "refreshSessions",
    `${decls}${extractFunction(APP, "refreshSessionsLive")}\nreturn refreshSessionsLive;`,
  );
  const waits = (last) => {
    const timers = [];
    let refreshed = 0;
    const live = run(last, { now: () => 10000 }, (fn, ms) => timers.push({ fn, ms }), () => refreshed++);
    live();
    live(); // a burst is one refresh
    assert.equal(timers.length, 1);
    timers[0].fn();
    assert.equal(refreshed, 1);
    live();
    assert.equal(timers.length, 2, "the next change is followed too");
    return timers[0].ms;
  };
  assert.equal(waits(8000), 0);
  // Longer than MIN_SAMPLE_GAP_MS (main.rs), or a queued prompt never leaves.
  assert.ok(waits(10000) > 1000);
});

test("a new session's first message goes with the request that starts it, never after", () => {
  // The list does not hold the session yet: one sent after could be refused.
  const app = require("./app-src").appSource();
  const phone = fs.readFileSync(path.join(__dirname, "../dist/remote/remote.js"), "utf8");
  const body = (src, from, to) => src.slice(src.indexOf(from), src.indexOf(to, src.indexOf(from)));
  const create = body(app, "async function createSession(", "\n}");
  assert.equal(create.match(/^\s+first,$/gm).length, 2, "with and without a worktree");
  const assisted = body(app, "async function startAssistedKeeper(", "\n}");
  assert.match(assisted, /first: \[assistedKeeperPrompt/);
  const form = body(phone, "function newSessionForm(", "async function openStarted");
  assert.match(form, /first: text/);
  for (const src of [create, assisted, form]) assert.doesNotMatch(src, /conversation_send|queue_prompt|"say"/);
});
