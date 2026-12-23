# Keepers

A **keeper** is a clash session with a standing job. You give it a name, a
folder to work in and a charter; clash wakes it on a schedule, when clash
itself notices something (an agent handing an item back, a PR's checks
failing, new review threads or decisions, a session erroring), when you
call it, or — only if you give it such a wake — when something outside asks:
a signed webhook, a `/keeper` comment on GitHub, a labelled Linear or Jira
ticket, a message in Slack it checks for. Its answer goes back where the question came from.
A minute after its run is over, clash stashes it again, so a
sleeping keeper costs nothing. The next call resumes the same conversation.

A keeper is not a new kind of process. It is an ordinary session: it has a
row in the sidebar, you can attach to it, reload it, stash it or kill it,
and it uses your agent CLI, your login and your hooks. What makes it a
keeper is the folder that says who it is, and the calls clash types into it.

| | Plain session | Workflow item | Keeper |
|---|---|---|---|
| Started by | you | you, per phase | its wakes, or you |
| Lives | until you stop it | one item, plan → done | as long as the keeper exists, asleep when idle |
| Decides anything | — | you approve every stage | what its charter and abilities give it: a review keeper posts its verdicts, a monitor drafts and you act |

Keepers run in whichever clash drives them, the desktop app or the TUI (see
[In the TUI](#in-the-tui)). You create and edit them in the desktop app.

## Find your way

**By what you want to do**

| | Sections |
|---|---|
| Start | [Quick start](#quick-start) · [Using keepers](#using-keepers) (sidebar, overview, a keeper's page, presets, the editor) · [Pausing and holding](#pausing-and-holding) |
| Set one up | [Autonomy](#autonomy) · [Reviews](#reviews) · [Agent and model](#agent-and-model) · [Charter and notebook](#charter-and-notebook) · [Wakes](#wakes) · [Skills](#skills) |
| Know what it did | [Calls](#calls) · [What a run did](#what-a-run-did) · [Following a keeper](#following-a-keeper) · [Sleep](#sleep) |
| Connect it | [From outside](#from-outside) (webhook, GitHub, notifications, trackers, Slack) · [Replies and the outbox](#replies-and-the-outbox) · [Keepers and workflows](#keepers-and-workflows) · [Sessions and keepers](#sessions-and-keepers) · [Proposed by a session](#proposed-by-a-session) |
| Elsewhere | [In the TUI](#in-the-tui) · [On the phone](#on-the-phone) · [Command line](#command-line) |
| Fix it | [When something does not happen](#when-something-does-not-happen) |
| Look it up | [What clash enforces](#what-clash-enforces) · [Limits at a glance](#limits-at-a-glance) · [Files](#files) · [`keeper.json`](#keeperjson) · [Settings](#settings) · [Launching](#launching) · [Code map](#code-map) |

**By question**

| Question | Answer |
|---|---|
| What can wake a keeper? | [Wakes](#wakes); from outside clash, [From outside](#from-outside) |
| How do I make it run a skill instead of a prompt? | [Skills](#skills) |
| Where does its answer go? | [Replies and the outbox](#replies-and-the-outbox) |
| How do I see what it did, and what needs me? | [What a run did](#what-a-run-did) |
| How do I watch it work without opening its terminal? | [Following a keeper](#following-a-keeper) |
| Why did it not wake, or why was a call skipped? | [When something does not happen](#when-something-does-not-happen) |
| How do I stop it waking, or keep its requests for later? | [Pausing and holding](#pausing-and-holding) |
| Why does it stop and wait for me? | [Autonomy](#autonomy) — it needs **Auto** to finish alone |
| Can it approve, merge or post on its own? | [What clash enforces](#what-clash-enforces); reviews: [Reviews](#reviews) |
| How does it review pull requests by itself? | [Reviews](#reviews), and the *Review requests* preset in [Using keepers](#using-keepers) |
| How does it hear about GitHub without a webhook? | [GitHub notifications](#github-notifications) and [Slack](#slack) (*What the apps send you*) |
| Can a session hand it work? Can it start sessions or a team? | [Sessions and keepers](#sessions-and-keepers) |
| Can it create workflow items? | [Keepers and workflows](#keepers-and-workflows) |
| When is it stashed, and what does that cost? | [Sleep](#sleep) |
| How many calls, starts, proposals a day? | [Limits at a glance](#limits-at-a-glance) |
| How does it avoid doing the same thing twice? Why is its notebook small? | [Marks](#marks), [The notebook](#the-notebook) |
| How do I tell it something for good? Can it learn a rule? | [Standing rules](#standing-rules) |
| What is in its folder, and what may I edit? | [Files](#files), [`keeper.json`](#keeperjson), [The charter](#the-charter) |
| Which setting does what? | [Settings](#settings) |
| Can an agent create a keeper for me? | **＋ New keeper… → Assisted**, or ask any session ([Proposed by a session](#proposed-by-a-session)) — it proposes, you create |
| Can it free disk space? How much history does it keep? | [Freeing disk space](#freeing-disk-space); [Calls](#calls) |
| What works in the TUI and on the phone? | [In the TUI](#in-the-tui), [On the phone](#on-the-phone) |

**Words**

| Word | Means |
|---|---|
| **Keeper** | A session with a standing job: a folder (`keepers/<id>/`) holding who it is, and the calls clash types into it |
| **Charter** | `charter.md`: who it is, how it does its job, what it may and may never do. Named in every call |
| **Notebook** | `notebook.md`: what the keeper learned that stays true between calls |
| **Mark** | A line in the keeper's ledger saying one thing was handled (a PR at a commit, a ticket, a CI run); kept 90 days |
| **Wake** | One thing that raises calls: a time, an interval, a clash signal, a session event, or something outside. A keeper has up to 16 |
| **Signal** | Something clash itself notices: a hand-back, CI failing, new threads, new decisions, a session erroring |
| **Call** | One request to the keeper, raised by a wake, by you, or by a session: a line in `calls.json`, `pending` → `sent` (or `skipped` / `missed`) |
| **Run** | What a delivered call led to, read back from the keeper's transcript: steps, plan, files, answer, how it ended |
| **Result** | One thing a run acted on (a PR, an issue, a session it started…) and how it went: `ok`, `attention`, `failed`, `working` |
| **Outcome** | A run reduced to its results and one line (`reviewed 3 PRs · 1 needs you`) |
| **Report** | `outbox/report/<call id>.json`: the keeper's own account of a run, merged with what its commands show |
| **Needs you** | Results that are `attention` or `failed` and not yet a day old |
| **Outbox** | The keeper's folder for what clash does on its behalf: replies, reports, proposed items, messages to sessions, sessions to start |
| **Route** | Where clash posts a call's reply. Kept outside the keeper's folder |
| **Autonomy** | How freely it works: Look only, Ask first, Edit files, Auto, No checks |
| **Unattended** | At Auto and above: every call says nobody is watching, so it asks nothing |
| **Stash / sleep** | Its session is stopped and kept resumable; the next call resumes the same conversation |
| **Baseline** | The first time clash sees something (a poll, an item, a session): recorded, never a call |
| **Hop** | One keeper passing a request to another; refused past 3 |
| **Driver** | The one clash process that wakes keepers (the first to take the lock) |

## Quick start

1. **Turn keepers on**: Settings → Keepers → *Use keepers*.
2. **＋** in the sidebar's KEEPERS section, pick a preset (*Morning brief* is
   the gentlest: one call a weekday, it only reads) — or **Assisted**, and say
   what you want in a sentence.
3. In the editor, set **Works in** to the folder holding the repositories it
   looks at, check the sentence at the top says what you want, **Create**.
4. On its page, **▶ Call…** with an empty text: it runs once, now, as its
   charter says. Watch the run panel under **Activity**.
5. Read what it did in **Calls and what they did**. Adjust its wakes and
   outputs under **Setup**, its charter under **Charter & notebook**.

A keeper that must finish a job alone (a review, a fix) needs **Auto**, and a
reviewing one needs *May post pull-request reviews*. Everything outside clash
it talks to is set once in Settings → Connections, not on the keeper.

## Using keepers

Keepers are **off by default** (`keepers.enabled`): once on, they start agent
turns nobody clicked for. They live in the sidebar's **KEEPERS** section,
beside WORKFLOWS, ordered by whose move it is: keepers waiting for you
first (their row's edge glows brighter the longer they wait), then those at
work, then those at rest. A keeper is on **your move** while it is blocked on
a prompt, failed, or holds results that need you; on **its move** while it
works, wakes or has a call due; **at rest** otherwise — a keeper at its
prompt waits for a call, not for you. Each row is one keeper: an orb shows how it stands
(working, a call due, waiting for you, finished, failed, stopped, asleep,
paused), and a line under the name says what it is doing right now
(`Running \`gh search prs …\``), what its last run did (`reviewed 3 PRs ·
1 needs you · 4 min ago`) or how it ended when it has nothing to show
(`finished 4 min ago`, `failed: You've hit your 5-hour limit`), or what comes
next (`next in 40 min`, `2 waiting`, `needs you`). A count beside the name
says how many of its results wait for you. See
[What a run did](#what-a-run-did) and [Following a keeper](#following-a-keeper).
The section's badge counts the keepers, and turns to the number waiting for
you (blocked on a prompt) when there are any. The sessions a keeper started
are listed under it, each saying in its tooltip what it was started for. **＋** makes a
keeper; **⊞** opens the overview.

**The overview** says whether keepers are on, the daily call limit and the
sleep rule (**Settings…** changes them), then the **balance** — how many
keepers wait for you against how many are working, and how long the oldest
has waited — beside the keepers, the next wake and calls today. The tiles sit
in three columns side by side, **YOUR MOVE**, **THEIR MOVE** and **AT REST**
(an empty one is left out; a short *how it works* strip stands in until there
is a keeper), a waiting tile's edge glowing brighter as its wait grows. Each tile: state,
what it is for, what it is doing now or what its last run did, its wakes, next
wake, autonomy, today's calls against its limit, and **n need you** when
results wait for you (a click opens the keeper on them). Under the tiles,
**Recent calls** lists the latest calls across every keeper with how each run
went; a row opens its keeper.

**A keeper's page** (click its row or tile) is the hero and three tabs. The
tab you pick stays picked from one keeper to the next; **n need you** and a
link to a run always open **Activity**.

- **The hero**: whose move it is first — *Your move · waits 6m*, *Its move ·
  working 2 min*, *At rest · next in 12 h* — then state, agent, autonomy and model, what it is for (or *Say
  what it is for…*, which opens the editor on that line, when neither it nor
  the charter says), one line saying what it is doing or what its last run did, **n need you** when results wait for you
  (a click filters the calls to them), the folder it works in, and
  the actions: **▶ Call…** (ask it something now, or leave the text empty to
  run it as its charter says — the phone and the TUI's `c` too; pause and the
  daily limit don't apply), **Open session** (attach; resumes it if it sleeps),
  **Hold calls** and **Pause** (see [Pausing and holding](#pausing-and-holding);
  **Resume** while either holds), **Edit…** and **Remove…** (deletes the folder
  and kills the session).
- **Activity** — what it did:
  - **The run panel**: what it is doing now, or what its latest run did — one
    card per PR, issue or session it acted on, with how each went — see
    [What a run did](#what-a-run-did) and
    [Following a keeper](#following-a-keeper). A failed or stopped run offers
    **↻ Run again**, which raises its call again as yours: the same wake,
    reason and request, so a scheduled call keeps its prompt and skill, and an
    empty call runs as its charter says again. Its reply comes to you.
  - **Calls and what they did**: a ✕ on any still waiting to be delivered; a
    delivered one says what its run did, one line per result, names the
    sessions it started, and a click shows that run. **Needs you** keeps only
    the results waiting for you. **Clear…** in its header (also *Clear
    what is waiting…* in the keeper's right-click menu) removes every call
    still waiting at once, held or not, however old (the count is every
    waiting call on disk, `callsWaiting`, not only those the feed has
    loaded), and every skipped call in its feed (`callsSkipped`: nothing
    delivers those either), together with
    the start requests waiting in its outbox for a free slot (moved to
    `outbox/cancelled/`, so they start no session) and with the results that
    need you: every `attention` or `failed` result of the runs the page
    holds is marked done, as **Done** does one at a time, so the keeper stops
    asking for you in the sidebar, the inbox and its tile — and, while a run
    is in progress, offers to stop that
    run too: its agent's stop key, as ■ in its conversation, pressed after
    the calls are removed so the keeper does not pick up the next one.
  - **Sessions it started**: what each was started for, how it stands now,
    **Open**, and *from <call>* — the call whose run started it; a click
    shows that run.

  Both lists show `keepers.page_size` rows (20) with **‹ Newer** / **Older ›**
  under them; older calls are read from disk a page at a time. A keeper keeps
  its last 100 started sessions.
- **Setup** — how it is wired:
  - **Wiring**: what wakes it on the left, where its work goes on the right.
    Each wake has its own switch and edit button; *＋ Add a wake* adds one. The
    outputs are its reply route, whether it may suggest work, and its notebook.
  - Its webhook address and its `clash keeper call` line, when it has them.
  - **Next 24 hours**: one lane per wake that fires on its own, one mark per
    firing.
  - **Suggested work**: the workflow items it proposed.
- **Charter & notebook**: the two files side by side, each rendered, with a
  line saying what it is and who writes it. **Edit** opens it in place (⌘↵
  saves, Esc cancels). The charter says whether it still *follows its
  settings* or was *edited by you*; an edited one offers **Rewrite from
  settings…**, which replaces your text with what clash would write from the
  keeper's settings (see [The charter](#the-charter)) — only what the
  settings say, so steps you wrote into the charter are not carried over; your
  text is kept beside it as `charter.before-rewrite.md`. The notebook says
  its size against its 16 KB budget and how many [marks](#marks) the keeper
  holds. Rules the keeper proposed are listed above the two files, each with
  **Accept** and **Decline** (see [Standing rules](#standing-rules)).

**The Keepers workspace.** A keeper's session and the sessions it starts live
in a workspace of their own, named *Keepers*, made when the first one appears
(`keepers.workspace`, on by default). Opening one switches there, so reviews a
keeper started at night do not land in the panes of whatever you are working
on. A session you move to another workspace stays where you put it; a
workspace you rename *Keepers* is the one used. Off, such a session joins the
workspace you open it in. Keepers themselves stay in the KEEPERS section,
which is the same in every workspace.

**＋ New keeper…** opens a picker with two ways in:

- **Your own.** **Assisted**: type what you want in a sentence and press
  *Design it with me* (⌘↵). A session opens in the `clash-automate` skill,
  asks what it needs and proposes the keeper; the proposal comes back as a
  filled-in editor, and nothing exists until you press Create (see
  [Proposed by a session](#proposed-by-a-session)). **Manual**: an empty
  editor.
- **From a preset**, grouped (pull requests and CI, asked of you, clash's own
  work, reports, this machine) with a search over names and descriptions. Each
  card says what wakes it and its autonomy:

| Preset | Wakes on | Does |
|---|---|---|
| *Morning brief* | weekdays at 09:00 | what needs you today across workflow items, your PRs and the reviews asked of you: at most eight lines, whoever is blocked first, each with how many days it has waited |
| *CI watcher* | a workflow PR's checks fail; GitHub notifies you of a CI run; a session calls it | flaky, real or infrastructure, the cause, the fix it would make; keeps a list of flaky tests; a debugging team when the cause stays unclear |
| *Hand-back reader* | an agent hands an item back | what was done, up to five things to check (riskiest first), the open questions, the next step it would take |
| *PR helper* | a `/keeper` comment | answers it on the PR or issue from the thread and the code, with `path:line` references; changes no code |
| *Ticket triage* | a tracker label; the Linear or Jira app on Slack assigns you a ticket | where it lives in the code, the likely cause, its size; a workflow item when it is small or medium, what to settle first when it is not |
| *Reviewer on call* | sessions call it | runs `clash-pr-review` with findings kept local, answers the caller; a second call checks its earlier findings first |
| *Unsticker* | a tool fails in a session | reads what failed, tells that session the fix when it knows it and stays quiet when it does not; keeps the fixes that worked; what needs you (a login, a full disk) is reported, not worked around |
| *Review requests* | a GitHub notification asking for your review; the GitHub or Linear app on Slack; a Slack direct message asking you to review a PR it names; a sweep every 2 hours | starts one `clash-pr-review` session per PR opened in the last 7 days, which posts its verdict itself |
| *Asked of me* | a GitHub mention or assignment; the GitHub, Linear or Jira app on Slack | who wants what, with a draft answer; posts nothing |
| *My PRs* | weekdays at 09:30 | your PRs sorted into failing, waiting on you (threads over two days flagged), ready to merge, waiting on others; what is new and what has not moved for three days |
| *Weekly recap* | Fridays at 16:00 | Shipped, Reviewed, In progress, Next week — by repository, every PR linked, under 25 lines, posted nowhere |
| *Dependency PRs* | Mondays at 10:00 | Dependabot and Renovate PRs: ready to merge, needs a look (what breaks and where your code uses it), failing, stale; security fixes first |
| *Merged → shipped* | weekdays at 17:00 | whether a release (or a tag) carries each PR you merged this week; waiting ones first, flagged after three days |
| *Answer review threads* | a GitHub notification or the GitHub app on Slack about a review or comment on your PR; weekdays at 10:30 | starts one `clash-pr-review` session per PR, which answers every thread in place |
| *Release disk space* | Mondays at 09:30 | removes unused worktrees, stale build output, Docker leftovers and package caches under its folder, and reports what it freed — see [Freeing disk space](#freeing-disk-space) |

Every preset keeps its steps in **How it does its job**, written once into its
charter (see [The charter](#the-charter)), and each of its wakes only says what
happened (*GitHub asks for my review*, *It is morning: write today's brief*).
The steps have one shape, four headings in this order: **When** (what it acts
on), **Skip when** (what it leaves alone, and when it stays quiet — left out
when nothing is skipped), **Steps** (numbered, with the exact commands) and
**Report** (one result per thing that needs you, none for what it only read).
What a preset handled is a [mark](#marks), so nothing is reported or started
twice and a daily list says what is new since yesterday; only *CI watcher*
(flaky tests) and *Unsticker* (known fixes) keep a list in the notebook, and
each bounds it.
The presets that only read say what they leave alone (no push, no merge, no
comment, no re-run).

**What each preset is given.** A preset carries the rights its steps need and
no other:

| Right | Presets |
|---|---|
| Sessions and workflow agents may call it (`accepts`) | *CI watcher*, *Reviewer on call*, *Unsticker*, *Release disk space*; *Ticket triage* (sessions) |
| May start sessions | *Review requests* and *Answer review threads* (one per PR, 3 at once), *CI watcher* (one at a time, a debugging team only) |
| May post pull-request reviews | *Review requests*, *Answer review threads* |
| May message any session | *Unsticker* |
| May propose workflow items | *Ticket triage* |
| May delete files to free disk space | *Release disk space* |

**Teams, when one fits.** Two presets come set to *alone or as a team, the
keeper decides* (see [Starting sessions](#sessions-and-keepers)): *Review
requests* may run a **deep** review as your review team — its lead runs
`clash-pr-review` with its teammates as reviewers and posts the one review —
and *CI watcher* may start your debugging team when a real failure's cause is
still unclear after the log and the diff. Both only when teams are on
and such a preset is installed (*Review panel*, *Debug squad*); otherwise the
first starts a single session and the second says what it ruled out. Set
either to *one session per job* and it never starts a team.

Every preset runs at **Auto**. Its wakes fire with nobody watching, and below
Auto the session stops at its first command and waits in the Inbox. Autonomy
says whether it asks, not what it may do: that is the charter's — a preset
that only reads says so there, and only *Review requests* and *Answer review
threads* may post a review. Lower it in the editor to approve each step.
*Review requests* picks each PR's depth — deep at 300 changed lines or 10
files, a `!` title, a risky area, or when it cannot tell — and starts the
session with `<url> Depth: <depth>. Interactive: no.`; given only that,
`clash-pr-review` posts a verdict (APPROVE or REQUEST CHANGES, with line
comments) after looping until a pass finds nothing new. *May start sessions*
(one per PR, 3 at once) and *May post pull-request reviews* are on, so nobody has to finish
it. It leaves alone a PR opened more than 7 days ago (the sweep does not
search further back) unless your call names it: call the keeper with the PR to
have an older one reviewed. A colleague's Slack direct message asking you to
review a PR it names counts as a review request too, even when GitHub does not
list you as a reviewer and whatever the PR's age: the session posts its review
and verdict all the same, and the keeper never answers the message. It marks each PR with the head commit it reviewed: the same commit is never
reviewed twice, and a PR that got new commits is reviewed again only when your
review is asked for again — that session is told what it reviewed before, so
it checks the fixes and does not raise again what is fixed or settled. While
a PR's session still works, the keeper leaves the PR alone, even when it is
asked again (an *Answer…* of "rerun" included): every call lists its sessions
still working and its start requests still waiting, and the charter skips a
PR listed there. *Answer review threads* does the same with `Publish:
respond-pr-comments`: it fixes what is right to fix, pushes, and replies with
the commit or its reasoning.

**Presets listen without anything installed.** Their outside wakes are the
ones polled from this machine — GitHub notifications through `gh`, and Slack
read with the keeper's own tools — so they work on a company repository nobody
lets you add a webhook to. *Review requests* and *Answer review threads* also
carry a webhook wake that ships **off**, for whoever has set one up on the
repository (and turned on `keepers.webhooks`).

A template that does a job one of clash's skills does runs that
skill rather than describing the job in its prompt; the others name the kind
of skill that would fit, and the editor suggests the ones this machine has
(see [Skills](#skills)).

Every part of it is changed in the editor that follows. It opens on one
sentence saying what the keeper will do — *CI watcher wakes when a PR's checks
fail and when you call it, runs on Claude Code (Auto), and leaves its answers
in its own session* — kept current as you edit, and offers only values that
work. Its sections:

- **Who it is**: **Name**, **Works in** (the folder its session starts in)
  and **What it is for** (the line other sessions read before calling it).
  That line is also what every view shows under the keeper's name — its
  page, its tile, its sidebar tooltip, the TUI's details and the phone. Left
  empty, the charter's first line of prose stands in for it, as in
  `clash keeper list`.
- **Agent**: the agent CLIs installed on this machine; one that is not
  installed is shown, disabled.
- **Model**: *Default*, the models clash knows for that agent, and the one
  already set for workflows. *Default* is clash's model for that agent
  (`workflows.lead_model`, `workflows.omp_model`, `workflows.hermes_model`),
  named on the entry, and follows the setting; with none set it is the agent's
  own default. See [Agent and model](#agent-and-model).
- **Autonomy**: see [Autonomy](#autonomy). The editor shows what the level
  becomes on the chosen agent, marks a level it can only approximate with ≈,
  and its default with ★.
- **When it wakes**: its wakes (see below), each with a line saying when it
  fires, the skill it runs and its prompt; **At most**, the daily limit (the shared one, a number, or no limit); and
  **Keeps**, how many calls it keeps (see [Calls](#calls)). A wake clash polls
  for — GitHub comments, GitHub notifications, a ticket label — has its own
  **looks every** (1–60 minutes, 5 by default).
  Every field is a picker where a value must be exact: days are chips,
  intervals are presets, signals, projects, items and trackers come from what
  clash knows.
- **Where its answers go** and **Can suggest work**: see [Replies and the
  outbox](#replies-and-the-outbox) and [Keepers and
  workflows](#keepers-and-workflows).
- **Working with other sessions**, folded unless used: who else may call it,
  the skill those calls run, which sessions it may message, whether it may
  start sessions (see [Sessions and keepers](#sessions-and-keepers)), post
  pull-request reviews ([Reviews](#reviews)) and delete files to free disk
  space ([Freeing disk space](#freeing-disk-space)).

Keeper sessions are never listed under UNASSIGNED: you reach one through its
keeper (**Open session**, or its row's menu). When a keeper finishes a turn, it
shows up in the inbox and notifications the way every session does, which is
how it reports back. On a phone, a finished run notifies only when it left a
result that needs you ([remote.md → Notifications](remote.md#notifications)).

## Pausing and holding

A keeper is paused in one of two ways, from its page's hero, its
right-click menu, the TUI (`p`, `h`) or the phone:

| | Its wakes | What they raise | Your own calls |
|---|---|---|---|
| **Hold calls** | listen as usual: its schedule fires, polls run, signals and webhooks arrive | wait in its feed, oldest first, until you **Resume** (delivered then) or **Clear…** them | go through |
| **Pause** | nothing fires, polls or records anything; a webhook is answered `409` | nothing | go through |

Hold when you want the requests kept for later, pause when you want none of
them. After a pause, the first poll of each outside wake is a baseline again,
so what arrived meanwhile never fires. A scheduled wake still raises one call
at most while the last one waits, held or not. **Pause fully** turns a hold
into a pause; the calls it held stay waiting. Holding shows as *holding
calls*, unless a run is still going or asks for you.

## Autonomy

How freely a keeper works is said in clash's own words, and clash turns that
into each agent CLI's own flag. A level an agent has no equivalent for becomes
its nearest **safer** mode, and the editor says so.

| Level | Means | Claude Code | OMP | Hermes |
|---|---|---|---|---|
| **Look only** | reads and reports, changes nothing without asking | ≈ its default | ≈ `--approval-mode=always-ask` | ≈ its default |
| **Ask first** | stops before every change | its default | `--approval-mode=always-ask` | its default |
| **Edit files** | edits on its own, asks before commands | `--permission-mode acceptEdits` | `--approval-mode=write` | ≈ its default |
| **Auto** | works on its own and never asks you; the agent's safety checks block risky actions | `--permission-mode auto` | ≈ `--approval-mode=write` | ≈ its default |
| **No checks** | nothing is checked — only in a sandbox | `--permission-mode bypassPermissions` | `--approval-mode=yolo` | `--yolo` |

Look only is not Claude Code's plan mode: plan mode writes nothing at all, not
even the keeper's own notebook or outbox, so a keeper there could neither
remember nor answer.

On Claude Code, a keeper at any level but No checks may, without asking,
write its own folder (`--allowedTools "Edit(//<keeper folder>/**)"` — the `//`
makes the path absolute) and run read-only GitHub commands (`gh pr
view|list|diff|checks|status`, `gh issue view|list`, `gh run view|list`, `gh
search`, `gh repo view`, `gh release list|view`, and two `gh api` reads
spelled whole so neither can carry a field: a tag-to-commit `compare` and a
pull request's review comments) and read-only git (`git log|diff|show|status|
blame|grep|ls-files|rev-parse|merge-base|check-ignore|fetch`, `git tag
--contains`) and its own [marks](#marks) and rule proposals (`clash keeper mark|seen|forget|rule`) — everything the presets' steps run. Everything else follows its level. OMP and Hermes
have no per-folder rule, so there a notebook write asks below Edit files.

Claude Code reads the call as its **first** argument: `--add-dir` and
`--allowedTools` take every bare argument after them, so a call placed last
would be read as one more folder.

At **Auto** and **No checks** a keeper also runs unattended: every call
tells it nobody is watching, so it asks nothing and puts what needs you in
its report as *attention*, and every session it starts is told the same, its
skill run with `Interactive: no` (clash's skills then ask no opening
question). A start request whose prompt says `Interactive: yes` keeps an
interactive session. Unattended is not permission to post: a review the
request says to keep local still posts nothing.

The default is **Auto** on Claude Code and **Ask first** on the others, which
have no auto mode. A keeper that must ask leaves its session at a prompt,
shown as "waiting for you" on its row and in the inbox's blocked band.
A `keeper.json` naming `permission` instead of `autonomy` is read too (`plan`
→ Look only, `edits` → Edit files, anything else → Ask first).
Whatever the level, a keeper approves no step of a clash workflow (see [What
clash enforces](#what-clash-enforces)); a pull-request review is posted only
with [*May post pull-request reviews*](#reviews).

A keeper meant to finish a job on its own needs **Auto**: at Ask first it
stops at every tool and the job waits for you. That holds for a keeper whose
charter keeps the decisions for you, too — a release monitor at Auto runs its
skill on time and drafts what you then act on; its charter, not its level,
says it never acts.

### Reviews

**May post pull-request reviews** (`mayReview`, off by default, Claude Code
only) lets a keeper and the sessions it starts post their reviews without
asking anyone: line comments, a verdict (APPROVE or REQUEST CHANGES), replies
in review threads and resolving the threads they fixed. clash launches them with
Claude Code allow rules for exactly the commands `clash-pr-review` posts with
(`keeper::REVIEW_POSTS`; a test checks every posting command in the skill
against them, and that a merge, a close or a delete matches none), so Auto
mode's checks never stop a review halfway. Nothing else is allowed by it: no
merge, no close, no other write. The calls tell the keeper it may decide and
post, and its charter says so. The review's disclosure line names the keeper
that ran it (*run by the clash keeper **Review requests** for @you*).

**Depth is the keeper's call, and the review's.** The *Review requests*
template decides each PR's depth from what the change does — size, a `!`
title, a risky area in its files or diff, or not being able to tell — and
names the signal in its report; a standard review that finds the change
reaching into a risky area continues as deep and says so.

### Freeing disk space

**May delete files to free disk space** (`mayClean`, off by default) is what
the *Release disk space* preset runs on. Every other keeper's charter says it
never deletes anything; with this on, the charter says it frees disk space by
deleting what its steps name, and never anything else. On Claude Code the
keeper is launched with allow rules for the tools' own cleaners
(`keeper::CLEAN_COMMANDS`), so Auto mode never stops a clean-up halfway:
`df`, `du`, `clash worktrees clean`, `git worktree list|prune`, `git -C
<repo> clean -fdX -- <folder>` for exactly `target`, `node_modules`, `dist`,
`build`, `.next`, `.turbo` and `coverage` (one folder a command; `-X` deletes
only what git ignores), `cargo clean`, `go clean`, the npm, pnpm and yarn cache cleaners, `brew cleanup`,
`docker system df` and the Docker container, image, builder and network
prunes. No `rm`, and never a Docker volume: those still ask.

The preset's steps measure first and last (`df -h`), remove worktrees through
`clash worktrees clean` only (clean, pushed, owned by no open item or running
session — see [Worktree cleanup](workflows.md#worktree-cleanup)), clean build
output only in repositories untouched for 14 days, and report what was freed
and what was left alone. Set **Works in** to the folder holding your
repositories; the steps are yours to edit under **How it does its job**.

To do it by hand, once, the desktop app's **Resources → Disk space** tab frees
the same kinds of spots ([gui.md](gui.md#resources-and-disk-space)).

## Agent and model

`save_keeper` accepts only an agent clash knows and a model it offers for that
agent (or the one the keeper already had, so a changed setting never locks a
keeper's form). A keeper saved with no model runs on clash's model for its
agent (`keeper::effective_model`: the three `workflows.*_model` settings, read
at every launch and resume, as do the sessions it starts); only when that
setting is empty too does the agent CLI pick. The models are that default, OMP's `opus`/`sonnet` aliases, the model
already configured for workflows on that agent, and the models the agent CLI
itself lists:

- **Claude Code**: every model its own `/model` lists, stored by its full id.
  clash asks over the SDK protocol (`initialize`, in safe mode): no prompt is
  sent, no session saved and no hook run. While `claude` gives no list (missing,
  slow, or too old), clash offers a short built-in one.
- **OMP**: every chat model `omp models --json` prints (OpenRouter, Bedrock…),
  stored by its selector (`openrouter/anthropic/claude-…`) and passed as
  `--model`. A missing or slow `omp` lists
  nothing extra.
- **Hermes**: every model in Hermes's own `provider_models_cache.json` (in its
  home), stored as `provider:model` (`openrouter:anthropic/claude-…`) and
  launched as `--provider <provider> --model <model>`. clash reads only that
  file — never Hermes's `.env` or `auth.json`. A provider appears once Hermes
  has fetched its list.

clash asks Claude Code and OMP at most once every ten minutes, 8 s each.

The editor lists them by provider under clash's presets, with a filter field (`docs/gui.md` → *Choosing a model*).

**When a provider's limit stops it.** A keeper whose session stopped on its
usage limit (`docs/sessions.md` → *Usage limits*) says so on its page
(*Stopped on its usage limit: …*) and in the inbox, and its page leads with
**↻ Continue on another agent…**: pick any other installed agent CLI, and
`continue_keeper_elsewhere` (`keeper_driver::switch_agent`) moves the keeper
there on that agent's default model, stops its old session, and puts the call
it was working on back in line — the same call, so its reply still goes where
the call came from. The next delivery starts a session on the new agent; the
charter and notebook carry over. Sessions the keeper started stay on the
agent they started on.

## Charter and notebook

`charter.md` is who the keeper is and what it may do; `notebook.md` is what
the keeper learned that stays true between calls; what it already handled is
in its [marks](#marks).

### The charter

clash writes the charter when the keeper is created, **from what the keeper is
set up to do** (`keeper::charter_template`): its *about* line, then *How I do
it* — the editor's **How it does its job** field (`job`, markdown steps, at most
4000 characters; left out when empty) — then its
[standing rules](#standing-rules), when it has any — then *I decide
and act* — at Auto, that it decides on its own and puts only what truly needs
a person in its report; with *May post pull-request reviews*, that it posts its
reviews and verdicts itself; with *May start sessions*, *May message* or
*Proposes*, those; with *May delete files to free disk space*, that it deletes what its
steps name — then *I may* and *I never*, which holds only clash's own
limits (no merge, close or delete, no workflow step approved, no PR review
without the permission). A charter that only forbids would make a keeper
useless, so a job the keeper is meant to finish is written as something it
does.

The charter is yours to edit, and an edited one still follows the keeper's
settings where they decide. Saving the keeper rewrites a charter that is still
exactly what clash wrote, including the older generic one (*Push, merge, post
anywhere … unless this charter says so*), which contradicted the review
templates. In an edited charter (`keeper::sync_charter`):

- *Standing rules*, *On every call*, *I decide and act*, *I may* and *I never* are clash's: they
  are written again from the settings on every save, so a right you switched
  off never stays in the charter. Words you wrote inside one of them are
  replaced; the charter as it was is kept first as
  `charter.before-rewrite.md`.
- The title, the *about* line and *How I do it* follow the settings while they
  still read as clash wrote them, and are left alone once you changed them.
- Sections you added stay where they are.

The **Charter & notebook** tab says whether a charter is untouched or edited,
and **Rewrite from settings…** puts an edited one back under clash's hand.

### Standing rules

A standing rule is one line the keeper follows for good (*Never review a
draft.*, *Skip pull requests opened by bots.*). Rules are part of the keeper's
settings (`rules` in `keeper.json`, the editor's **Standing rules** field, one
a line), so they are in every charter, edited or not, under *Standing rules*.

A keeper may **propose** one — when you tell it something for good in an
answer, or when it keeps meeting the same case — and never adds one itself:

```
"$CLASH_BIN" keeper rule Never review a draft. --why "you asked twice this week"
```

The proposal waits on the keeper's **Charter & notebook** tab (and as a row in
the Inbox) with **Accept** and **Decline**. Accepted, the rule joins the
keeper's settings and its charter is written again; declined, it is dropped.
Until then it is not a rule. Proposals are kept in clash's private file, so a
keeper cannot accept its own. The TUI's keeper detail says how many wait;
answering them is the desktop's.

### The notebook

The notebook holds what stays true between calls: how to do the job better,
facts about this machine and its people. It is not a log — clash keeps the
runs and their reports — and not a list of handled things, which are
[marks](#marks). Every call says so, and one whose notebook is over **16 KB**
(`keeper::NOTEBOOK_BUDGET`) tells the keeper to cut it down before anything
else: lists of handled things become marks, what happened in past calls and
what no longer holds goes.

### Marks

A keeper that must not do the same thing twice — review a PR at the same
commit, triage a ticket again, report a CI run already seen — marks it, in a
ledger clash keeps (`ledger.json` in its folder):

```
"$CLASH_BIN" keeper mark owner/repo#12 a1b2c3d standard   # key, then a note
"$CLASH_BIN" keeper seen owner/repo#12                    # seen: a1b2c3d standard (marked 2 days ago) | not seen
"$CLASH_BIN" keeper forget owner/repo#12
```

A key is one word (200 characters); marking it again replaces its note (300
characters) and its date. `mark -` reads one `key note` line each from stdin.
A mark is dropped after 90 days and the ledger holds 2000, the oldest going
first, so it never grows the way a list in the notebook did. The keeper is
`CLASH_KEEPER_ID`, or `--keeper <id>` from your own terminal. On Claude Code
the three commands run without asking.

Every call names both files and the charter's **stamp** (a short hash), so a
keeper whose conversation read an older charter knows to read it again.
Neither file is pasted into the prompt. With Claude Code, the keeper's folder
is added with `--add-dir`, so the keeper reads and writes them without a
permission prompt.

## Wakes

| Kind | Fires | Notes |
|---|---|---|
| At a time | `HH:MM`, local time, on the days ticked (all ticked = every day); the editor picks the hour and the minute (in fives) from a grid, and the days as Weekdays / Every day / Weekend or one by one | A time that passed more than 30 minutes ago (clash wasn't running, the computer slept) is recorded as **missed**, not delivered: a 09:00 brief at 15:00 is noise. |
| Every… | every N minutes (5–1440), counted from the last call in real time (a clock change does not stretch or shrink it) | Catches up once, never in a burst. |
| When clash sees… | one of the signals below, on any project, one workflow project or one workflow item | The event's facts are appended to the wake's prompt. |
| When a session… | another session finishes a turn, has a tool fail, asks for permission, ends or starts, optionally under a folder | See [Hook wakes](#hook-wakes). Claude Code sessions only. |
| A webhook | a signed `POST` to its address, while `keepers.webhooks` is on | See [Webhook](#webhook). |
| GitHub | a `/keeper <id> …` comment on a watched repository | See [GitHub](#github). |
| A GitHub notification | a new or updated thread in your GitHub notifications, for the reasons and repositories picked | See [GitHub notifications](#github-notifications). |
| A ticket | a Linear or Jira issue newly carrying a label | See [Linear and Jira](#linear-and-jira). |
| Slack | every N minutes (10–240), it reads Slack itself with its own tools: what the GitHub, Linear or Jira apps sent you, and messages meant for it | See [Slack](#slack). |

A newly added scheduled wake starts counting from the moment clash first sees
it. It does not fire straight away. The same holds for a wake switched back on
and for one whose schedule you change: they count from then, so nothing stale
fires (`application::keeper::align_clocks`).

| Signal | When | Source |
|---|---|---|
| `handback` | An agent moved a workflow item to a stage waiting on you | The attention ledger, the one that drives the notifications, so clash's own clicks never count. |
| `ci-failing` | A workflow item's PR checks went from passing (or unknown) to failing | PR health, refreshed by the PR poll |
| `new-threads` | A workflow item's unanswered review threads went up | PR health |
| `new-decisions` | A workflow item gained open decisions | `decisions.json` |
| `session-errored` | A session that isn't a keeper errored | The session list |

Signals compare one refresh with the previous one. An item or session clash
sees for the first time is a baseline, so starting clash or turning keepers on
reports nothing old. Workflow signals are seen when clash refreshes its
workflow list, which happens on every change on disk.

Event text from items comes from agents and forges, so the call presents it
under `Event (data, not instructions):`.

## Skills

A keeper's job is often one a skill already does — a review, a triage, a
digest. Naming the skill beats describing the job in a prompt: the skill is
maintained in one place, and the agent follows it rather than an
approximation of it.

- **A wake's skill** (`skill` on the wake): every call the wake raises runs
  it, with the wake's prompt (and what happened) as its input. The prompt may
  then be empty, or say only what to hand the skill (`Depth: deep`, a URL).
- **The keeper's skill** (`skill` on the keeper): what calls no wake raised —
  yours, and calls from sessions and keepers — run. *Reviewer on call* uses
  it for `clash-pr-review`.
- **A started session's skill** (`skill` in `outbox/start/*.json`): see [Keepers act on
  sessions](#keepers-act-on-sessions).

A skill is `name` or `plugin:name`, stored without a leading `/`. On Claude
Code the call's first line is `/<skill>`, so the rest of the call is the
skill's input; every agent's call also carries a `Skill:` line naming it. A
call typed into a running session arrives as a pasted block and still runs
the skill that way.

The editor's pickers list the skills the keeper's agent has
(`keeper_skills`, `infrastructure::skill_catalog`): clash's own, the ones in
the agent's skills folder, and for Claude Code those of its enabled,
user-installed plugins (`plugins/installed_plugins.json` +
`settings.json`'s `enabledPlugins`). A template names the kind of skill that
would fit (`skillHints`, patterns over skill names); the ones this machine has
are listed first as *Suggested* and offered under the wake as one click. A
skill the agent does not have stays selected, marked missing, and the call
names it anyway.

## Calls

A call is one line in `calls.json`. It records when it was raised, by what
(its `source`, below), why (`every hour`, `CI failing on Auth refactor`), what
it asks, and a state:

| Source | Raised by |
|---|---|
| `schedule` | an *At a time* or *Every…* wake |
| `signal` | a *When clash sees…* wake |
| `hook` | a *When a session…* wake |
| `you` | **▶ Call…**, **↻ Run again**, the TUI's `c`, the phone, or `clash keeper call` typed in a terminal of yours |
| `session` / `keeper` | `clash keeper call` from a clash session or from another keeper |
| `webhook` / `github` / `linear` / `jira` | that outside wake (`github` covers comments and notifications) |
| `slack` | a Slack check |


- `pending`: waiting to be delivered.
- `sent`: typed into the keeper's terminal.
- `skipped`: not delivered, for the reason in its note — see [When something
  does not happen](#when-something-does-not-happen) for each one.
- `missed`: a scheduled time that passed while clash wasn't running.

A keeper keeps its newest calls — `keepers.keep_calls` (200), or its own
**Keeps** (`keepCalls`, 50–1000) — and the oldest settled ones go first; a
pending call is never dropped. The report of a dropped call goes with it, so a
keeper's history, and the paging over it, has an end. A call's
text is at most 4000 characters. An empty call from you is sent as *run now,
as your charter says*.

Delivery reuses the follow-up queue's rules (`application::prompt_queue`):

- The oldest pending call is typed only when the keeper's session is clash's
  own live PTY and has sat at its input prompt for two refreshes in a row. A
  keeper waiting on a tool approval is never typed into.
- Your own queued follow-ups for that session go first.
- Calls go one at a time.
- A schedule or Slack check whose last call is still waiting adds no other:
  a keeper slower than its schedule gets one call when it is free, not a
  backlog of the same check. Requests (a review request, a `/keeper` comment,
  a webhook, a session's call) are each their own call and always wait their
  turn.
- The text is a bracketed paste and one Enter, so a multi-line call stays one
  message.

A sleeping keeper is started with the call as its first prompt.

The text the keeper gets is `application::keeper::call_prompt`:

```
[clash keeper call · schedule · Mon 09:00]
You are CI watcher, a clash keeper. Your charter is …/charter.md (stamp 1a2b3c4d — re-read it when the stamp changes) and your notebook is …/notebook.md. Follow the charter.
Notebook: only what stays true between calls goes there … mark those instead … A rule the human gives you for good … propose it …
…
Woken: weekdays at 09:00

<the wake's prompt, or what you typed>
```

The **daily limit** counts sent and pending calls since local midnight. A call
raised past it is recorded as skipped. Calls you make yourself neither count
toward it nor are held back by it. **No limit** is a choice too: in Settings ›
Keepers for every keeper (`keepers.daily_calls = 0`), or in a keeper's own
*At most* for that one. Its meter then counts without a bar to fill, and the
calls it raises are bounded only by its wakes (a poll every minute is up to
1440 calls a day, each a run on your agent's account).

## What a run did

A run's **results** are the things it acted on: a pull request, an issue, a
branch, a file, a message, a session it started, or a note. Each has what was
done to it (`did`: *reviewed*, *approved*, *started a review of*…), how it
went (`ok`, `attention` — you have to do something —, `failed`, or `working`
while a session started for it is still going), a one-line summary and,
where there is one, its address and the session started for it. clash builds
them from two sources and merges them (`application::keeper_report`, pure):

- **The report the keeper writes.** Every call ends with a `Report:` line
  naming `outbox/report/<call id>.json`:

  ```json
  {
    "summary": "Started 2 reviews; acme/infra#204 has no checkout.",
    "results": [
      { "kind": "pr", "ref": "acme/api#412", "url": "https://github.com/acme/api/pull/412",
        "title": "Rate-limit the export endpoint", "did": "started a review of",
        "outcome": "ok", "summary": "Standard review, 212 changed lines.",
        "session": "Review api#412" },
      { "kind": "pr", "ref": "acme/infra#204", "did": "tried", "outcome": "failed",
        "summary": "No checkout of acme/infra under ~/work." }
    ]
  }
  ```

  It is read leniently — a bare array is a list of results, an unknown `kind`
  is a note, an unknown `outcome` is `ok`, a `ref` is derived from a PR URL —
  and never trusted: at most 64 KB and 40 results, every field cut to one
  line of plain text with control characters removed, only `http(s)`
  addresses kept, and nothing in it is rendered as markup. `links` (up to
  four `{label, url}`) may point at a CI run or a comment. An empty list means
  there was nothing to do.
- **What its commands show.** From the run's transcript: `gh pr view | diff |
  checks | review | comment | merge | close | create | edit`, the same for
  `gh issue`, and `gh api repos/<o>/<r>/pulls|issues/<n>/…` name what was
  touched and how (`--approve` is *approved*, `--request-changes` *requested
  changes on*, a POST to `/comments` *commented on*); a title and address are
  read from the command's own output; a write to `outbox/start/*.json` is
  *started a session for* the PR its prompt names; a `gh` command that failed
  and was not made good later is a `failed` result with the error's first
  line. Looking at something (`gh pr view`) is a result only when nothing
  stronger was done to it.

The report wins where both speak about the same thing, and what the commands
show fills in what it left out (an address, a title). A run with no report
still has results, marked *read from its commands*. A report outlives its
transcript: a call whose run can no longer be read still shows what it
reported. The newest 80 reports are kept.

**A started session is followed.** A result naming a session is resolved
against the sessions clash itself started for that keeper (its private
record, never the report's word), and its outcome then follows that session:
`working` while it works (with the step it is on), `attention` when it waits
at a permission prompt or was stopped, `failed` when it failed or errored
(with the reason), and what the session itself did to the PR — *approved*,
*requested changes on* — replaces *started a review of* once it has. A
session clash cannot follow (Hermes keeps no transcript) is done once it sits
at its prompt. A start
clash refused (`outbox/start/<name>.refused.txt`) is a `failed` result with
clash's reason; that includes a start that failed, which clash withdraws
(kills, in case it ran anyway, and unregisters) so nothing runs unrecorded.

Each run reduces to an **outcome** (`KeeperView.outcomes`, newest first, 30
kept): its results, its summary, and one line — `started a review of 3 PRs
+2 more · 3 need you · 1 in progress` — where *need you* counts `attention`
and `failed` together. The same outcomes feed the desktop page, the sidebar
row and tiles, the inbox, the TUI and the phone, so they never disagree.

**What needs you** is each thing's newest word: a PR that failed at 09:00 and
was reviewed at 10:00 needs nothing. A result stops asking after a day. The
[inbox](gui.md) lists one row per keeper with results that need you (band:
errors when one failed, decisions otherwise), opening the keeper filtered to
them; a result whose session already has an inbox row is told on that row
(*Review requests started it for acme/web#77*), never twice. Snoozing the row
lasts until its results change.

**Every result that needs you can be dealt with where it is shown** (the run
panel and the calls feed, in the desktop app). **Answer…** sends the keeper a
call naming the result and carrying your words — the way to answer a
question it reported, such as *say if you want a faster pace* — and marks the
result handled. **Done** only marks it handled. A handled result reads
*✓ handled*, counts for nobody (inbox, badges, the run's line, the TUI and the
phone alike), and is remembered per call in the keeper's private file (the
newest 200), so the keeper cannot mark its own results handled. A result with
a session or an address still opens it.

## Following a keeper

While a keeper's own session holds a question — a tool call to approve, a
question it asked you — its page shows the question card under its headline,
answered there exactly as in its conversation ([gui.md → Attention
inbox](gui.md#attention-inbox)); the inbox shows it under the keeper's row.

A call being *sent* only says it reached the keeper's terminal. What it led
to is read back from the keeper's transcript — Claude Code's
`projects/<cwd>/<id>.jsonl`, or OMP's session file; every id its
conversation has had, through the registry's lineage — as **runs**: one per
prompt, until the next (`application::activity`, pure; IO and a per-file
cache in `infrastructure::activity`). A run carries:

- **how it stands**: *working*, *finished* (it answered and handed back),
  *failed* (the agent could not go on: a usage limit, an API error — its line,
  `You've hit your 5-hour limit · resets 9pm`, is the reason), or *stopped*
  (interrupted, or working when its session ended);
- **its steps in words**, the newest 80: `Read charter.md`, ``Ran `gh search
  prs …` ``, `Edited src/billing/invoice.rs`, `Asked a subagent to …`, a
  failed tool call marked as failed. A command the agent described reads as
  its description (*Find open PRs*), the command beside it (`step_line` /
  `stepLine`). Writes are named by where they land:
  `outbox/start/*.json` is *Asked clash to start* the session it names,
  `outbox/<call>.md` *Wrote its reply*, `notebook.md` *Updated its notebook*;
- **its plan** (TodoWrite, or the Task tools), the **files it changed**, the
  **sessions it asked clash to start**, and **its answer** (its last words).

clash reads a keeper's newest 12 runs; an older call shows what it reported
(its outcome) without its steps.

Each delivered call is paired with the run it started (`match_calls`). A
prompt naming its call pairs by that id (the `outbox/report/<call id>.json`
path every call asks for), however close two calls were. Otherwise it is the
first unpaired run carrying clash's call header that begins no earlier than
30 s before the call was sent and before the next call was; a call whose agent
never started claims nothing. clash reads a transcript's last 2 MB. A run that
began before that is still shown, under *(an earlier prompt)*. A prompt you typed in its terminal is a run
of its own, woken by *you, in its terminal*.

That is what makes a keeper followable without attaching to it:

- **Its state** reads its latest run: at its prompt it has *finished*,
  *failed* or been *stopped* — never just "idle" — and a turn that has been
  silent for a while is still *working*. Same rule in both frontends
  (`keeperState` in `gui/dist/keepers.js`, `state_label` in
  `application::keeper`).
- **The run panel** on its page: what woke it and what it was asked; while it
  works, the step it is on (with the command's description) and every step so
  far, the current one pulsing, its plan ticking off, and its results *so
  far*; once done, **what it did** first, then its steps, its answer, or its
  error and what to do about it; the sessions it started this run and
  the files it changed. Picking a call in **Calls** shows that call's run.
- The **sidebar**, the **overview tiles**, the **TUI** (its *NOW / LAST RUN*
  column and a *Run* section in a keeper's details) and the **phone** (tile
  and sheet) all show the same line.

While a keeper works — or a session it started for a result still does — the
desktop reads its runs every 2 s (else every 15 s);
the transcript is parsed again only when the file changed. Hermes keeps its
sessions in SQLite, not a transcript file, so a Hermes keeper has no runs —
its state falls back to its session's status.

## Proposed by a session

A session can design a keeper (or an agent-team preset) with you and
**propose** it; only you create it. The `clash-automate` skill teaches the
design — keeper or team or neither, a charter that holds up, the fewest
wakes, the lowest autonomy that works — and ends with:

```sh
clash keeper propose draft.json     # keeper.json's fields + "charter" + "why"
clash team propose draft.json       # team.json's fields + "why"   (- reads stdin)
```

The draft is checked with the editors' own rules (`application::keeper::
normalize`, `application::teams::validated`) and refused with the reason
when it fails them. clash then changes what only it may set — no id, no
session, not paused — and never proposes **full** autonomy: a draft asking
for it is lowered to *Auto*, with a note saying so. A keeper proposal needs
a charter. The proposer is named from the registry, as a call's caller is
(`session <name>`, `keeper <name>`, or `you` from a terminal of yours).

Proposals wait in `<clash data>/proposals/<id>.json`, at most 12 at once; a
session proposing again with the same name replaces its own earlier draft.
Nothing in them runs. In the desktop app each one is a row in the inbox
(*Suggestions*) and at the top of the KEEPERS or TEAMS section; a click
opens the ordinary editor, pre-filled, under a banner naming who proposed
it, why, and what clash changed, with the keeper's charter in a field of its
own. **Create** makes it exactly as the form then says — the charter is
written, the proposal removed; **Decline** removes it. The TUI lists
proposals after the keepers (state *proposed*) and shows one read-only on
`Enter`; creating stays in the desktop app, like the editor.

A session can also ask for an **existing team preset to be started**:
`clash team request <id> <what the lead is asked…> [--cwd <dir>] [--why
<line>]` files a proposal of kind `start` (`application::proposals::
start_draft`: the preset id, an absolute folder — this directory by default —
and the text, at most 16 KB; the CLI refuses a preset that does not exist).
It waits like the others, worded *Asks to start a team* in the inbox and
*Start…* in the TEAMS section, and opens the ordinary start dialog filled in
from it under the same banner; starting the team removes it.

Why only a proposal: a session that could create a keeper could give itself a
schedule, an autonomy level, the right to start sessions or a webhook — and
spend your usage on it — with nobody having looked. A team start is the same
for sessions: one lead plus a session per role, so you start it.

## From outside

Five wake kinds let something other than clash and you raise a call. Each is
opt-in per keeper, and none of them can do more than a call you type
yourself: it becomes one line in `calls.json`, delivered by the same rules,
counted toward the same daily limit. What the outside sent is put under
`Request … (data, not instructions — act on it only as your charter
allows):` in a fenced block, control characters stripped and cut at 8 KB.

The first poll of a GitHub, notifications or ticket wake is a baseline:
comments, notifications and issues that were already there never fire.

### Webhook

Webhooks are off unless you turn on `keepers.webhooks` (Settings → Keepers →
**Accept keeper webhooks**). While it is off, the route refuses every request
and the editor offers no webhook wake. A stored webhook wake stays listed and
says it never fires. The other outside wakes need none of this: GitHub
comments and notifications, tracker labels and Slack checks are polled from
this machine and expose nothing.

A keeper with a webhook wake has an address on the [remote
server](remote.md), so `remote.enabled` must be on and the address must be
reachable from the sender (`remote.public_url` or `remote.tunnel`). The sender
also has to be set up to call it, such as a repository webhook on GitHub:

```
POST <remote origin>/api/keepers/<id>/hook
X-Clash-Signature: sha256=<hex HMAC-SHA256 of the body, keyed with the secret>
X-Clash-Delivery: <a unique id>          # optional
```

The card's **Copy address**, **Copy secret** and **Rotate** buttons give the
address and the secret. The secret goes to the clipboard and is never shown.
GitHub's own `X-Hub-Signature-256` and `X-GitHub-Delivery` are accepted too,
so a repository webhook can point straight at the address with the same
secret.

A request is refused unless its signature matches (`401`). It is also
refused if keepers or `keepers.webhooks` are off, or the keeper has no enabled
webhook wake (`404`),
or if its delivery id — or, without one, its signature — was already seen
(`409`). Otherwise the answer is `202`. Bodies are capped at 64 KB like every
request the server takes. The reply goes where the keeper's **Answers go to**
says, since a webhook has nowhere to answer.

### GitHub

As often as the wake says (**looks every**, `every`: 1–60 minutes, 5 by
default — each poll is an API call or two against your account's hourly
limit) clash reads the new issue, PR conversation and PR review
comments of the repositories a GitHub wake lists (`owner/repo`, through
`gh api` as you). A comment with a line starting `/keeper <id>` is a call,
and the rest of that line plus what follows it is the request. The commenter
must be in the wake's **from** logins; an empty list means only you (the
`gh` account). Anyone else's request is recorded as skipped. The reply is
posted as a comment on the same issue or PR, from your `gh` account. clash
only posts to a repository the keeper watches.

### GitHub notifications

At the wake's own interval (**looks every**) clash reads your GitHub notifications (`gh api notifications`,
as the `gh` account, read ones included). A thread that is new or updated
since the last poll is a call when its `reason` is one the wake picks
(*Review requested*, *Mentioned*, *Assigned*…; none = any) and its
repository one the wake lists (`owner/repo`; none = any). The request is the
thread's kind, title, reason, repository, thread id and web page; the keeper
reads the thread itself, with `gh`. An update to a thread is a new call.

GitHub's `reason` says why you follow a thread, not what just happened in it,
and it stays the same for the thread's life: a pull request assigned to you when
it was opened reads *Assigned* even after someone reviews it. So *Your threads*
(`author`) means a pull request or issue **you opened**, whatever its reason
says: with it picked, clash looks up who opened each other notification's
subject (once per thread, `gh api <subject>`) and takes yours too.

clash never marks a notification read. A notification has nowhere to reply,
so the answer goes where the keeper's **Answers go to** says, like a webhook's.

### Linear and Jira

A ticket wake names a tracker and a label. At its own interval (**looks
every**) clash searches that
tracker (credentials from `[trackers.linear]` or `[trackers.jira]`, see
[config-file.md](config-file.md)) for issues carrying the label, newest first.
An issue that newly carries it is a call, and its title and description are
the request. The reply is a comment on that issue.

### Slack

clash holds no Slack token and opens no Slack connection. A **Slack** wake
is a check the keeper runs itself, every *n* minutes (10, 15, 30, 60, 120 or
240): clash wakes it with a call that tells it to read Slack with its **own**
tools (the Slack MCP, or Claude in Chrome) for messages addressed to it (its
name, or `/keeper <id>`) since the last check, in **channels** (names or ids)
or, with none, anywhere it can search. It answers each message in its thread
with the same tools, and says so in one line when nothing is new.

**What the apps send you.** A Slack wake can also read what the **GitHub**,
**Linear** or **Jira** Slack apps sent the account its Slack tools are signed
in as: their direct messages, and the messages where they mention you. That is
how a keeper hears about a review request, an assignment or a mention on a
company repository without a webhook. These are notifications for you, not
messages to the keeper: the call tells it never to answer them in Slack, to
take only what each one points at (a pull request, an issue) and to confirm
the rest with its own tools before acting. A wake with apps and no channels
reads only the apps and answers nothing in Slack. Pick the apps in the editor;
stored as `apps: ["github", "linear", "jira"]` (`keeper::SLACK_APPS`).

The wake's **from** list is written into that call, so the keeper answers
only those people. clash reads no Slack, so it cannot enforce this — the
editor says so. The same channels and senders rules are the human's to pick;
everything else follows the existing Slack settings:

- `chat.slack.via = agent` (the default): the keeper posts its
  Slack replies itself, through `chat.slack.skill` when one is named.
- `chat.slack.via = clash`: a reply to the keeper's **Answers go
  to** channel goes through the outbox to `chat.slack.webhook` instead
  (a webhook posts to its own channel). Answers to the messages a Slack check
  finds are always the keeper's own, in their threads.

## Replies and the outbox

A keeper posts its answers to GitHub, Linear, Jira or a webhook through
clash, never itself (its pull-request reviews are the exception, see
[Reviews](#reviews)). When a call has somewhere to reply to, the call's text
says so:

```
Reply: write your answer, in markdown, to …/outbox/<call id>.md — clash posts it to <place>. Never post it yourself.
```

Once that file has stopped changing for two seconds, clash takes it (up to
256 KB), posts it and moves it to `outbox/sent/` or `outbox/failed/`. Each
of those keeps the newest 50 files. The page shows the result on the call:
posted, or why not. Where it goes:

- **A call from outside** replies where it came from: the GitHub thread, the
  ticket. That destination is recorded by clash outside the keeper's folder,
  so the keeper cannot redirect it. A GitHub destination is checked against
  the watched repositories again when it is posted.
- **Any other call** (a schedule, a signal, a webhook, a GitHub
  notification, you) goes to the
  keeper's **Answers go to**: a Slack channel, the chat webhook
  (`chat.slack.webhook`, else `chat.discord.webhook`), or nowhere —
  then the call carries no reply line. The editor offers only what is set up:
  the chat webhook once one is configured, a Slack channel by the route
  `chat.slack.via` picks.

**Slack is the one exception**, because clash has no Slack client of its own:
with `chat.slack.via = agent` the call says *post your answer yourself in
<channel>, with your own Slack tools*, and the keeper writes one line to its
outbox saying where it posted — clash records that and posts nothing.

Two more Slack destinations are people rather than channels, on the same
route:

- **You** (`report = "slack:@me"`): a direct message to the account the
  keeper's Slack tools are signed in as.
- **The person it's about** (`report = "slack:@owner"`): a direct message to
  whoever the call concerns — a pull request's author, an issue's assignee,
  the person who asked — found in Slack by their GitHub name, display name or
  email. A call about nobody in particular, or whose person has no clear Slack
  match, is sent to you as a direct message instead, with the reason.

Both need `chat.slack.via = agent`: clash's Slack webhook posts to one channel
and cannot send a direct message, so under `clash` the editor does not offer
them and a keeper already set to one answers in its session.

Replies are signed with the keeper's name. GitHub replies also carry an
invisible `<!-- clash-keeper:<id> -->` marker. Polls skip comments with that
marker and comments from bots, so a keeper never answers itself.

## Keepers and workflows

- **Watch one item.** A *When clash sees…* wake can name one workflow item
  (`<project>/<slug>`). From an item, **◉ Keepers…** (in the action bar's
  *This step* zone) asks a keeper about the item or makes it watch the item's
  hand-backs, CI, threads and decisions. Asking sends a call that names the
  item, its stage and its folder.
- **Propose items.** A keeper with **Can suggest work** (`propose`) is told it
  can file one by writing `outbox/items/<name>.json`:

  ```json
  { "title": "…", "description": "…", "project": "…", "repo": "/abs/path", "ticket": "PS-123" }
  ```

  clash creates it as a **draft** item (`project` defaults to `keepers`),
  marks it `proposedBy: keeper:<id>` in `meta.json` — shown as **◉ proposed
  by** in the item header — and starts nothing. At most 5 a day per keeper;
  a refused proposal leaves `<name>.refused.txt` saying why.

## Sessions and keepers

A keeper is not only a schedule. Other sessions can hand it work, what they
do can wake it, and it can act on them — always within limits you set in its
editor under **Working with other sessions**, and never approving a workflow
step.

### Sessions call keepers

Every agent session clash starts carries `CLASH_SESSION_ID` (and
`CLASH_BIN`, the clash that started it; a keeper's own session also gets
`CLASH_KEEPER_ID`). From any of them:

```sh
clash keeper list                     # id, name, what each is for (--json)
clash keeper call <id> <what you ask>  # --from "<who>" to name the caller
```

The `clash-keepers` skill teaches agents this, so a session told "let the CI
keeper watch this" does it itself. The call goes into
`<clash data>/keepers-inbox/<id>/`, outside the keeper's own folder, so no
keeper can forge a caller. clash checks it against the keeper's **Who else
may call it** (*Any session*, *Workflow agents*, *Other keepers*; you always
can), and the command prints why it was refused, if it was. It also refuses
up front a call the keeper would not take now: paused, or its day's calls used
up. Calls you make from the desktop, the phone or the TUI are never held back
by either. An accepted call
is delivered like any other, its text a request weighed against the charter.
The keeper's answer goes back into the calling session as a follow-up
through the prompt queue (`[reply from keeper <name>] …`) — never onto a
pending approval. A call from a keeper carries a hop count; past 3 hops it is
refused, so keepers cannot call each other in a loop.

The caller is whoever clash's registry says owns `CLASH_SESSION_ID`, never
what the request claims. A call with no session id — typed in a terminal of
yours, or in a clash shell terminal, which gets none — counts as yours. That
is a convenience, not a boundary: a session that unsets the variable also
reads as you.

### Hook wakes

A **When a session…** wake fires on a Claude Code hook event in any session
but a keeper's: it finishes a turn (`Stop`), has a tool fail
(`PostToolUseFailure`, optionally one tool), asks for permission
(`PermissionRequest`), ends or starts. It may be limited to sessions working
under a folder. The status hook appends these events to
`<clash data>/events/<date>.jsonl` only while some keeper has a hook wake
(`events/.on`), so nothing is recorded otherwise; files older than two days
are deleted. A wake fires at most once per session every 5 minutes, ignores
events older than 10 minutes (clash was not running), raises nothing while
the keeper is paused (a held one's call waits), and adds what happened and in which session to the
call. OMP and Hermes sessions send no such
events.

### Keepers act on sessions

Two outputs, both off by default:

- **May message** (*No session* / *Its callers* / *Any session*): the keeper
  writes `outbox/tell/<name>.json` (`{"session": "<id or exact name>",
  "text"}`, at most 16 KB) and clash queues the text into that session as a
  follow-up marked `[from keeper <name>]` — the prompt queue's rule, so never
  while it waits on an approval. Only a running session it can see is
  reached. *Its callers* means sessions that called it in the last day; a
  keeper never tells itself or another keeper.
- **May start sessions** (at most 1–10 working at once or any number, 3 by
  default): the keeper writes
  `outbox/start/<name>.json` (`{"cwd": "<absolute folder>", "prompt",
  "name", "skill"}`) and clash starts a session with the keeper's agent and
  model, at the keeper's autonomy capped at **Auto** (*No checks* is never
  inherited). Its first message begins `[started by keeper <name>]` (at Auto, followed
  by the [unattended](#autonomy) line). With a
  `skill` (`clash-pr-review`, `plugin:name`), Claude Code instead gets
  `/<skill> <prompt>` as its first line and that marker last, so the skill
  runs as a command: a skill only named in a prompt is a request the agent may
  not follow. Other agents get the skill named first, in words. The session is
  recorded as `started_by: keeper:<id>` and listed under its keeper in the
  sidebar (and on its page) instead of UNASSIGNED. The capped autonomy and the
  model are re-applied at every resume (a restart, a reload), since a resume
  keeps none of the first launch's flags; a keeper since removed leaves its
  sessions to resume in the agent's default mode.

  **Teams, by the keeper's setting.** While `teams.enabled` is on, a request
  may name a [team preset](teams.md) instead (`"team": "<id>"`, no `skill`):
  clash starts that team's lead in `cwd` on the preset's agent, its optional
  `prompt` replacing the preset's first prompt. The lead and every member it
  starts run at the same capped autonomy, each on its role's own agent and
  model, and the team is counted like any start. Whether a keeper may is the
  editor's pick under *May start sessions* (`startTeam`), and that pick
  alone: a charter or a call that mentions a team does not override it. With
  teams off, or without *May start sessions*, a call says nothing about
  teams. A session a keeper starts without naming a team is one plain
  session.

  **One session per job** (the default, `startTeam` empty): every call tells
  the keeper never to name a team, and lists no preset. A team request it
  writes anyway starts its `prompt` as one plain session; one with no
  `prompt` is refused (`keeper_bus::as_setting_allows`).

  **Start them as a team.** The pick *as the <id> team*
  (`startTeam: "<id>"`) makes a team the keeper's default: every call tells
  it to name that preset in each start request unless the charter or the
  call asks for one plain session. A preset deleted since reads as *start
  plain sessions*; with teams off the field is kept and ignored. Claude Code
  only, since a team is.

  **Let it decide.** The pick *alone or as a team, the keeper decides*
  (`startTeam: "auto"`) hands the choice to the keeper, per job: every call
  lists the presets and tells it that a team costs a session per role, so
  most jobs run alone, and that a team is for a job that splits into parts
  several agents do better at once — a deep or risky review, a change across
  several areas, a hard bug with competing explanations. The charter or the
  call still wins (one plain session, or a named team), and the keeper's
  report says, per job it started, whether it runs as a team, which and why.
  With no preset defined it is told to start plain sessions. `auto` is
  therefore not a valid preset id.

**How many at once.** The limit is on the keeper's started sessions that
work at the same time, not on how many it starts: one holds its slot while it
works or waits on a question, and for its first minute while it comes up; at
its prompt, errored or gone, it has finished. A request that finds every slot
taken is not refused: it stays in `outbox/start/` and starts when one frees,
oldest first, so ten review requests at once become three reviews and seven
waiting their turn.

**What is already in progress.** Right before its request, every call carries
an *In progress* line naming the keeper's started sessions still working (and for how long) and its
start requests still waiting for a slot, with the rule that it neither does
their job itself nor starts another session for it, even when a call asks for
it again: it says in its report that the work is in progress. Without it, a
keeper asked again cannot tell the work is under way and does it a second time
— two reviews of one commit.

A request clash refuses leaves `<name>.refused.txt` beside it saying why
(removed after a day). The page's wiring shows both: tells with today's
count, starts with how many work now and how many wait.

## In the TUI

The TUI runs keepers the same way the desktop app does: one engine, shared
by both (`infrastructure::keeper_driver`). Schedules, session signals, call
delivery, sleep, GitHub and tracker polls, Slack checks and outbox replies
all work there. `:keepers` lists them, with the same states as the desktop's
rows and a *NOW / LAST RUN* column (what it is doing, or how its last run
went). `Enter` opens one: its autonomy, who may call it, what it may do to
other sessions, **what it did** (its newest six runs with results: one line
per PR, issue or session, marked `✓`, `!` needs you, `✗` failed, `◐` in
progress), its latest **run** (status, what it was asked, its last 12
steps, its plan and answer), its wakes, today's count, and its last 20 calls
— each with how its run went. The list's *NOW / LAST RUN* column says what
the last run did (`reviewed 3 PRs · 1 needs you`).

| Key | Action |
|-----|--------|
| `Enter` | Open the keeper's details |
| `c` | Call it (the text is delivered at its next idle prompt) |
| `a` | Attach to its session |
| `p` | Pause / resume: nothing wakes it ([Pausing and holding](#pausing-and-holding)) |
| `h` | Hold its calls / resume: they wait until you resume it |
| `x` | Drop the call it would get next |
| `X` | Clear everything waiting: every call (held or not) and start request, every result that needs you (marked done), and the skipped calls in its feed |
| `S` | Stop its run in progress and clear what is waiting, as `X` does (asks first) |
| `r` | Run its latest call again when that run failed or stopped |
| `e` / `E` | Open its charter / notebook in an editor |

Some things the TUI does not do:

- **Creating, editing and removing keepers**, and the `[keepers]` settings.
  Config writes stay with the desktop app.
- **Webhooks.** They arrive on the desktop app's remote server.
- **Ticking while attached.** While the TUI shows a session inline (`a`),
  keeper work waits until you detach. A `clash attach` pane does not hold it.
- **Workflow signals and proposals.** Workflows are in the desktop app only.
  A proposal stays in `outbox/items/` until the desktop app drives keepers
  and files it.

Whichever clash starts first owns the keepers (see *One clash drives
keepers* below). A TUI started while the desktop app is open lists keepers
but does not wake them.

## On the phone

The [remote page](remote.md) has a **Keepers** tab, its badge counting the
keepers waiting for you. It lists them as the desktop's tiles, grouped like the
overview into YOUR MOVE, THEIR MOVE and AT REST: state orb, what it
is for, what it is doing or how its last run went, next wake, autonomy, today's calls against
the limit. A tap opens the keeper's page as a sheet — its run panel (kept
current while the sheet is open), what wakes it (with each wake's next time
and skill), where its work goes, its calls with how each run went, the
sessions it started, and **Open session** for its terminal. Each keeper
it serves carries its newest eight outcomes (`outcomes`, see
[What a run did](#what-a-run-did)). A keeper's session and the sessions it started are not listed under
UNASSIGNED on the phone either. The sheet follows the keeper while it is open.

With `remote.actions` on, the phone runs a keeper and acts on what it did, each
through the desktop's own command (routes: [remote.md](remote.md) → *API*):

- **▶ Run** on a tile, **▶ Run now** in its sheet: a call without a request, run
  as its charter says. **Ask it…** calls it with one.
- **↻ Run again** on a run that failed or was stopped.
- **Answer…** and **Done** on a result that needs you, **Accept** and
  **Decline** on a rule it proposed.
- **Hold calls**, **Pause**, **Resume**; **✕** on a waiting call; **Clear…**
  what is waiting, stopping its run in progress too (two taps).
- **Continue on …** each other installed agent, when its run stopped on a usage
  limit (two taps: its session stops).

Its settings, charter and notebook are changed on the desktop, where it is also
created and removed.

## Sleep

A keeper is stashed (stopped and kept resumable, like *Stash*) when all of these hold:

- its run is over, and has been for a minute (`keepers.stash_when_done`, on by
  default). With that off, it stays running for `keepers.sleep_after` minutes
  instead (20 by default). `sleep_after = 0` never stashes, whatever
  `stash_when_done` says;
- nothing still runs in it: no background shell, background subagent or
  Monitor it started is still going, no teammate of its works, and no approval
  waits for you;
- nothing is waiting for it, neither calls nor follow-ups;
- no terminal is attached to it, neither in the desktop app nor the TUI
  (attached or opened in a pane).

Its next call resumes the same conversation.

**How clash knows the run is over.** For a Claude Code session, clash reads its
transcript (`application::session_work`). The turn has ended with a final
stop, and every background job it started has been reported over. Claude Code
reports each one with a `<task-notification>` (completed, failed, killed or
stopped), or a `TaskStop` call stops it. The minute counts from the
transcript's last write, or from clash's last input to the session if that is
later. A job started by an earlier process of the session died with that
process, so only jobs started since the current one was spawned count. The
screen does not decide: Claude Code redraws its status line while idle, and
a redraw is output. OMP and Hermes sessions keep the screen rule: a minute
read at the prompt without a break. clash logs once when a finished session
is kept up by a background job.

The sessions a keeper starts follow the same rule: once one's job is done and
nothing runs in it any more, it is stashed too. Its row under the keeper, its
result and the run it reported stay; **Open** resumes it. A session held on
an approval is never stashed: it waits for you.

A compaction is not a start: when Claude Code compacts an idle session
(`idleCompaction`), its `SessionStart` leaves the session's status as it was,
so a finished session still reads as finished and is stashed.

## What clash enforces

The charter is advice to the agent. These are rules clash itself enforces:

- **A keeper never approves a workflow step.** It has no route into a
  workflow's decisions: a stage approval or a PR flip is still your click.
  On GitHub it posts reviews only with [May post pull-request reviews](#reviews),
  and merges, closes or deletes nothing. Files on disk are deleted only with
  [May delete files to free disk space](#freeing-disk-space).
- **Tools follow its [autonomy](#autonomy)**, launched as the agent's own flag.
- **Paused means paused**: nothing wakes it, and a held keeper delivers none
  of its wakes' calls until you resume it. **Limits are per day** and recorded.
  Neither holds back a call you make yourself.
- **Outside calls are opt-in, admitted, and only calls.** Nothing outside
  reaches a keeper unless it has a wake for it. A webhook needs the secret's
  signature, GitHub needs a sender on its **from** list, a ticket needs its
  label. What they send is data under the call, not the call's instructions.
  A Slack check is a scheduled call: clash reads no Slack, so its **from**
  list is the keeper's instruction, not a check clash makes.
- **A keeper posts to GitHub, trackers and webhooks only through clash.**
  clash posts its outbox, only to where the call came from or to its
  configured report, and keeps those destinations where the keeper cannot
  write. Slack replies are the keeper's own when `chat.slack.via`
  is `agent`.
- **Proposals are drafts**, at most 5 a day. A keeper never starts an item.
- **Sessions reach a keeper only as allowed**: its **Who else may call it** setting, at
  most 3 hops between keepers, callers named from clash's registry, never
  from what the caller claims. A keeper types into a session only as **May
  message** allows, through the prompt queue, and starts at most its daily
  number of sessions, never freer than Auto.
- **One clash drives keepers.** The first process to take the lock on
  `<clash data>/keepers/.owner` ticks, polls and listens. A second instance
  lists keepers but never wakes or delivers, so no call is sent twice.
- **Removing a keeper's session** (✕) unregisters it like any session. The
  next wake starts a new conversation under a fresh id instead of resuming a
  conversation nobody tracks. So does changing its agent or its folder: the
  old session is stashed, and the next call starts one for the new agent and
  folder.
- **One session per keeper.** While a keeper's conversation runs outside
  this clash (resumed in a terminal, or in another clash), its calls wait.
  clash does not start a second agent on the same conversation.

## Launching

A keeper's session is registered with `keeper: <id>` on its registry entry.
That entry is also how a session row gets `Session.keeper`, and every
relaunch, in either frontend, re-applies the flags (`agent::with_keeper` →
`application::keeper::launch_flags`): `claude --resume` keeps none of the
first launch's flags.

- Every agent gets `--model` (when one is set) and its
  [autonomy](#autonomy) flag (`application::autonomy::mapping`).
- Claude Code also gets `--add-dir <keeper folder>`.

The call travels as the agent's initial prompt (`Harness::with_prompt`).

## Files

```
<clash data>/keepers/<id>/
├── keeper.json   # name, agent, cwd, model, autonomy, sessionId, paused, dailyCalls, report, skill,
                  # propose, about, accepts, tell, mayStart, parallelStarts, startTeam, wakes (each with its skill)
├── charter.md    # yours: who it is, what it may do
├── notebook.md   # what it learned that stays true between calls
├── ledger.json   # its marks: what it already handled (clash keeper mark)
├── calls.json    # the calls kept (keepers.keep_calls, or the keeper's own)
├── state.json    # clash-only: when each scheduled wake last fired
└── outbox/       # its replies (<call id>.md), proposals (items/<name>.json),
    │             # tells (tell/<name>.json), starts (start/<name>.json) and
    │             # reports (report/<call id>.json, newest 80)
    ├── sent/     # posted, newest 50
    └── failed/   # not posted, newest 50

<clash data>/keepers-private/<id>.json   # 0600, clash-only: webhook secret, reply
                                         # routes, poll baselines, proposal, delivery,
                                         # tell and start logs, sessions it started,
                                         # results you marked handled, rules it
                                         # proposed
<clash data>/keepers-inbox/<id>/         # calls from sessions (`clash keeper call`)
<clash data>/events/                     # hook events, only while `.on` exists
```

The private file and the inbox sit outside the keeper's folder on purpose:
the keeper can write its own folder, and these say where clash posts and who
called.

`<clash data>` is `~/.clash`. The id is the folder name, a slug of the
name, and never changes.

What is yours to edit by hand: `charter.md` and `notebook.md` (the page edits
them in place). `keeper.json` is written by the editor, which checks every
value; a hand edit is read at the next refresh, and a value the rules refuse
is refused at the next save. Leave the rest to clash.

### `keeper.json`

Read leniently: a missing field takes its default, and a wake kind or signal
written by a newer clash reads as unknown and never fires.

| Field | Default | Means |
|---|---|---|
| `id` | — | The folder name; never changes |
| `name` | — | Shown everywhere |
| `about` | charter's first line | One line saying what it is for (at most 200 characters) |
| `job` | empty | *How it does its job*: markdown steps written into the charter (at most 4000 characters) |
| `rules` | none | [Standing rules](#standing-rules): one line each (at most 30, 300 characters each), written into the charter |
| `agent` | `claude` | `claude` \| `omp` \| `hermes` |
| `cwd` | — | The folder its session starts in |
| `model` | the agent's default | See [Agent and model](#agent-and-model) |
| `autonomy` | `ask` | `look` \| `ask` \| `edits` \| `auto` \| `full` — see [Autonomy](#autonomy) |
| `paused` | `false` | Paused fully: nothing wakes, polls or records anything; your own calls still go through |
| `holding` | `false` | Holding its calls: they wait until it is resumed or cleared. Never set with `paused` |
| `dailyCalls` | `0` = `keepers.daily_calls` | Calls its wakes get a day; `4294967295` = no limit |
| `keepCalls` | `0` = `keepers.keep_calls` | Calls it keeps (50–1000) |
| `wakes` | `[]` | Up to 16, below |
| `report` | empty = nowhere | *Answers go to*: `slack:<channel>`, `slack:@me`, `slack:@owner`, `chat` (the chat webhook) |
| `skill` | empty | The skill calls no wake raised run (`name` or `plugin:name`) |
| `propose` | `false` | *Can suggest work*: may file draft workflow items |
| `accepts` | `[]` = nobody | *Who else may call it*: `sessions`, `workflow`, `keepers` |
| `tell` | empty = none | *May message*: `callers` \| `any` |
| `mayStart` | `false` | *May start sessions* |
| `parallelStarts` | `0` = 3 | 1–10 started sessions working at once; `4294967295` = no limit |
| `startTeam` | `""` | the team preset its started sessions run as (*start them as*), or `auto` for the keeper to choose per job; read only while `teams.enabled` is on |
| `mayReview` | `false` | *May post pull-request reviews* (Claude Code) |
| `mayClean` | `false` | *May delete files to free disk space* |
| `sessionId` | — | clash-only: its session, minted on the first wake |
| `createdAt` | — | clash-only, epoch millis |

A wake is `{ "id", "on": { "kind": … }, "prompt", "skill", "enabled" }`
(`prompt` at most 4000 characters; `enabled` defaults to true). Its `on`:

```json
{ "kind": "daily", "at": "09:00", "days": ["mon", "tue", "wed", "thu", "fri"] }
{ "kind": "every", "minutes": 120 }
{ "kind": "signal", "signal": "ci-failing", "project": "", "item": "app/auth-refactor" }
{ "kind": "hook", "event": "tool-failed", "cwd": "/Users/me/work", "tool": "Bash" }
{ "kind": "webhook" }
{ "kind": "github", "repos": ["acme/api"], "from": ["teammate"], "every": 5 }
{ "kind": "github-notifications", "reasons": ["review_requested"], "repos": [], "every": 5 }
{ "kind": "tracker", "tracker": "linear", "label": "keeper", "every": 15 }
{ "kind": "slack", "channels": ["team-ci"], "from": [], "apps": ["github", "linear"], "every": 30 }
```

| Kind | Values |
|---|---|
| `daily` | `at` `HH:MM` local; `days` of `mon`…`sun`, empty = every day |
| `every` | `minutes` 5–1440 |
| `signal` | `signal`: `handback` \| `ci-failing` \| `new-threads` \| `new-decisions` \| `session-errored`; `project` empty = any; `item` `<project>/<slug>` = that item only |
| `hook` | `event`: `stop` \| `tool-failed` \| `permission` \| `session-end` \| `session-start`; `cwd` an absolute folder, empty = anywhere; `tool` only with `tool-failed` |
| `github` | `repos` `owner/repo`; `from` GitHub logins, empty = only you; `every` minutes between polls, 1–60 (0 reads as 5) |
| `github-notifications` | `every` as for `github`; `reasons` from GitHub's own (`review_requested`, `mention`, `team_mention`, `assign`, `author`, `comment`, `ci_activity`, `state_change`, `approval_requested`, `subscribed`, `manual`, `invitation`, `security_alert`…), empty = any; `repos` empty = any |
| `tracker` | `tracker`: `linear` \| `jira`; `label`; `every` as for `github` |
| `slack` | `every` 10, 15, 30, 60, 120 or 240 (0 reads as 30); `channels` empty = anywhere it can search; `from` empty = anyone (not enforced by clash); `apps` of `github`, `linear`, `jira` |

## Settings

| Key | Default | |
|---|---|---|
| `keepers.enabled` | `false` | Run keepers at all |
| `keepers.daily_calls` | `24` | Calls a keeper gets a day unless it has its own limit; 0 = no limit |
| `keepers.stash_when_done` | `true` | Stash a keeper, and each session it started, a minute after its run is over, instead of after `sleep_after` idle minutes |
| `keepers.sleep_after` | `20` | Idle minutes before a keeper is stashed while `stash_when_done` is off; 0 = never, either way |
| `keepers.workspace` | `true` | Desktop: keepers' sessions and the sessions they start live in a *Keepers* workspace |
| `keepers.keep_calls` | `200` | Calls a keeper keeps unless it has its own number (50–1000); older ones, and their reports, are dropped |
| `keepers.page_size` | `20` | Desktop: rows a keeper's page lists at a time in its calls and the sessions it started (5–100) |
| `keepers.webhooks` | `false` | Desktop: accept signed webhook requests on the remote server (see [Webhook](#webhook)) |

Slack follows `chat.slack.via`, `chat.slack.skill` and
`chat.slack.webhook` (see [Slack](#slack)), set in Settings → Connections;
a keeper has no connection settings of its own. Its editor lists the
connections its wakes and answers need (GitHub for a GitHub wake, the tracker
for a label wake, the remote page for a webhook, Slack for a Slack wake or
destination), each with its state and a button that opens its card.

## Command line

Seven commands, usable from any terminal and by any agent session
(`CLASH_BIN` names the clash that started the session):

| Command | Does |
|---|---|
| `clash keeper list [--json]` | Every keeper: id, name, *(paused)* or *(holding calls)*, what it is for |
| `clash keeper call <id> <text…> [--from "<who>"]` | Raises a call. From a clash session the reply comes back into that session as a follow-up; from your own terminal the call is yours. Exits 1 with the reason when the keeper refuses it (not one it takes calls from, paused, the day's calls used up, past 3 hops). Says so when keepers are off: the call then waits |
| `clash keeper mark <key> [note…] [--keeper <id>]` | Marks one thing as handled; `-` as the key reads `key note` lines from stdin — see [Marks](#marks) |
| `clash keeper seen <key> [--keeper <id>]` | Prints `seen: <note> (marked … ago)` or `not seen` |
| `clash keeper forget <key> [--keeper <id>]` | Drops a mark |
| `clash keeper rule <text…> [--why "<reason>"] [--keeper <id>]` | The keeper proposes a [standing rule](#standing-rules); it becomes one only when you accept it in the desktop app. Exits 1 with the reason when it is already a rule, already proposed, or 10 already wait |
| `clash keeper propose <draft.json \| ->` | Files a proposal for you to review and create in the desktop app — see [Proposed by a session](#proposed-by-a-session) |

Everything else — creating, editing, pausing, removing — is the desktop app
(pause, call and clearing waiting calls also in the TUI and on the phone). `clash connections
[--test]` lists what keepers reach outside clash and whether each works.

## When something does not happen

Start with the call: every wake that fired left a line in **Calls and what
they did**, and a call that was not delivered says why. No line at all means
the wake itself did not fire.

**Nothing wakes at all**

- Keepers are off (`keepers.enabled`). The overview's pill says *Off*.
- Another clash drives them. The first process to start owns the keepers; a
  second one (a TUI beside the desktop app, a second window) lists them and
  wakes nothing — see [What clash enforces](#what-clash-enforces).
- The TUI is showing a session inline (`a`): keeper work waits until you
  detach.
- The keeper is paused (its wakes raise nothing) or holding its calls (they
  wait in its feed until you **Resume**): only your own calls go through.

**A wake did not fire**

| Wake | Check |
|---|---|
| At a time, Every… | A wake just added, switched back on or rescheduled counts from that moment. A time that passed more than 30 minutes ago (clash closed, the computer asleep) is recorded as `missed`, not delivered late |
| When clash sees… | The first time clash sees an item or a session is a baseline. Workflow signals exist only while the desktop app drives keepers. `ci-failing` and `new-threads` follow the PR poll |
| When a session… | Claude Code sessions only, never a keeper's own. At most once per session every 5 minutes; an event older than 10 minutes is ignored |
| GitHub, notifications, tracker | The first poll is a baseline. Each wake is polled at its own **looks every** (5 minutes unless changed). `gh` must be signed in, the tracker's credentials set (Settings → Connections, or `clash connections --test`). A `/keeper` comment from someone not in **from** is recorded as skipped; a notification whose reason or repository the wake does not list is ignored |
| Webhook | `404`: keepers or `keepers.webhooks` are off, or the keeper has no enabled webhook wake. `401`: the signature does not match the secret. `409`: that delivery was already taken, or the keeper is paused. No answer at all: the remote server is off or not reachable from the sender |
| Slack | The call is raised on time, but the keeper reads Slack with its own tools: without a Slack MCP or Claude in Chrome in its session it finds nothing, and says so in its answer |

**A call is `skipped`** — its note says why:

| Note | Means |
|---|---|
| `paused` | A wake called it while it was paused, before a pause stopped recording anything (**Clear…** removes these) |
| `today's N calls are used up` | Its daily limit (*At most* in the editor, else `keepers.daily_calls`). Your own calls are never counted or held back |
| `cancelled` | You dropped it (✕ or the TUI's `x`; **Clear…**, `X` and `S` remove calls instead) |
| `claude not found (…)` and the like | The agent's binary is not installed or not on the PATH clash sees |
| `… is not a folder` | Its **Works in** folder is gone |
| `not delivered: …` | Writing to its terminal failed |
| a sender's name | An outside request from someone the wake does not accept |

**A call stays *waiting to be delivered***

- The keeper is still working on the previous call: calls go one at a time.
- Its session waits on a tool approval (*waiting for you*): clash never types
  into that. Answer it in its terminal, or raise its autonomy.
- You have follow-ups queued for its session: they go first.
- Its conversation is running outside this clash (resumed in a terminal):
  its calls wait rather than start a second agent on it.

**It was delivered, but…**

| You see | Why |
|---|---|
| *no run seen for it* | The agent never started on it, the run is older than the newest 12 clash reads, or the keeper runs on Hermes, which keeps no transcript |
| It stops and waits for you | Below **Auto** it asks before changes or commands — see [Autonomy](#autonomy) |
| A review stops before posting | *May post pull-request reviews* is off (or the keeper is not on Claude Code) — see [Reviews](#reviews) |
| *failed: You've hit your 5-hour limit* | The agent could not go on; **↻ Run again** raises the same call once it can |
| Its reply was not posted | The call's row says why, and the file is in `outbox/failed/`. No *Answers go to* means there was nowhere to post. A direct message on Slack needs `chat.slack.via = agent` |
| A session it asked for did not start | `outbox/start/<name>.refused.txt` says why: it may not start sessions, the day's starts are used up, the folder is not absolute, the team preset does not exist |
| A session's `clash keeper call` was refused | The command prints why: the keeper takes no calls from sessions (**Who else may call it**), it is paused or out of calls, or the request passed through 3 keepers already |
| The charter ignores a setting you changed | You rewrote its title, *about* line or *How I do it*, which clash then leaves alone; the rights sections always follow — see [The charter](#the-charter) |
| Its notebook keeps growing | It is over 16 KB only until the next call, which tells the keeper to cut it down — see [The notebook](#the-notebook) |

**Sleep**

- *It is stashed right after it finishes*: that is `keepers.stash_when_done`.
  Its next call resumes the same conversation. The sessions it started are
  stashed the same way once their job is done; **Open** resumes one.
- *It never sleeps*: a terminal is open on it, a call or a follow-up is
  waiting, something it started still runs in the background (clash.log
  says which), or `keepers.sleep_after` is 0.

**Where is its session?** Never under UNASSIGNED: **Open session** on its
page or its row's menu, and in the *Keepers* workspace
(`keepers.workspace`).

When none of this explains it, `clash.log` (`~/Library/Application
Support/clash/` on macOS) has a `keeper <id>: …` line for every wake that
failed, every poll that failed and every stash.

## Limits at a glance

| What | Limit |
|---|---|
| Wakes per keeper | 16 |
| A wake's prompt, a call's text | 4000 characters |
| *How it does its job* | 4000 characters |
| *What it is for* | 200 characters |
| Notebook | 16 KB before a call asks the keeper to cut it down |
| Marks | 2000, each kept 90 days; a key 200 characters, a note 300 |
| Standing rules | 30, 300 characters each; 10 proposed ones waiting |
| Calls a day from its wakes | `keepers.daily_calls` (24, up to 500, 0 = no limit), or the keeper's own; your calls are not counted |
| Calls kept | `keepers.keep_calls` (200), or the keeper's own; 50–1000; a pending one is never dropped |
| Every… | 5–1440 minutes |
| Slack check | every 10, 15, 30, 60, 120 or 240 minutes |
| A missed time | more than 30 minutes late |
| GitHub, notification and tracker polls | each wake's own `every` (5; 1–60 minutes) |
| Hook wake | once per session per 5 minutes; events older than 10 minutes ignored |
| What an outside request carries | 8 KB |
| Webhook body | 64 KB |
| A reply (`outbox/<call>.md`) | 256 KB; taken once unchanged for 2 seconds |
| Replies kept | newest 50 sent, newest 50 failed |
| A report | 64 KB, 40 results, 4 links a result; newest 80 kept |
| Runs read | newest 12, from a transcript's last 2 MB; 80 steps a run |
| Outcomes kept in a view | newest 30 |
| A result needs you | for a day |
| Sessions it may start | 1–10 working at once (3) or no limit, the rest wait; never freer than Auto |
| Started sessions remembered | newest 100 |
| A message to a session | 16 KB |
| *Its callers* | sessions that called it in the last day |
| Keeper-to-keeper | 3 hops |
| Proposed workflow items | 5 a day |
| Proposals waiting (keepers and teams) | 12 |
| Stash | a minute after its run is over (`keepers.stash_when_done`), else after `keepers.sleep_after` idle minutes; the sessions it started likewise |
| A page of calls or started sessions | `keepers.page_size` rows (20; 5–100) |

## Code map

| Part | Where |
|---|---|
| Types | `src/domain/keeper.rs`; runs `src/domain/activity.rs` |
| Proposals: drafts, limits, TUI rows (pure) | `src/application/proposals.rs`; store `src/infrastructure/proposals.rs`; `clash keeper propose` in `src/main.rs`; desktop `gui/src-tauri/src/proposals.rs` + the *Proposed keepers and teams* part of `gui/dist/app/keepers.js` |
| Runs from transcripts (pure: steps in words, outcomes, call pairing) | `src/application/activity.rs`; IO and cache `src/infrastructure/activity.rs` |
| What a run did: report parsing, `gh` command reading, started-session follow-up, outcomes and their lines (pure) | `src/application/keeper_report.rs`; reports and refusals read by `infrastructure::keepers`, started sessions' runs by `infrastructure::activity::started_runs`, assembled in `keeper_driver::list_views` |
| Rules (validation, schedules, signals, calls, sleep, launch flags) | `src/application/keeper.rs` |
| Standing rules and their proposals (pure) | `clean_rule`, `propose_rule`, `add_rule` in `src/application/keeper.rs`; `keeper_driver::propose_rule` / `answer_rule`; `clash keeper rule` in `src/main.rs`; desktop `answer_keeper_rule` |
| Marks (pure: keys, notes, pruning, the `seen` line) | `src/application/keeper_ledger.rs`; store in `infrastructure::keepers` (`update_ledger`); `clash keeper mark\|seen\|forget` in `src/main.rs` |
| Store and clock | `src/infrastructure/keepers.rs` |
| Registry entry, relaunch flags | `registry::register_keeper` / `registered_keeper`, `agent::with_keeper` |
| The engine: wakes, delivery, sleep, polls, outbox, replies (`KeeperDriver`, `KeeperHost`) | `src/infrastructure/keeper_driver.rs` |
| The engine end to end (delivery, sleep, hold, pause, clear, trim over a fake host) | `tests/keeper_engine_test.rs` |
| Autonomy levels and their per-agent flags | `src/application/autonomy.rs` |
| The editor's agents, models and levels | `application::harness::keeper_options` (`src/application/harness/mod.rs`); desktop command `keeper_harness_options` |
| When a run is over (pure) | `keeper::settled_since`; Claude Code's transcript rule `src/application/session_work.rs`, read incrementally by `infrastructure::session_work` (jobs count from `Session.spawned_at`); a started session's stash `keeper_driver::stash_finished_starts` |
| Sessions and keepers: callers, routes back, start slots (pure) | `src/application/keeper_bus.rs` (`Route::Session` queues a reply into the caller; `busy_starts` counts `parallelStarts`) |
| Polled wakes' interval | `keeper::poll_every`; polls run in `KeeperDriver` |
| Calls kept, paging | `keeper::trim_calls`; the latest calls ride every refresh (`CallWindow::Latest`), older pages come from `keeper_calls_page` and stay on the page element (`withHistory`/`addHistory` in `gui/dist/keepers.js`); a started session's call is `StartedSession.call`, from `keeper::working_call` |
| State word, both frontends | `keeperState` (`gui/dist/keepers.js`) ≡ `keeper::state_label` |
| Settling a result | desktop `settle_keeper_result` records `keeper_report::settle_key` in the private file |
| Clearing | `keeper::clear_pending` via `keeper_driver::clear_calls` (desktop `clear_keeper_calls`, TUI `X`/`S`, phone `/clear`); `keeper_driver::settle_waiting`, counted by `keeper::results_waiting` ≡ `keeperResultsWaiting`; the stop offer `keeper::run_in_progress` ≡ `keeperClearPlan` |
| Pausing and holding | `keeper::Pause` ≡ `keeperPause`; `next_deliverable` (holding), `keeper_driver::raise` and `KeeperDriver::maybe_poll` (paused), `keeper_driver::set_pause` (re-baselines polls on resume) |
| Usage limits | `keeper_driver::switch_agent` (the working call goes back to pending) |
| The Keepers workspace's claim | `keeperSessionClaims` in `gui/dist/ws-ownership.js` |
| **＋ New keeper…** picker | `pickKeeperTemplate` in `gui/dist/app/keepers.js`; groups and search `keeperTemplatePicker`, the assisted start's prompt `assistedKeeperPrompt` (`gui/dist/keepers.js`) |
| The skills an agent has, for the editor's pickers (`keeper_skills`) | `src/infrastructure/skill_catalog.rs` |
| Desktop host (driven by `list_sessions`) and commands | `gui/src-tauri/src/keepers.rs`; workflow signals from `list_workflow_items` |
| TUI host (driven by the session refresh) | `TuiKeeperHost` in `src/infrastructure/app.rs`; `KeeperAction` → effects; views `src/adapters/views/keepers.rs` / `keeper_detail.rs`; rows `application::keeper::keeper_rows` |
| Outside calls: signatures, GitHub commands and notifications, tracker payloads, replies (pure) | `src/application/keeper_ingress.rs` |
| GitHub comments and notifications, tracker searches | `gh::api_get` / `api_post_comment`, `linear::search_label`, `jira::search_label` |
| Webhook and item commands (desktop only) | `gui/src-tauri/src/keepers_outside.rs`; routes in `remote.rs` |
| Phone view | the *Keepers* section of `gui/dist/remote/remote.js` |
| View model | `gui/dist/keepers.js` (`gui/tests/keepers.test.js`), view in `gui/dist/app/keepers.js` (`gui/tests/keepers_smoke.test.js`); a page (`view:keeper:<id>`) builds only its open tab, so the run and feed painters skip a box that is not there |
