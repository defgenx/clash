# Workflows — user guide

A pipeline manager for AI-assisted development, in the [desktop app](gui.md):
one **item** per piece of work, taken from idea to plan to code to PR by Claude
Code, OMP or Hermes agents, with you approving every step. Everything is plain files,
so an item's whole history stays readable outside clash. Workflows are
GUI-only.

This guide covers what you see and click. The agent-side file contract and the
design behind each rule are in [workflows.md](workflows.md).

- [Starting an item](#starting-an-item)
- [The pipeline](#the-pipeline)
- [The action bar](#the-action-bar)
- [Reading an item](#reading-an-item)
- [Projects in waves](#projects-in-waves)
- [Reviewing the diff yourself](#reviewing-the-diff-yourself)
- [Requesting changes](#requesting-changes)
- [Check runs](#check-runs)
- [Agent review rounds](#agent-review-rounds)
- [Applying a round](#applying-a-round)
- [Explaining](#explaining)
- [Comparing plan vs changes](#comparing-plan-vs-changes)
- [Code review and PR verdicts](#code-review-and-pr-verdicts)
- [Going back](#going-back)
- [Pull requests](#pull-requests)
- [Many pull requests](#many-pull-requests)
- [Multi-repo work](#multi-repo-work)
- [PR stacks](#pr-stacks)
- [Ticket trackers and sharing](#ticket-trackers-and-sharing)
- [Agents, models and skills](#agents-models-and-skills)
- [Storage](#storage)

## Starting an item

The `+` button on the WORKFLOWS section asks how the item starts:

| Mode | Starts at | Use it when |
|---|---|---|
| **Full workflow** | `draft` | you have an idea: an agent plans, you approve, it implements |
| **From a plan I already have** | `plan-review` | the plan exists: paste it, point at a markdown file, or pick a scratch note. No planning agent runs |
| **Review only** | `diff-review` | the code is already written: give a **PR** (URL or number) or a **local branch** and get just the review loop |

Then say where the work happens. **Workspace** (the default) ties the item to
no repository: it lives in the folder that holds your repositories (set once in
Settings → Folders → Workspace, or asked the first time — clash never creates
it), and the ticket and the plan decide which repositories change. The agent
creates a worktree in each one, `<repo>-worktrees/<branch>`, and clash finds
them again from the item's branches and PRs: the Diff tab lists one row per
repository, the agent opens the PRs (one per repository, and per wave), and
**🗑 Remove…** cleans every worktree and local branch it made. **One
repository…** keeps the single-repository item (picked from your open sessions
and existing projects, or **Browse…**). A review-only item always names its
repository. Give it a title and optionally a **description** of the
goal. The planning agent reads the description first, which saves half the
requirements questions.

**Review only** resolves the PR through `gh`, checks its branch out (reusing an
existing worktree of it), and diffs against the PR's own base. A PR URL is
looked up in its own repository, so a link to another repo is refused by name
rather than resolved to whatever local PR shares the number. No plan is written
and no draft-PR stage runs, since the PR isn't clash's.

When a repository ships worktree setup scripts (`.superset/config.json`), the
agent is told about them and runs them before it needs tests or commit hooks.

Planning reads the repo in place. On a one-repository item, the first round that
writes code gets its own git worktree and branch, unless the item is set to work
in place.

## The pipeline

`draft → planning → plan-review → changes-requested → implementing →
diff-review → pr-draft → pr-ready → done`, plus `abandoned` from anywhere and
`reviewing` while an agent review round runs.

- The **PR stages are optional**: approving a diff can close the item outright,
  for repos that merge straight to their default branch.
- A **pipeline stepper** at the top of every item shows the mode's stages, where
  the item is, and how many rounds it has been through.
- Decision stages (plan review, diff review, PR draft) badge the sidebar, fire a
  desktop notification and appear in the
  [attention inbox](gui.md#attention-inbox).
- An item **follows its primary PR**: merged on GitHub → `done`; flipped to
  ready for review on GitHub → `pr-ready` on the next refresh.

## The action bar

Every item has an action bar in three labeled zones — at the bottom in the
Tabs view, as the next-step card on top of the content in Workbench (where
the Item zone is its **More** menu):

- **This step · stays here** — **🔍 Check…** and **▾** (every review and
  explanation, see [Check runs](#check-runs)), opening the PR or the session.
- **Continue · moves the item** — the decisions that advance the pipeline.
- **Item · back, park, share** — the item as a whole.

Its top line says whose move the item is on — **Your move** (with how long it
has waited, its edge glowing brighter as the wait grows), **Their move** (with
the agent at work and the step it is on; a click opens its session) or **At
rest** — and the item's sentence (*Changes wait for your review*).

Above the zones, a **Suggested next** strip says what to do now and why, along
with what it already checked:

1. a review round came back and isn't applied yet → **↻ Apply**
2. comments are still open → **✎ Request changes…**
3. PR threads are waiting on you → **⇄ Answer PR threads**
4. this iteration's plan or code has no review yet → **⌕ Plan review** /
   **⌕ Code review**
5. nothing has compared the change with the plan → **⇄ Compare plan vs
   changes**
6. a ready PR has no verdict for this iteration (after its code review) →
   **⌕ Code review** ending in *Post a verdict on the PR*
7. otherwise → **Approve**

Due checks (3–6) are suggested **together**, as chips with one **▶ Run N
checks** button: untick a chip to leave it out, or **Options…** for the full
checklist. Checks that post on GitHub start unticked. Anything else is a
button of the bar, which moves up beside the reason. In the Workbench the card
reads top to bottom: the suggestion, then the decisions that move the item,
then this step's tools as a quiet footer; on a narrow tab each band stacks its
caption above its buttons. While a check run is in
flight, the strip shows its progress instead. The agents advise too, through a
`**Next:**` line at the end of every review round and of the executor's
hand-off, but clash's own checks rank first. "Reviewed" means reviewed **at this
iteration**: after a fix round, the code is due for review again.

**Jev** can join in (*Settings → Decisions*, off by default,
with an OpenRouter key): TypeSafe's decision model suggests the next step where
neither clash nor the agents said anything, and rates how risky a change is,
which makes a suggested review deep. It can also hold back a check run's
automatic apply when it is sure the findings are not worth a change round, and
it shows the option it would pick on each open decision (*🧭 Take Jev's picks*).
It never starts anything itself: nothing it alone suggests runs on autopilot,
and a decision is answered only when you click. When on, excerpts of the item
(stage, plan, latest review round, hand-off and change, under 24 KB) are sent
to the endpoint. Details: [Jev](workflows.md#jev).

What Jev thinks is always in view: a **🧭 Jev** strip under the suggestion
holds a chip per answer — its next step, whether the waiting review round is
worth applying, the change's risk, its picks on open decisions — solid when it
is sure enough to act (at the confidence you set), dashed and dimmed when it
only leans. **Details ▾** unfolds each answer with its confidence, its
runners-up and what it does; in a wide Workbench tab the rail's **🧭 Jev** card
shows the same. A board card carries what Jev is sure of (*🧭 apply the review
83% · risky*).

`workflows.assist` sets how far it goes (*Settings → Workflows → Next-step
assist*):

- `suggest` (the default) highlights the step.
- `autopilot` also starts the suggested checks after each agent hand-back, as a
  check run allowed to apply what its rounds say is worth applying — only checks
  that post nothing. It stops before every approval, PR flip, change request and
  GitHub post, and after 3 runs on an item until you click something there (the
  count survives a restart).
- `off` gives the plain bar.

Neither mode loops: when three review rounds of the same kind in a row each
asked for changes, the suggestion stops proposing a fourth and hands you the
decision instead, saying so. A round that finds nothing worth applying resets
that count.

## Letting items run: the drive, the queue and swarms

**The drive** is how far one item goes without you (item ⚙ Settings → *How it
moves*). Left alone it follows *Next-step assist*; set, it wins:

| Drive | What clash does on its own |
|---|---|
| **Step by step** | Nothing. It suggests the next step. |
| **Reviews on their own** | Runs the due reviews after each hand-back and applies what they find worth applying. |
| **On its own** | Also starts the item when its turn comes, and builds the plan once a review of it says to build it as written. A review that leaves a question for you stops it there. |

Code is never approved for you. An item on its own stops at code review with
the diff, its reviews and its PR waiting, and nothing is posted or marked
ready on the way. Moving an item back by hand takes it off *On its own* (it
becomes *Step by step*), so it stays where you put it.

**Waits on** (same group) lists the items this one must not start before.
It starts once each of them is done. If one is abandoned or removed the item
says **Blocked** until you untick it — a removed one stays in the list,
marked *no longer exists*. You can always start a waiting item
yourself.

**The queue.** Draft items on *On its own* sit in the board's **Queued**
lane and start oldest first, as many at a time as *Settings → Workflows →
Items working at once* allows (2 by default; items you started count). clash
must be open for the queue to move.

**A swarm** is the quick way to set all of that up: ⊞ board → **New swarm**.
Give the goal, what every part should know, two to ten parts, and optionally
a last item (integration, the release) that waits on every part. clash
creates one item per part, on *On its own* unless you pick another drive, and
they start as slots free up. Each part gets its own plan, reviews and PR —
use [waves](#projects-in-waves) instead when the work needs a single plan.

On **Hermes**, a round that splits its work runs it on Hermes Kanban, on a
board named `clash` that clash creates. The cards show on the item
(*Agent's board · 2/5*) and clash keeps them moving, so Hermes's gateway does
not have to run. [Details](workflows.md#an-agents-own-board).

## Talking about an item

Not everything is a change request. **💬 Discuss…** (in *This step*, at every
stage) opens a session that knows the item — its stage, branch, PRs and waves,
and which files hold the plan, change requests, review rounds, comments,
hand-off and explanations — to ask a question or think something through.
It starts fast: it reads none of those files up front, only the one your
question needs. Give it a topic or leave it empty (it then says in a line
where the item stands and asks what you want to discuss). It reads, and changes nothing
unless you ask: then it can edit the plan, the waves and the comments, or move
the item to another stage, but never while another agent is working on the
item. When the conversation reaches work for the next round it suggests the
change request to record. It runs beside whatever
the item is doing and shows among the item's agents.

**◉ Keepers…** (also in *This step*) hands the item to a
[keeper](keepers.md#keepers-and-workflows): ask one about it now, or have one
watch it — its hand-backs, failing CI, new PR threads and new decisions each
become a call. A keeper allowed to propose items can also file new ones; they
arrive as drafts marked **◉ proposed by** in the header, and nothing starts
until you start it.

## Reading an item

An item tab opens in one of two views (*Settings → Appearance → Workflow item
view*), over the same documents and actions:

- **Workbench** (default) — a grouped outline on the left: **Build** (Plan,
  Diff), **Feedback** (Change requests, Agent reviews, Decisions, Hand-off), **Explained**
  (Plan explained, Changes explained, Plan vs changes), **History** (Revisions,
  Timeline), then **Item** (⚙ Settings, badged with the number of things the
  item sets for itself). Counts and open comments show as
  badges, a document not written yet is dimmed. The main column opens on the
  **next-step card** — the suggested step with its reason, this step's actions
  and the decisions that move the item — with the Item actions (move back,
  share, abandon…) folded into its **More** menu, so "where am I" (the stepper)
  and "what now" sit together above the content.

  When the tab is wide (about 1180px and up), a **rail** on the right keeps
  the item's context in view whatever you read, beside the next-step card and
  the content: **Waves** (where the project stands, a chip per wave), **Pull
  requests** (counts, when they were last checked, a chip per PR with its
  state, refresh), **Decisions** (while the agent's questions wait), **🧭 Jev**
  (what Jev thinks, while it has said something) and
  **Agents** (the item's sessions, running first — click to open). The header then drops its PR and wave chips, which the rail repeats,
  and a card whose tab is open is left out. In a narrow tab (a split pane, a
  small window) there is no rail.
- **Tabs** — one row of tabs above the content and the action bar below it.

The grouping is the pure `gui/dist/wf-outline.js` (tested); both views are
built from one sub-view list, so they can never disagree about what an item
has. The view is `appearance.workflow_view` (`workbench` | `tabs`);
`buildWorkflowView` builds the `subViews` list once and Workbench renders it
through `wfRenderOutline`, so a new sub-view needs no view-specific code — an
id no group names still lands in the outline. The **More** menu
(`wfFoldItemZone`) clicks the bar's *real*, hidden buttons, so their
`busyButton` lock, confirmations and handlers stay the bar's: an action is
never re-implemented for the menu. The rail's width is the **tab's** (the
`wfitem` container query), so a split pane stays narrow; the next-step card
stays on top of the content at every width. The **?** in an item's header walks through its tab in either view (it
also runs by itself the first time you open an item).

| Tab | Holds |
|---|---|
| **Plan** | the current `plan.md`, rendered; *Edit plan.md* opens it in clash's own editor (a tab beside the item, `⌘S` saves), *Open in editor…* in one of yours |
| **◫ Revisions** | every plan version (one per applied review round), any version's full text, and **⇄ Changes** between any two |
| **Diff** | the change, with line comments; its source picker can also show a linked PR's diff (view-only) |
| **Change requests** | *your* notes, one section per round — what the next agent round reads first |
| **↩ Hand-off** | the workflow agent's note from its last phase: what it did, what it is unsure about, what it tested, what it suggests next |
| **❓ Decisions (n)** | the questions the agent asked you, kept across rounds — see [Answering decisions](#answering-decisions) |
| **Agent reviews (n)** | every review round's verdict and findings, with jump chips, opening on the latest |
| **◫ Plan explained** / **◫ Changes explained** | the explainer's two documents (see [Explaining](#explaining)) |
| **⇄ Plan vs changes** | the latest plan-vs-changes comparison |
| **Timeline** | one newest-first feed of every change round (your note, the plan diff, the plan as it stood, the code diff) and every review round |
| **⚙ Settings** | what this item sets for itself, in the Settings window's cards, each row with its explanation: *About this item* (title, what it is for), *Agents* (agent CLI, how rounds run, implement rounds as a [team](teams.md) while teams are on, session names), *Pull requests* (PR skill, PR stacking, diff base), *Sharing* (ticket), *Workspace* (work in the repository, plus the item's facts). The top line names what departs from clash's settings, the tab's label counts it, and a row that overrides a default shows that default, where it is set and *Use the default* |

Workflow sessions are named by item and job (`Auth refactor · implement`,
`· plan review r2`, `· code review r1`, `· explain plan`, `· plan vs changes r1`,
`· answer PR comments`), so the sessions list says what each agent is doing.

## Projects in waves

An item can be one task or a whole project. When the planner sees a project,
it splits the plan into **waves**: slices you implement, review and approve
one at a time, in order, inside the same item and worktree. Each wave gets
**its own branch and its own PRs** and ships on its own: work that needs
several releases is planned as one wave per release at least. Each wave says
which waves it needs first and which parts of the code it touches. A single
task has no waves and works as before. Waves are shown as **Wave 1, Wave 2…**
(`w1`, `w2` are only their ids in `waves.json`, and the plan's sections are
headed `## Wave 1 — …`, `## Wave 2 — …` to match).

**Branches.** A wave's branch is the item's branch plus its id
(`saturn-audit-logs-w2`), in every repository the wave changes. While the wave
it depends on still has an unmerged PR, the new wave's branch starts from that
wave's branch and its PR is stacked on it; once that PR merges, the next wave
starts from the base branch. Merged or signed-off work is never rewritten. A
wave already started on the item's branch before waves had their own branches
keeps going there.

- **Approve plan → start waves…** asks which waves to start. The first ready
  one is ticked. You can tick another only when it doesn't depend on the
  first and touches different code; the agent then builds them in parallel,
  in one round, each on its own branch, and you sign them off together.
- When the round comes back (at **PR draft** when it opened or updated the
  waves' draft PRs, else at diff review), review it as usual (your diff
  review, a code review, plan vs changes). The reviewers judge the round's
  waves — each on its own branch and PRs — treat signed-off waves as context,
  and never call a wave that hasn't started yet missing.
- **✓ Sign off Wave 2 → next waves…** signs off the round's waves and offers the
  ones that became ready; **✓ Sign off Wave 2 only** signs off without starting
  anything; **▶ Start next waves…** picks up from there later. Sign-off is
  offered at diff review, PR draft and PR ready, and it **seals** the wave: clash records the commit its work ends at, and every
  later agent round is told that work is accepted and must be left alone
  (anything it has to touch there, it reports; a plan revision may not change,
  remove or renumber a signed-off wave). It unlocks the waves that
  waited for it. The dialog lists what is still open (comments, PRs not
  merged, threads) and can also mark the wave's draft PRs ready for review on
  GitHub — unticked unless you tick it.
- Before you sign a wave off, clash checks what it would seal in every
  repository: commits not pushed yet and uncommitted changes are listed, and
  a wave with no PR and no commits on its branches asks you to tick *Sign off
  anyway*. Signing off records where each repository's wave branch stood.
- **Request changes** during a wave sends the fix round back to the same
  waves. Moving the item back to the plan (draft, planning or plan review)
  ends the round's waves: nothing is in flight until you start waves again.
- **Approve → done** and **Approve → PR draft** appear once the last waves
  are in review, and sign them off on the way. Each wave's PRs are opened from
  its own branch, so they can be reviewed, merged and deployed one wave at a
  time.
- **Explain changes** and **Compare plan vs changes** work wave by wave: a
  round explains or compares only the waves in review, and when you sign a
  wave off, its explanation and its comparison are kept as that wave's
  record. Both tabs have a picker to read the current document or any signed
  -off wave's. Once every wave is signed off, the next comparison covers the
  whole project — what fell between waves, what a later wave undid — and the
  suggestion strip proposes it before you finish the item.
- A merged PR does not finish a project in waves. A single task closes when
  its PR merges; a project in waves closes on a merge only once every wave is
  signed off, so the first wave's PR landing on main leaves the rest to do.

A project in waves opens on its **Waves** tab, a roadmap:

- At the top, in plain sentences, what is happening and what you do next
  ("Wave 1 · Foundations is waiting for your approval. 2 of 8 PRs merged, 6 still
  open. Next: get its PRs merged, then approve it — that unlocks Wave 2."), a
  track of every wave's state, and — in the Tabs view — the approve/start
  buttons (the Workbench's next-step card above already carries them).
- While waves are being built, a **Live** panel says which ones (several when
  they run in parallel — still one agent, one worktree), what the agent is
  doing right now and when it last did something, with a button to its session.
- Then the waves, as a **Flow** (steps left to right; waves the plan allows
  to run in parallel sit in one column framed *⇉ parallel*), a **List** (steps
  top to bottom) or **One at a time** (one wave unfolded, ← → to step through;
  *Details →* on any card opens it there). A plan with parallel steps opens on
  the Flow, a straight chain on the List. Running parallel waves in parallel is
  your call: the step offers **▶ Start Waves 2 and 3 together…**, each card **▶ Start
  Wave 2 alone…**. Each wave shows what it delivers, its state, how many of
  its PRs are merged, its tickets (linked to your tracker) and the PRs still
  open (click to open, right-click for the PR's actions). It also says what is
  in its way — the wave it waits for (click to go there), or before approving:
  PRs not merged yet, threads waiting on you, PRs the last refresh missed —
  and carries its own actions: approve the round, start it, review its open
  PRs, open them, open the agent's session. *Scheduling* (in the unfolded
  view) lists what it waits for, what it can share a round with and the code
  it touches.

The tab uses the space it has: in a wide tab the "now" panel and a summary
of the PRs stay on the left while the steps fill the rest, with a step's waves
side by side (the PR summary steps aside when the item's right-hand rail
shows the same counts); in a narrow one (a split pane, a small window) it is
a single column.

A PR belongs to a wave when the wave lists it (the agent adds each PR it
opens), when it comes from the wave's branch, or when its branch names a
ticket only that wave lists; one PR may belong to several waves. The header
shows `Waves 2/5 · Wave 3 in progress`, and the suggested next step points at
the wave buttons. A
`waves.json` that can't be used (a wave that depends on itself, a loop, an
unknown wave) shows the reason and blocks starting new waves: request changes
on the plan so the planner fixes it. A fix round or a relaunch still runs, and
is asked to repair the file.

## Reviewing the diff yourself

Hover any diff line and press `+` to leave a GitHub-style comment. Threads
support reply, edit, resolve, *won't fix* and *park* (kept, but not sent with
the next round). The ↑/↓ buttons in the diff header step through open comments,
expanding collapsed files on the way. Comments re-anchor by content when the
diff moves between iterations, and are never dropped: one that can't be placed
lands in an orphan tray.

## Requesting changes

**✎ Request changes…** opens a composer. What it records is appended verbatim
to `review.md` and is the first thing the next round reads, so it is effectively
that round's prompt. It has three parts:

- **The note** (left): free text, with a **What / Why / Out of scope** scaffold
  and *Review findings…* from any review round one click away, plus a
  **Changes** list — one line per thing to do, numbered in the note
  (`### Changes`) so the agent can report on each. *Preview* shows exactly what
  will be recorded, comments included.
- **Comments to fix** (right, when the diff has open comments): grouped by file,
  filterable to yours or the agent's. Untick a comment to *park* it — it stays
  on the diff for a later round; *Include all* / *Park all* act on the filtered
  list. *How to fix* adds a line of guidance to one comment, recorded under
  `### On the comments`; ↗ shows it in the diff, ✕ deletes it.
- **Then** (footer): *Record only*, or *Record & launch the fix round* with its
  agent, interaction mode and, optionally, a different executor skill. The line
  beside the buttons says what will be sent and how many comments are parked.

⌘↵ sends. A dismissed composer keeps its draft — note, changes and guidance —
until it is sent.

Recording a round freezes the iteration first (diff, plan, comments and the
agent's hand-off under `history/`), so every round has a before and after. Where the request lands
decides what the agent may touch:

- At **plan review**, the round revises the plan.
- Everywhere else, it changes the **code** and never rewrites `plan.md`. To
  amend the plan, use **↩ Move to… → plan-review** first.

When the item has a PR, the fix round pushes so the PR follows.

## Answering decisions

The agent ends each phase with the questions only you can answer, numbered
`D1`, `D2`… with the options it sees and the one it recommends. clash keeps
them across rounds — the hand-off itself is rewritten every phase — in the
**❓ Decisions** tab, and the bar shows **❓ Decisions (n)** at every stage
parked on you; it is the suggested next step while any is open, ahead of
approving or applying a review. The inbox row of the item says how many wait.

The tab opens on a summary — how many wait on you, how many are answered and
how many of those answers still have to reach a round, with a progress bar —
and **✓ Accept all n recommendations** when several open questions have a
recommended option. Below it, **Open / Settled / All** and a search over
questions, options and answers. Each open question is a card: its id, how
long it has waited (a question carried over two rounds or more is marked),
the options as cards (the recommended one ringed in green), a free-text
answer (⌘↵), **✓ Take the recommendation**, **💬 Discuss…** (a session that
knows the item, opened on that question), **🤖 Let the agent decide** (the
next round chooses itself — the recommendation unless what it learns argues
otherwise — and says which and why in its hand-off; **🤖 Let the agent decide
all** in the header does it for every open question) and **Drop** for a
question nobody needs answered any more. A delegated answer is marked
*agent decides*; **Decide it myself…** takes it back. Settled cards show the answer and where it stands —
*goes to the next round* or *handed to iteration N* — and can be answered
again. An answer goes to the next round — whatever starts it:

- the next agent launch names it in its kickoff (`Decisions: D3 (answered: …)`);
- your next change request appends it to the note under `### Decisions` (the
  composer says which answers ride along).

Each answer is handed out once; the agent re-asks under the same id only if it
still could not settle it. A question the agent stops listing stays until you
answer or drop it.

## Check runs

Every review and explanation starts from one place on the action bar:

- **🔍 Check…** opens a checklist of every check the stage allows (plan or code
  review, plan vs changes, explain plan, explain changes, answer PR comments),
  the suggested ones ticked. Each row has its own options (depth, how a code
  review ends — findings kept here, posted as comments, or a verdict on the PR —
  focus, which PRs) and a **Run only this →** link; at the
  bottom, which agent, how the rounds run, and whether to apply the findings
  when the run finishes.
- **▾** runs one check on its own, through that check's own dialog.

A pick runs as one **check run**:

- explanations start at once, alongside everything else;
- the other checks run one after another over the same code, in a fixed order
  (a verdict last);
- then at most **one** change round for every round worth applying, instead of
  one fix round per check — automatically if you allowed it, otherwise through
  **↻ Apply** on the strip (apply now, or edit the note first).

While it runs, the strip shows `Checks · 1 of 2 done · code review running ·
next: plan vs changes`, with **Skip next**, **Stop after this one**, **Retry** /
**Skip** for a failed check, and **✕** to close the run. The run is saved in the
item's `run.json`, so quitting clash or an update restart doesn't lose it: it
picks up where it stopped on the next launch.

## Agent review rounds

**⌕ Plan review** (at plan review) and **⌕ Code review** (diff review and both
PR stages) — from **🔍 Check…** or **▾** — hand the item to a reviewer agent. A
round is a side trip: the item goes to `reviewing` and comes back exactly where
it started. Rounds are unbounded, and nothing advances until you approve. Rounds
are numbered per target, so the first code review is *Code review 1* however
many plan reviews came before it.

The launch composer shows the round's whole shape before anything spends tokens:

| Choice | Options |
|---|---|
| **Which change?** | multi-repo items only: this repo's own diff and/or any of the item's PRs, in one round |
| **Depth** | code and drift rounds: `deep` (default; traces callers, invariants and existing tests) or `standard` |
| **Findings** | keep local (default) or also post to the PR — one review with line comments, never an approval; on a draft PR the summary goes as a comment, since GitHub refuses reviews on drafts |
| **Interaction** | ask when it starts (default), interactive, or autonomous |
| **Apply when done** | let a round that says "apply" start the fix round by itself |

**Interactive or autonomous is your call.** An interactive round asks its open
questions in one batch, each with a recommended answer. It then walks you
through its findings before writing anything: you keep, drop or regrade each
one, and plan issues come with lettered options. It asks before any trivial fix
or PR post. An autonomous round decides alone and reports at the end. The
executor phases start with the same question.

Code findings arrive as **diff comments** graded by what they ask of you, with a
coloured badge: 🔴 **Fix** (wrong or unsafe — fix before it ships), 🟠
**Decide** (works today, fails under a condition — make the call), 🔵 **Cover**
(a missing test, doc or case) and ⚪ **Tidy** (polish). You triage them like
your own. Every finding also carries a **confidence**
badge — `high` (verified in the code), `medium` (one link not traced) or `low`
(plausible, unverified) — with the evidence in its tooltip, so you know which
ones to believe and which to dig into first; applying a round tells the agent to
verify the low ones before acting. The verdict and plan findings go to **Agent
reviews** (`agent-review.md`).

- When a round finishes, a toast and a strip on the item say what it concluded
  and what it published.
- **↗ Post round N to PR** shares an existing round later, with no new review.
- A reviewer may fix only trivial mechanical issues, after asking, and never
  rewrites what it reviews.
- While a round runs, approval and the comment editor are locked. **End round**
  always unlocks them, so a crashed reviewer can't wedge an item; a dead
  executor gets **⚠ Relaunch agent**.
- An agent that stops on its provider's usage limit (*You've hit your 5-hour
  limit*) doesn't have to wait for the reset: **↻ Continue on another agent…**
  stops it and carries the same round on with OMP, Hermes or Claude Code,
  telling the new agent what was already done (`docs/workflows.md` → *Usage
  limits*).
- **■ Stop agent** stops any agent running on the item (executor, reviewer or
  explainer) and keeps the conversation, so **▶ Resume agent** carries on
  where it left off. While the agent is planning, implementing or reviewing,
  it also offers **Stop and move to…** — forward to the stage the round would
  have handed back to (plan review, code review) or back to any stage before
  it; **↩ Move to…** does the same in one step. Stop a workflow agent this
  way rather than with *Remove session*, which removes the session the item still
  records.

## Applying a round

Every round ends with `**Apply:** yes|no — reason` (are the findings worth a
revision round?) and `**Next:** <action> — reason`. clash shows the call on the
button: **↻ Apply plan review 2 → revise plan · recommended** (or *not needed*).
One click composes the note from the round's findings, records it as the next
change round and launches the agent. *Edit the note first…* opens the composer
pre-filled, for "apply 1a and 3b". Until a round is applied, the item header
says **not applied yet** and the stage's own Approve steps back.

## Explaining

**◫ Explain plan** reads `plan.md` and the code it will land in, and explains
what the implementation is *going* to do before it exists. **◫ Explain changes**
reads the diff and explains what the change *did*. Each run writes two forms:

- a written walk-through with mermaid diagrams;
- one hand-drawn page that shows what will be done and how it works: the goal in
  a sentence, the parts as plain-language boxes laid out in the order things
  happen, the main path numbered ①②③ with a step list, and what is new or
  changed marked on the map. It is rendered sandboxed with scripts off.

Some changes are better seen from another angle, so a level can carry up to two
extra **views** beside the map:

- **flow**: one request or job, step by step across the components;
- **state**: a lifecycle's states and transitions;
- **data**: the schema or payload before and after;
- **before-after**, **rollout** (what must land in which order) and
  **dependency**.

In an interactive round the explainer suggests the views it thinks would help,
and you pick. In an autonomous round it decides, and the tab's tooltip says why.
Asking for one in *Focus* ("draw the request flow") always gets it.

The tab opens on the drawing. **◫ Diagram / views / ☰ Write-up** switches form,
and **⤢** gives the drawing the whole tab. An explainer judges nothing, runs
alongside the item's other agents without blocking it, and can be told what to
focus on.

### Zooming into a part

An explanation is a tree, not one page: the overview lists its parts, and each
part can have a level of its own — what is inside it, then the mechanism, then
the annotated code (three levels at most). The strip above the document is a
breadcrumb back to the overview plus one chip per part:

- **▸** opens a part that is already explained;
- **⊕** explains it one level deeper (an agent round you pay for only when you
  click);
- **●** marks a part the explainer flagged critical, with the reason on hover;
- **⟳** marks a level drawn before the one above it was redrawn.

Clicking a box in the drawing, a chip, or **⊕ about this part** next to a
section of the write-up opens that part. A part nobody has explained yet opens
on a page of what is already known about it:

- its summary and why it matters;
- what it receives from and sends to its neighbours, each one a click away;
- the files it lives in, which open in your editor;
- a link to what the write-up says about it.

From that page, **⊕ Explain this part** goes one level deeper. You can type the
question you want answered first or pick one of the suggestions ("What could
break?", "Draw the flow through it"). While a part is being explained, the page
says so and links to the session. A dive goes into the session that drew the
overview when it is still open, because that session already has the code in
context.

**How much is written up front** is a choice per launch, defaulting to
*Settings → Workflows → Explanation detail* (`workflows.explain_detail`):

- **Critical parts** (`critical`): the overview plus the inside of what it flags
  critical. This is the default.
- **Overview only** (`overview`): the cheapest.
- **Every part** (`full`): costs the most.

### Explaining any PR

**◫ Explain a PR…** (on the PR dashboard)
explains anyone's pull request. Paste the URL, and clash finds your local
checkout of that repository, opens a review-only item for the PR and starts the
explanation. A code review of the same PR, or a verdict on it, is then one
click away.

## Comparing plan vs changes

**⇄ Compare plan vs changes** reads `plan.md` and the diff together, to answer
the question neither review can: did we build what we agreed to? Every
divergence has:

- a direction: **missing**, **extra** or **different**;
- a grade on consequence, not size: **intended**, **benign** or an **issue**.

A test or migration the plan promised and the change skipped is an issue. Issues
arrive as diff comments, so ↻ Apply or Request changes turns them into a fix
round. Drift resolved by amending the plan is reported instead, because a fix
round never rewrites `plan.md`: move the item back to plan review for that.
Launching it offers to refresh any explanation written for an older iteration
alongside it, pre-ticked; it runs in parallel, and the comparison doesn't wait
for it.

## Code review and PR verdicts

**⌕ Code review** has one reviewer, and you choose how the round ends:

- **Keep the findings local** — they land as diff comments on the item and in
  *Agent reviews*. Nothing leaves your machine.
- **Also post them to the PR** — one review of line comments. It never approves
  or requests changes.
- **Post a verdict on the PR** — the round reviews the PR like a human reviewer
  and posts **approve** or **request changes**, as one GitHub review with line
  comments on the code concerned and a summary. Offered once an open PR exists.

**Answer PR comments** is its own check: it replies in every open thread and
fixes what the comments ask for.

How hard the round looks is the depth: **standard** is one pass with every
finding verified; **deep** reviews in a loop, pass after pass, each hunting for
what the earlier ones missed, until a full pass finds nothing new. A verdict
always loops. Every round on an item with a PR also reads the PR's discussion,
so it doesn't re-raise what was settled there.

What a verdict round does:

- It reads everything already on the PR (review threads, comments, reviews and
  fix commits) and checks each claimed fix against the code. A thread marked
  resolved whose problem is still there becomes a finding credited to the
  reviewer who raised it, and decisions settled in the discussion are respected.
- It writes like a colleague would: short line comments on the line where the
  fix goes, a question when it is unsure, links to the code it means
  (permalinks, which GitHub shows as snippets) and to every ticket, PR or doc it
  mentions, never "LGTM", and a summary whose shape depends on the case (a
  one-line approval, a single fix, a list, a question for the author, a
  re-check after fixes).
- Every finding still ends with a small 🤖 footer giving its grade and
  confidence, a check refuses to post a comment without one, and the summary
  ends with a line saying it is an automated review.
- Before calling something a bug in how another service, repository or library
  behaves, it reads that side at the version the change uses (asking you which
  ones first in an interactive run).
- How hard it looks depends on the size of the change: a small PR gets a lighter
  model and no fan-out, a large one stronger reviewers on every pass.

On an item with several PRs, the composer's *Which change?* rows pick the PRs; a
verdict with none ticked posts on every open one, one verdict each. A PR's own
right-click menu offers *Post a verdict on <PR>…*, which opens the composer with
that PR ticked. Like every review composer, it also asks which agent runs the
round (Claude Code, OMP or Hermes) unless the agent setting fixes one. Verdict rounds
are numbered among themselves: *PR verdict 2* is the item's second verdict.

It needs a PR, not a plan, so review-only items get it too. GitHub doesn't let a
PR's author approve or request changes on it, and a draft takes no review, so in
those cases the verdict is posted as a comment that states it. The findings also
land as diff comments, so a change request can become a fix round.

The skill behind every code review, `clash-pr-review`, works outside workflows
too: ask Claude Code to "review PR <url>" (or run `/clash-pr-review 123`) on
any PR. On its own it posts a verdict unless you ask for comments only or for
nothing to be posted.

## Going back

**↩ Move to…** puts the item in any stage, with what each is for: the
stages behind the current one first, then every other one (forward, done,
abandoned, even a working stage, which starts no agent: the bar then offers
to relaunch one). Clicking a passed stage in the stepper moves it back there.
Only the stage moves: the plan, diff, comments, PR and rounds all stay, and
no agent runs. While an agent is working, it is stopped first (its
conversation kept), then the item goes to the stage you pick. A finished or
abandoned item also offers **↩ Reopen at diff review** and **🗑 Remove…**.

## Worktrees are cleaned up when an item is done

However an item reaches **done** (✓ Approve → done, ✓ Mark done, ↩ Move to…,
its PR merging, or an agent), clash removes the worktrees it made for it. Only
the ones that lose nothing go: clean (no uncommitted change), pushed (no
commit that exists on no remote), and used by no other open item and no
running session. The rest stay, and a toast says which and why. Branches
always stay, so a removed worktree can be re-created with `git worktree add`.
If an open item's worktree folder disappears anyway (deleted by hand), the
next action that needs it (*Request changes*, the Diff tab) says so and offers
to check a branch out there again — the one git last recorded there, a PR's
branch, or the item's own.
This happens once per item each time it reaches done; on the first launch
after updating, items already done have their leftover worktrees cleaned the
same way.

*Clean up worktrees…* in Settings → Tools does the same across the
whole workspace folder (`workflows.workspace_dir`; with none set it asks for
the folder that holds your repositories once, and saves it as the workspace,
like creating an item does). It lists every git worktree of every repository there — found
by asking git, so a worktree stored anywhere is found and a folder that only
looks like one is left alone — with its branch, size and verdict. The ones that
can go are pre-ticked; the others are shown with their reason and cannot be
ticked. Each is checked again at removal, so one that changed since the
preview is kept. The same from a terminal: `clash worktrees clean` (dry run),
`--yes` to remove, `--root <dir>` for another folder.
The **Resources** dialog's *Disk space* tab lists the same worktrees beside
build output, package caches and Docker leftovers
([gui.md](gui.md#resources-and-disk-space)).

## Removing an item

**🗑 Remove…** (on a finished or abandoned item, and *Delete…* in the sidebar
menu for any item) deletes the item for good: its directory and its whole
history. It first shows what else can go, each one a tick box: the item's
worktree (with how many uncommitted files it holds — they are lost), its
local branch (with how many commits exist only there), and its agent
sessions. The remote branch and the PRs are never touched.

To delete several at once, **☑** in the WORKFLOWS header (or *Select…* in a
row's menu, or ⌘-click / ⇧-click a row) turns on selection: click rows to tick
them, ⇧-click ticks a range, and the bar above the list picks **Done (n)**
(every done or abandoned item), **All** or **None**. **🗑 Delete n…** (also on
a selected row's right-click) asks once for all of them, with the cleanup
totals across their worktrees, branches and sessions. **✕** ends selecting.

## Pull requests

- **Create draft PR…** offers two ways to write the description: from the plan
  (free, instant) or by the agent from the real diff (spends tokens). A branch
  that was never pushed is pushed first.
- **✓ Mark PR ready** flips the draft once you have validated it. **✓ PR is
  ready → PR ready** records a PR already flipped on GitHub. **✓ Mark done**
  closes the item at either PR stage.
- **⇄ Answer PR threads** launches an agent that reads every review thread,
  fixes the trivial ones with commits, replies in each thread, and queues the
  rest as comments for you. The button shows how many threads are open (a thread
  is settled only when your reply is its last word, so findings clash itself
  posted count until they get a decision) and says *all answered* when nothing
  is.
- **PR skill** (*Settings → Connections → GitHub*, default
  `hivebrite-engineering:github-pr`, `none` disables, per-item override in ⚙
  Settings): agent-written PRs go through that skill, so they follow your org's
  titles, templates and ticket links.
- **Ticket links** in PR bodies and agent output: see
  [Ticket trackers and sharing](#ticket-trackers-and-sharing).
- **`workflows.forge`** (`auto` | `github` | `none`): `auto` detects GitHub from
  the origin remote (GitHub Enterprise included). `none` hides every PR feature.
- A command that needs a PR the item doesn't know asks for its URL, attaches it
  and retries. A review round can run locally instead.
- **PR health** rides on every PR chip and row, refreshed with the PR's state:
  ✓ / ✗ / ● for CI passing, failing (hover for the failing checks) or running,
  then *conflicts*, *behind base*, and *approved* or *changes requested*. A
  red build or a PR that conflicts with (or is behind) its base becomes the
  suggested next step: **✎ Request changes** with the note already written
  (`CI is failing on api#12: lint. Fix the build.`, `Rebase feat/x onto main
  and resolve the conflicts.`), for you to edit and send. The inbox lists
  items whose PR fails CI.

## Many pull requests

With more than three PRs, the item's header shows the primary PR and one
summary — `10 PRs · 2 merged · 7 open` — instead of a chip per PR. Click it
for the **Pull requests** tab, which every item with two PRs or more has:

- every PR in one list, grouped by wave when the item has waves, open ones
  first;
- per PR: its state, whether it is the primary, its place in a stack, its
  branch and base, threads waiting for an answer, and the error if the last
  refresh could not reach it;
- **↻ Refresh all** asks GitHub about every PR at once, and the list says
  when it was last checked;
- **Open N open PRs**, and **⋯** on each row for that PR's actions.

In a wide tab the groups sit side by side.

## Multi-repo work

**🔗 Link a PR…** attaches PRs from other repositories. They show as chips in the
item header and refresh with the primary. Only the primary PR moves the item's
status; an item with *only* linked PRs closes when all of them merge. Once an
item has several PRs, every PR action asks which ones (any subset, with an
all/none toggle):

| Action | Pre-ticked |
|---|---|
| **Open PRs (n)…** — the first in a split pane, the rest as browser tabs | all |
| **✓ Mark PR ready…** — drafts only; only the primary moves the item | the primary |
| **↗ Post round N to PR…** | the primary |
| **⌕ Code review** — one round over several diffs; a linked PR's findings are posted to that PR | this repo's own diff |
| **⇄ Answer PR threads…** | every PR with open threads |

Every PR chip also has a right-click menu with that PR's actions. The **⇄ PR
dashboard** (the **Board | Pull requests** switch at the top of the board) lists every PR of every item
across projects: a header counts what is open, the drafts, the threads
waiting on you and what merged; **Active** (items with a PR still open, the
default), **Needs you** (an open PR with unanswered threads or a decision
pending) and **All** filter it, as do the project chips and a search over
item, repo, number and branch. Each item is a section with one row per PR —
its state, repo#number, branch and the threads waiting on you; click a row
to open the PR, ⋯ (or right-click) for that PR's actions; merged and closed
PRs fold behind one line while anything is open.

The ⊞ **board** shows every item by stage, one lane per stage across the
full width (an empty lane shrinks to a labelled strip). Its header is the
**balance** — items on your move (a decision, a fix round to launch, an
agent gone, PR threads to answer — the inbox's rule; finished items never
count) against the agents working, and how long the oldest has waited —
then what is in PR and what is done, with project chips and a search. Each
card shows its stage and how long ago it moved, its project, wave progress,
PRs and open comments. On your move it carries the reason and an accent edge
that glows brighter the longer it waits; on the agents' move, a blue border
and the step its agent is on (*Running cargo test*); at rest, neither. Inside
a lane, what needs you comes first. Done shows the latest eight (*Show older* for the rest).

## PR stacks

With **PR stacking** on (*Settings → Workflows → PR stacking*,
`workflows.pr_stacking`, off by default, GitHub only; per-item override in ⚙
Settings), an item whose linked PRs build on each other on GitHub — each one's
base branch is another's head — is treated as a stack:

- chips list the PRs base → tip and show each layer (`2/3`);
- code reviews and *Answer PR threads* pre-tick the whole stack;
- the item's diff is taken against its parent PR's branch;
- review rounds are told the order (`Stack:` in the kickoff) and review each
  layer against its parent, checking the other layers before calling anything
  missing. In an interactive round the reviewer first asks whether to review the
  whole stack or which layers. Run on its own, `/clash-pr-review` finds the
  stack itself.

PRs that don't order into one chain (a fork, a loop, a missing middle layer)
show **⚠ stack unclear** with the reason and are treated as unstacked.

## Ticket trackers and sharing

Everything about ticket systems (Jira, Linear) and chat destinations (Slack,
Discord) is in this one section. The settings live in *Settings → Connections*, where each
tool also shows whether it works; the config keys are listed in
[config-file.md](config-file.md#settings).

### Trackers and ticket links

clash knows two ticket systems, **Jira** and **Linear**, and can use both at
once (handy mid-migration). Configure them in *Settings → Connections → Tickets*:

- **Jira**: the site (`yourorg.atlassian.net`). Keys link to `…/browse/KEY`.
- **Linear**: the workspace, as its slug (`acme`) or any `linear.app` URL. Keys
  link to `https://linear.app/acme/issue/KEY`.
- **Key prefixes** per tracker (`PS, OPS` for Jira, `ENG` for Linear). Jira and
  Linear keys look alike, so a key belongs to the tracker that lists its prefix.
  Any other key belongs to the **primary tracker** (`trackers.primary`, which
  falls back to the only configured tracker; `none` turns linking off).

Every agent clash launches is told the routing in its kickoff, so every ticket
key it writes in a plan, a review, an explanation or a PR is a link to the
right tracker. With no tracker set, the agent asks you for the host
(interactive rounds) or leaves the key unlinked and says so (autonomous ones).
External documents always keep their own URL. The rule agents follow is in
[workflows.md → Ticket trackers](workflows.md#ticket-trackers--every-kickoff).

### Sharing an item

**↗ Share…** composes one document from the item. You tick what goes in:

- summary;
- where it stands (the agent's latest hand-off note);
- plan;
- plan explained / changes explained (the explanations' write-ups);
- plan vs changes;
- change rounds;
- agent reviews;
- open comments;
- diff.

Six presets fill the boxes: *Summary*, *Status update*, *Explain it*, *Review
packet* (the default), *Hand-over* and *Full dossier*. Anything the agent hasn't
written yet is listed but disabled, with the reason.

With **Contents & links** on (every preset but the chat-sized ones):

- the document opens on a linked table of contents;
- every section ends with a **↑ Contents** link;
- the diff gets one heading per file;
- each open comment links to its file's diff.

The anchors follow GitHub's heading rule, so they work in the preview, in a
saved `.md` on GitHub and in the `.html` page.

### Destinations

The preview **is** the payload. It can go to:

- the clipboard;
- a `.md` file, or a self-contained `.html` page to send to someone without
  clash. The page opens offline by double-click. The document takes the whole
  window, with a contents rail that follows your reading, and every mermaid
  diagram has **Diagram** / **Source** tabs and follows the page's light or dark
  theme. With **Explanation drawings** set to a depth, it also carries the
  item's explanations and opens on an explorer: the drawing fills the screen,
  clicking a part zooms into it, and Esc zooms back out into its box. A reading
  panel beside it lists the parts and holds the write-up, and `←`/`→` step
  between parts. The drawings stay sandboxed. Saving the page asks for its
  colours first: the clash theme you're using (listed first), any other clash
  theme, or *Follow the reader's system* (light or dark, with a toggle). Both
  saves use the system save dialog, then offer **Reveal in Finder** and
  **Copy path**;
- Slack or Discord;
- a ticket as one comment: **Post to Jira…** and/or **Post to Linear…**, one
  button per tracker that is configured or primary. The key is pre-filled from
  the item's remembered ticket (⚙ Settings → Ticket) or detected in its title or
  branch.

### Who posts

How each tool is reached is one setting per tool, `via`
(`trackers.jira.via`, `trackers.linear.via`, `chat.slack.via`,
`chat.discord.via`), set in *Settings → Connections* and used by sharing and
keepers alike:

- **Through the agent** (the default): a session posts it through a skill
  you name (`trackers.jira.skill`, `trackers.linear.skill`,
  `chat.slack.skill`, `chat.discord.skill`), or else with whatever tooling
  that session has connected (a Jira, Linear or Slack MCP server, say).
- **By clash itself**: clash posts over HTTPS with the webhook
  (`chat.slack.webhook`, `chat.discord.webhook`), the Jira email and API
  token, or the Linear API key. Jira receives the document as wiki markup;
  Linear as markdown.

Neither route is a fallback for the other, and each button names its route.
Under the buttons the share dialog lists the connections they rest on, each
with its state and a button that opens its card.

### What an item may override

The connections are global: an item never carries a site, a token or who
posts. Three things are the item's own, in its ⚙ Settings tab:

- **PR skill**: empty follows *Connections → GitHub*; `none` uses plain `gh`
  for this item.
- **PR stacking**: empty follows *Settings → Workflows*.
- **Ticket**: the key ↗ Share posts to. Which tracker it belongs to follows
  its prefix, else the primary tracker — the row says which.

An overridden row shows the default and where it comes from, is marked
*Overridden for this item*, and has **Use the default**. Keepers, teams and
Insights have no connection overrides.

### Decision notifications

**Notify decisions** (`workflows.notify_webhook`: `off` (default), `slack` or
`discord`) announces every item an *agent* parks at a decision stage on the
configured webhook. Your own clicks never post.

## Agents, models and skills

- **Agent CLI**: workflow sessions run on Claude Code, OMP or Hermes.
  `workflows.agent` defaults to `ask` at every step and can be fixed per item.
  See [OMP sessions](sessions.md#omp-sessions) and
  [Hermes sessions](sessions.md#hermes-sessions).
- **Lead and subagents**: every workflow session runs on one pinned **lead
  model**. Under `workflows.delegation = subagents` (the default) the lead sizes the
  round first: small work stays with the lead, and large work is split across
  parallel subagents on a pinned **subagent model** — explorers, implementers
  in batches of disjoint files, or one reviewer per area, followed by
  verification. `solo` keeps everything in one session.
  [Details](workflows.md#lead-and-subagents).

  Each harness has its own pair, on its own Settings page (*Claude Code*,
  *OMP*, *Hermes*):
  - Claude Code: `workflows.lead_model` (default `claude-opus-5-5`) and
    `workflows.subagent_model` (default `claude-sonnet-5-5`), forced on every
    subagent except Claude Code's built-in Explore agent;
  - OMP: `workflows.omp_model` and `workflows.omp_subagent_model` (both empty by
    default, meaning omp's own choice), the subagent one pinned through a
    per-run omp config overlay that leaves your `config.yml` alone.

  The models are applied at launch and again every time the session is resumed
  (after a restart, an update or a reload).
- **Sized reviews**: code reviews (verdict rounds included) are sized by the change they
  read (`workflows.review_sizing`, default `auto`, Claude Code only): a small
  change (≤150 lines, ≤5 files, one PR) runs its lead on
  `workflows.small_review_model` (default `claude-sonnet-5-5`), a large one
  (≥800 lines or ≥25 files) its subagents on
  `workflows.large_review_subagent_model` (default `claude-opus-5-5`), and a
  resumed round keeps the models it launched with.
  [Details](workflows.md#sized-review-rounds).
- **Skills**: the agent side is five skills embedded in the binary:
  - `clash-workflow` — the executor: plans, implements, opens PRs, writes the
    hand-off;
  - `clash-plan-review` — the plan reviewer;
  - `clash-explain` — the explainer;
  - `clash-drift-review` — plan vs changes;
  - `clash-pr-review` — the code reviewer, for every outcome: local findings,
    PR comments, answered threads, or a verdict (also usable on its own).

  Startup installs missing skills and refreshes the ones you never edited. clash
  asks (*Keep my edits* / *Overwrite*) only when an upgrade would replace a
  skill you edited by hand; `general.skills_update` (*Settings → Workflows →
  Skills you edited*) pins the answer. Each agent CLI gets its own copy, written
  for its tools (Claude Code's `AskUserQuestion`, OMP's `ask`, Hermes's
  `clarify`, and so on). *View skills* in Settings → Tools lists every
  installed skill once — clash's own first, under *Managed by clash* — with a
  chip per agent CLI (**CC** / **OMP** / **HM**: ✓ current, ✎ edited by hand,
  ⚠ outdated, — not installed). Opening one shows its name and description
  (from the frontmatter), then the body; the **CC / OMP / HM** switch shows
  another agent CLI's copy, with the passages written only for it listed on
  top. [Details](workflows.md#skills-per-agent-cli).

## Storage

`~/.clash/workflows/<project>/<item>/` (or `workflows_dir`) holds:

- `meta.json` and `plan.md`, with `plan-history/` for its versions;
- `review.md` (your decisions) and `agent-review.md` (the reviewers' rounds);
- `annotations.json`;
- `explain-plan.*`, `explain-diff.*` and `drift.*`;
- `handoff.md`, `decisions.json`, `explainers.json` and `run.json`;
- `history/<NNN>/` round snapshots (the hand-off included).

The contract for what agents may write, and when, is
[workflows.md](workflows.md).
