# The desktop app (GUI)

The GUI is the primary way to use clash. It is a Tauri 2 desktop app (`gui/`)
sharing the TUI's core: the session pipeline, the in-process PTY daemon and the
protocol. Both frontends can run side by side, each instance owning its own
sessions.

Sessions, scratches, queued follow-ups and presets exist in both
frontends. Workspaces, split panes, the embedded browser, the Files panel, the
attention inbox and [Workflows](workflows-guide.md) are GUI-only.

The first launch opens a **guided tour**, a spotlight walkthrough of
workspaces, starting a session, sessions, the inbox, workflows, scratches,
files, tabs and panes, the terminal and settings. Replay it from
*Settings → General → Guided tours → Window tour*. It follows the layout: its text describes
what that layout shows (workspace chips or rail buttons, sections or one view
at a time, docked panels or drawers), a step about a view opens that view
first, and the sidebar is left as the tour found it.

The first workflow item you open gets a second, shorter tour of the item tab
(its header, the stage stepper, its documents, the next-step card, the last
review, the content and its settings), in whichever item view it is showing.
Replay it from the **?** in any item's header or *Settings → General → Guided
tours → Workflow item tour*.

- [Layouts](#layouts)
- [Workspaces, panes and tabs](#workspaces-panes-and-tabs)
- [Sessions](#sessions)
- [Terminals](#terminals)
- [Browser and links](#browser-and-links)
- [Files](#files)
- [Diff viewer](#diff-viewer)
- [Scratches](#scratches)
- [Attention inbox](#attention-inbox)
- [Machines](#machines)
- [Queued follow-ups](#queued-follow-ups)
- [Keepers](#keepers)
- [Teams](#teams)
- [Insights](#insights)
- [Settings](#settings)
- [Updates](#updates)
- [Keyboard shortcuts](#keyboard-shortcuts)

## Layouts

How the sidebar is arranged is a setting (*Settings → Appearance → Sidebar layout*, also
in the sidebar's quick settings). The features are the same in every layout;
only their arrangement changes, live, without a restart. The **Teams** view
is there only while teams are on: off, it leaves every layout (its rail
icon, tab, column and section go) and a stack that held it keeps its place for
when it comes back.

When the sidebar header is too narrow for the clash logo with its name, it shows
the mark alone, and the name comes back once there is room (the phone page's
header does the same).

| Layout | Arrangement |
|---|---|
| **Classic** (default) | One sidebar: workspace chips, sessions, then collapsible Workflows, Keepers, Teams and Scratches, each with its own height. |
| **Rail** | An icon rail on the left holds the workspaces (their initials; right-click for the workspace menu), the views (Sessions, Workflows, Keepers, Teams, Scratches, with badges), the inbox, an update button when a release is found, and a ⚙ at its foot that opens the quick settings in a popover (*All settings…* and `⌘,` open the full Settings). Sessions stay open beside the rail, and a second sidebar on the **right** shows one of Workflows, Keepers, Teams or Scratches at a time, full height. The rail's view icons switch the right sidebar; clicking an open view's icon folds its side alone (Sessions folds the left panel). **Stack views in both sidebars** (a checkbox under the Layout setting, also in the quick settings) makes both sidebars **stack** views instead: every view sits on a side (Sessions left, the others right to begin with), a rail icon adds or removes its view there, ⌥-click shows it alone on its side. To move a view to the other side, right-click its rail icon (*Move to left / right sidebar*) or drag the icon — or the view's header — over the half of the window it should go to. Stacked views always sit in the same order (Sessions, Workflows, Keepers, Teams, Scratches) on their side and share its height; drag the divider between two of them to move height from one to the other (the rest keep theirs), double-click it to share the height equally again. Removing a side's last view folds that side, and the next click brings it back; a side holding no view at all (everything moved across) disappears. The stack, the sides and the sizes are remembered across restarts. |
| **Tabbed** | One sidebar with the workspace chips, like Classic, but a tab strip at its top switches between Sessions, Workflows, Keepers, Teams and Scratches (with badges; the open view is named, the others are icons), and the open view takes the sidebar's full height. The quick settings stay in the footer. |
| **Dock** | The terminals take the window's full width; the sidebar becomes a panel **under** them, with its views side by side as columns — Sessions (with the workspace chips), Workflows, Keepers, Teams, Scratches, then the settings. Every view is open at once. Drag the panel's top edge to set its height (kept apart from the sidebar's width). |
| **Split** | Two sidebars: Sessions (with the workspace chips and the settings) on the left, and Workflows, Keepers, Teams and Scratches stacked in a second sidebar on the **right** of the terminals, all open, Workflows taking the larger share. Each sidebar has its own width handle. |
| **Topbar** | No sidebar column: the rail runs **across the top** of the window — workspaces on the left, then the views, the inbox, an update button and the ⚙. Opening a view drops its panel down under the bar, over the terminals; Esc, a click outside, or picking a session puts it away. |

A layout chosen before **Flyout** was retired (it was Rail with the panel over
the terminals, too close to tell apart) opens as Rail, and so does **Rail
Split**, whose arrangement Rail now has. **Stack** — a rail whose icons stacked
views in one left panel — became Rail's Stack option: a saved `stack` opens as
Rail with the option on.

The right-hand panels — **Files** (`⌘E`) and the **Inspector** (`ⓘ`) — follow
the same logic. Classic docks them side by side and lets both stay open; Rail
and Split dock **one at a time**, with a *Files | Inspector* switch in the
panel's header; Dock and Tabbed stack them like Classic; Topbar opens either as
a **drawer** over the terminals, closing on Esc or a press outside. The top-right actions are grouped the same way in every layout:
new tab · [resources](#resources-and-disk-space) · stash all · panes · panels (lit while open).

The **Inspector** shows the focused session as cards: status, agent,
branch and Wild badge; quick actions ([conversation, subagents](#conversation-and-subagents), diff, open in IDE,
browser, listening ports); the summary; where it runs, with the worktree and
directory copied by a click; activity; and the session ID, also copyable.
A session clash runs a terminal for also gets a **Resources** card: its CPU
and memory as gauges with their last two minutes, and its heaviest processes
(see [Resources](#resources-and-disk-space)).

`⌘B` hides or brings back the sidebar (both sides in Split and Rail; Dock's panel); in Topbar
it drops the panel down and puts it away.
A second click on the open view's rail icon does the same. Switching back to
Classic restores the sections you had open there. The tour follows the layout:
a step about a view opens that view first.

How it works: the app speaks in layout-neutral actions (show a view, toggle a
section, fold the sidebar, repaint the rail), and each layout implements them.
The catalogue of views and layouts and every decision about what shows live
in the pure `gui/dist/layout.js` (tested by `gui/tests/layout.test.js`); the
adapter in `gui/dist/app/sidebar-layout.js` applies them to the DOM. A layout
is described by where the sidebar sits (`place`: left, bottom, split, top) and
how its sections behave (`sections`: collapsible, one at a time, all open);
Split's and Rail's right-hand views are the same nodes moved into
`#sidebar-right` and back (`placeSplitViews`); which side a view sits on and
which rail icons are lit are the pure `sideOf` and `railLit`. Rail's Stack
option is a layout variant, not a layout: `layoutOf(id, { stack })` turns a
`stackable` layout's `one` sections into `some` (the `layout-stacking` body
class), each view's side is `normalizeSides`, its clicks are the pure
`stackToggle` (per side) over a stack kept in `normalizeStack`'s order, and a
move is `stackMove` (the menu, or a drag landing by `stackDropSide`). The stack's dividers are its own (`placeStackDividers`, one per `stackDividers`
pair), not Classic's section resizers: a drag runs the pure `stackResize`,
which moves height between the two neighbours as flex weights
(`sidebar.stackWeights`, applied as `--stack-w`) and stops each at its view's
`min`. Adding a layout is one entry in `LAYOUTS` plus its CSS; adding a view is one entry in
`SIDEBAR_VIEWS`. The settings are `appearance.layout` and `appearance.rail_stack`
(GUI-local, in `gui-state.json`; retired layout ids are rewritten by the blob
migration, `retire_layouts` in `config/migrate.rs`).

## Workspaces, panes and tabs

### Workspaces

Workspaces each own a pane layout *and* their sessions.

- `⌘N` creates one, `⌘1–9` switches, and `⌘⇧R` or a double-click on the chip
  renames it.
- Drag a workspace's chip (or its rail button, in Rail and Topbar) to reorder
  the workspaces; `⌘1–9` follow the new order, and the active one stays active.
- `⌘⇧W` or the chip's `×` closes it; the last one can't be closed. Closing a
  workspace **removes its sessions** (after one confirm) and closes its other
  tabs — nothing is moved to another workspace. Sessions started outside clash
  are left running.
- The sidebar is scoped to the active workspace. Every session clash starts
  belongs to a workspace (`Session.registered`, from the registry):
  - A launch from the desktop goes where it was clicked.
  - One the phone page starts (a new session or a team) goes to the workspace
    picked in its session list, by name, else the active one
    (`remote-session-started`, `claimStartedElsewhere`).
  - Any other that no workspace owns two refreshes running (a phone step, a
    tab nobody opened) goes to its workflow item's workspace (`wfHomeWs`),
    else to the one holding most of its project's sessions, else to main
    (`startedSessionClaims`, `claimStartedSessions`). The wait leaves a desktop
    launch to its own claim.

  Keepers' sessions have their own home (*Keepers* below). Sessions started
  outside clash that no workspace holds are listed under **⚡ EXTERNAL** (a
  process running in some terminal) and **UNASSIGNED** (the rest). Opening
  one, or *Move to workspace…*, assigns it, and it stays in that workspace.
  Settings → *Show sessions started outside clash* (`sessions.show_external`,
  on by default) hides the unassigned ones, search included.
- Every tab — agent session, shell, browser, workflow item, board —
  belongs to exactly one workspace: the one it was opened in. Other workspaces
  never show it in their strip or panes; opening it again from elsewhere
  switches to its workspace.
- Search (`/` outside a text field, `⌘F`) is global; results from other
  workspaces carry a `⌘n` badge. In a field, `/` is typed, so the
  Conversation composer's slash palette opens.
- **Move to new workspace** / **Move to workspace…** in the menu of a tab, a
  pane title or a sidebar session moves that session, terminal, browser or view
  tab to a fresh or existing workspace, and switches there. A session's own
  conversation/diff tabs go with it, and a workflow item's tab takes every agent
  session of that item (any round, running or stashed).
- A workflow agent joins the workspace its launch was clicked in, even if you
  switched away while it set up — it opens there on your next visit. Agents
  nobody clicked for (check runs, autopilot, auto-applied rounds) join the
  workspace holding the item's tab or its earlier agents.

### Split panes

Panes nest freely, like iTerm.

- `⌘D` splits the focused pane (beside it when it is wide, below it when it is
  tall) and `⌘⇧D` closes it.
- Drag a tab — from the strip or a pane's title bar — onto any pane: like
  iTerm, the half under the cursor (picked by the pane's diagonals) is where the
  split opens, and the highlight shows it. Dragging a pane's title moves the
  pane; its neighbours take the space it leaves. Dropping on an empty pane fills
  it, and on a pane's title bar swaps the two.
- Drop it on the outer edge of the whole pane area instead to get a pane that
  spans that side — e.g. one full-width pane under several columns.
- Drop a pane's title on the tab strip to unsplit it back into a plain tab, at
  the spot the accent bar marks. `Esc` cancels a drag.
- Closing a tab leaves its pane in place, empty, ready for the next tab.
- `⌘⇧↩` (or a double-click on the pane title) zooms.
- `⌘⌥←/→` cycles focus.
- Drag a divider to resize; the layout persists per workspace.

### Tabs

- The active tab is always the content of the focused pane. The `+` ghost tab
  opens a shell terminal, a browser tab or a new session; right-click an empty
  pane for the same menu.
- Drag a tab along the strip to reorder it; the order survives a relaunch.
- Double-click a label to rename; middle-click or `⌘W` closes.
- A tab carries only its status dot, its name, `⋯` and `✕`. `⋯` (on the active
  tab, and on any tab you point at) opens the tab's actions, the same list as a
  right-click: for a session, terminal or conversation and reload first, then
  rename, details, its PR, workspaces, close, detach, stash and remove.
- Closing an agent tab **stashes** the session (stopped, conversation kept
  resumable); choose *Detach* in the tab menu to leave it running instead.

On relaunch clash restores **where you were**: workspace, layout, focused pane
and **every tab** each workspace had open, in strip order. A tab that was in a
pane comes back there; the others come back on the strip behind the panes.
Running sessions re-attach, stashed ones resume the moment you click them.
Shell terminals end with the app. Among view tabs, these come back: workflow
items, keepers, teams, conversations and subagents (while their session
exists), the board, PRs and Skills. File previews
and diffs close (`TabOrder.RESTORED_VIEWS` in `gui/dist/tab-order.js`).

The sidebar and details panel are drag-resizable. The WORKFLOWS / KEEPERS /
TEAMS / SCRATCHES sections have a draggable divider and their own scrollbars.

## Sessions

How clash finds sessions, detects their status and handles processes started
elsewhere is described in [sessions.md](sessions.md).

- **Status**: the sidebar sorts sessions by **whose move it is**. YOUR MOVE
  holds what waits on you — a held approval, then an error, then a finished
  turn, the longest waiting first; THEIR MOVE what an agent is working on;
  AT REST what is asleep, done or stashed — and a keeper's session at its
  prompt, which waits for a call, not for you. A dashed line marks where your
  move ends. Above the list, the **balance** counts your move (sessions and
  workflow items) against theirs, with how long the oldest has waited. Each
  tab gets a coloured dot. The open session's row, whatever its move, is
  tinted with the accent fading to the right, with no grey card and no second
  edge. A row reads:
  - a **mark** on its left edge — on your move a bar that glows brighter the
    longer it waits (full after 15 minutes, `heatOf`), on theirs a dot that
    breathes while working and pulses while thinking, at rest a dim dot;
  - its name, with an **OMP** / **HM** tag for a non-Claude agent;
  - **where it stands, in a sentence**: *Needs your answer*, *Stopped on an
    error*, *Your turn* (· *2 still running* with background work), *Hit its
    usage limit · resets 14:00*, *Asleep*; on their move, the **step it is on**
    (`Running cargo test`), read from its transcript every 5 s;
  - its badges, branch and folder, and on the right how long since it moved —
    large on your move, where the wait is the point. A row that needs you is
    tinted.
  - The moves, sentences and heat are `gui/dist/status-info.js`
    (`moveOf`, `moveSections`, `sessionLine`, `balanceOf`), shared with the
    phone. Workflow items get the same row, their move from `wfMoveOf`, with
    their pipeline as a strip of segments (done, current, to come) and their
    stage in words (`wfLine`).
  - Errored sessions are on your move; that section's ✕ removes them with the
    rest. Stashed sessions are at rest. Stashed means *resumable*: sessions
    are stashed when clash starts, because a transcript can't say whether its
    process still lives.
  - Sessions whose conversation Claude Code has deleted (after ~30 days) stop
    being listed.
  - The sidebar footer, beside the version, counts the sessions that are
    **active** (running a process, so holding CPU and memory) against all of
    them: `3 active · 9 sessions`. While a search filters the list it shows
    the matches instead.
- **New session** (`＋ New session`, `⌘T`):
  - pick a directory (prefilled from the default directory or the focused
    project, with a 📁 picker);
  - pick a [preset](sessions.md#session-presets), optionally a git worktree, and
    the agent (Claude Code, OMP or Hermes; one whose binary doesn't resolve is greyed
    out);
  - pick what the tab opens as, the terminal or the conversation
    (*Terminal or conversation*, below);
  - optionally write its **first message**, sent once the session is ready
    (through the prompt queue, like a follow-up).
- **Home**: a workspace with nothing open shows the [stream](#stream-and-list)
  in its pane — the running sessions, a headline, the four cards most worth
  answering, and a box that starts a session with what you type (the New
  session dialog opens with it as the first message; `@name` writes to a
  running session instead). *＋ Start something…* opens the new-tab menu; a
  click or right-click elsewhere on the page does nothing.
- **Session actions**: each row's `⋯` menu (or right-click) offers rename,
  ⟳ reload, details, show as conversation / terminal, stash, remove (it stops and leaves clash; stash keeps it resumable), open PR, queue or cancel a follow-up, and take
  over (for wild rows).
- **External claudes** started outside clash are listed under `⚡ EXTERNAL`.
  Clicking one (or its ⚡ button) takes it over after a confirm: the outside
  process is killed and its conversation opens under clash. See
  [Wild sessions](sessions.md#wild-sessions).
- **Section buttons**: every section header has `✕` (remove the whole group, one
  confirm). The topbar's **⏸** button stashes every running session.
- **⟳ Reload** hot-restarts a session on the newest `claude` binary, resuming
  its latest conversation. It is on rows, section headers and each tab's `⋯`
  menu, and `⌘R`
  reloads the focused session. Busy sessions are skipped by group reloads, and
  an individual reload asks first. Wild rows get no reload (take-over is their
  action).
- **Details panel** (ⓘ): status, branch, project, CWD and summary, plus
  *Ports*, *Open in IDE* and *Open in browser* (the PR, the diff on GitHub, or
  the repo), and the **Terminal / Conversation** switch for the session's tab
  (*Terminal or conversation*, below). Subagents and Diff open as full tabs.
- A session whose output mentions a GitHub PR gets a green `⇄ PR #n` chip.
- The **GUI / TUI** switch next to the logo names clash's two frontends: GUI
  is where you are, and a click on **TUI** launches the clash TUI in a detected
  terminal (Terminal, iTerm2, WezTerm, kitty, Alacritty, Ghostty, Warp, GNOME
  Terminal, Konsole, xterm, tmux). TUI takes the accent colour while a clash TUI is
  running (`clash` with no subcommand: the daemon, `attach` and the `clash browser
  mcp` servers agents keep open don't count). Dock's narrow column keeps only TUI. Inbox, Insights and
  Machines sit together as one group at the header's right, Machines last.

## Terminals

- Terminals are xterm.js with GPU (WebGL) rendering; a lost GL context is
  reacquired automatically. Only terminals on screen hold a GL context: one
  that leaves the screen (another tab, another workspace) releases it and gets
  a new one when shown, which keeps clash under WebKit's limit of about 16
  live contexts, past which it drops the oldest.
- **Shell terminals**: the topbar button picks among the machine's shells, and
  `⌘⇧T` reopens the last one. Closing the tab kills the shell.
- **Keyboard**:
  - `Shift+Enter` inserts a newline in agent sessions.
  - `⌘C` / `⌘V` copy and paste (`Ctrl+Shift+C/V` on Linux); plain `Ctrl+C`
    interrupts.
  - `⌘K` clears the terminal.
- **Selecting text**: Claude Code captures the mouse, so **⌥-drag** (Shift on
  Linux) to select text. Right-click selects a word.
- **Dropping files**: drop a file or a screenshot onto a terminal and its path
  is typed into the session, escaped like iTerm2 does — Claude Code and OMP
  attach a dropped image. The window has native file drops off (in-app
  drag-and-drop needs it), so the page gets the file's bytes without its path:
  clash stores a copy under `~/.clash/drops/` (kept 7 days, 64 MB max)
  and types that path instead.
- **International layouts**: ⌥ composes characters (`{`, `[` on AZERTY).
  *⌥ sends Esc (Meta)* keeps ⌥+letter as Meta.
- **Notifications**: a desktop alert fires when a session starts waiting or
  errors (not while the window is focused). Any process can raise one with
  `printf '\e]777;notify;Title;Body\a'` (OSC 9 / 777), at most one per
  session every 5 s.

### Terminal output

Terminal output is **pulled** by the frontend, never pushed as a tauri event.
Tauri delivers an event by evaluating `(function () { … payload … })()` in the
page, and WebKit keeps the source of every such script alive, payload
included: with one event per PTY chunk, the web view grew by about the volume
of all terminal output it ever received. A window open for a couple of hours
held 60,000 of those scripts and over 1 GB; in a bare WKWebView, 20,000
events of 6 KB took the process from 12 MB to 107 MB, while the same data
fetched over a URL scheme ended at 22 MB.

So the attach forwarders queue output and exits in one ordered outbox
(`gui/src-tauri/src/pty_outbox.rs`; consecutive chunks of a session merge,
and a frontend that stops draining loses its oldest output past 32 MB, never
an exit), and the frontend's `pumpPtyOutput` long-polls `pty_drain`: it
returns at once when anything is queued, else after 20s. An `invoke` reply
arrives over the IPC custom protocol and evaluates nothing. Output that
arrives while a reply is in flight is batched into the next one.

**Do not stream anything through events.** An event is fine for something
that happens a few times a minute (attention, launch stages, workflow
changes); anything that fires per chunk or per frame belongs in a drain.

## Browser and links

- Browser tabs are first-class tabs. `⌘⇧B` opens a blank one in its own split.
- Full chrome: back/forward, reload/stop, an address bar taking URLs or
  searches, copy URL, open in the system browser and DevTools.
- While focused: `⌘L` focuses the address bar, `⌘R` reloads, and `⌘+` / `⌘-` /
  `⌘0` zoom.
- `target="_blank"` links open a new clash tab.

**How links open** is one setting, *ask* (default), *in clash* or *system
browser*. It applies to every link clash opens: terminal URLs, PR buttons and
chips, listening ports, and links in rendered plans and reviews. A link opened
in clash goes to a new split beside the current session. Non-web links
(`mailto:`, `tel:`, `file:`) always go to the system.

### Browser sign-ins

Every browser tab shares one **persistent** store (a named WebKit data store,
`browser_signins::STORE`), so a site you sign in to in clash stays signed in
across launches. *Settings → General → Sign-ins in clash's browser* can also
bring in the sign-ins of **your default browser** — Chrome, Brave, Edge, Arc,
Vivaldi or Chromium (Safari's and Firefox's are not readable). Both are macOS
only: elsewhere the setting is disabled and says so, and the store is the
webview's default:

- **Off** (default): only the sign-ins you make in clash.
- **From my browser, at each launch**: the first browser tab of a launch opens
  blank, takes that browser's cookies changed since the last import (all of
  them the first time), then loads its page — signed in. A toast says how
  many came in.
- **Import now** brings every one of them in, whatever the setting says.

clash reads a copy of the browser's cookie database from its last-used
profile and decrypts the values with the key that browser keeps in your
Keychain (`<Browser> Safe Storage`): macOS asks you the first time, and
*Always Allow* makes later imports silent. Expired cookies are skipped. The
cookies then live in clash's WebKit store like any it set itself; nothing
else keeps a copy (`infrastructure::browser_signins`, the desktop side in
`gui/src-tauri/src/browser_signins.rs`).

### Design mode

**◎** in a browser tab's chrome lets you point at the thing you want changed
instead of describing it. Hover outlines an element, a click picks it, Esc
(or ◎ again) cancels; nothing on the page reacts while you pick. A dialog then
takes a note ("make it match the secondary buttons"), the session it goes to
— any running session with an open terminal, the visible ones first — and
shows the exact message: your note, then the element's selector, size, the
elements it sits in, its text, its computed styles (defaults left out) and its HTML.
*Paste into session* pastes it into that session's input **without pressing
Enter**, so you read it there and send it; *Copy* puts it on the clipboard.
macOS only.

The page is untrusted, so everything it answers is treated as data:

- The picker (`gui/src-tauri/src/design_pick.js`) is injected with a fresh
  random key and its answer read back by clash (`page_js::call`), never
  posted by the page; a page cannot forge a pick without guessing the key, and a pick it
  forged would still only fill your dialog.
- `application::design_pick` keeps a fixed shape: control characters are
  stripped (no escape sequence can end the bracketed paste and type
  keystrokes), each field is capped (HTML at 6,000 characters, marked
  *(cut)*), only the listed styles are kept, and only `http`, `https` and
  `file` URLs are named.
- The message says the element's content comes from the page and is data,
  not instructions, and fences the HTML with more backticks than the page
  used, so the page cannot close the fence.

### Agents in the browser

Any agent session, on any agent CLI, can use a browser the way a person
does: open a page, read it, click, fill a form, press keys, take a
screenshot, run a script, read the console. It does it with `clash browser`,
one shell command per step, so every harness can, and the `clash-browser`
skill (installed for every agent CLI) teaches it the commands. The browser is
**your Chrome** when one is installed — Chrome, Brave, Edge, Chromium or
Vivaldi, driven like Claude in Chrome but with no extension (see *In your
Chrome* below) — else clash's own browser tabs. Settings → General → *Agents in the
browser* holds every setting below, in three rows: *Let agents use a browser*
(who may), *Browser they use* (where) and *Tools in each agent* (which tools
each agent CLI gets).
*Browser they use* is one choice over two settings: *Your Chrome, your
everyday profile*, *Your Chrome, a profile for agents* or *clash's own tabs*
(`browser.engine`: `auto`, `chrome`, `clash`, with `browser.chrome_profile`;
`auto`, the default, reads as your Chrome). It
works on macOS and Linux, through the desktop app: `clash browser` talks to
the running app, which asks you and drives the browser.

```sh
clash browser tabs                 # the tabs; which one you are looking at
clash browser open localhost:3000  # a new tab, in the background
clash browser read                 # headings, links, buttons, fields — each with a ref
clash browser click 12             # a ref, a CSS selector, or --at X,Y
clash browser fill 7 "me@x.io"     # a field, a <select> option, a checkbox (true/false)
clash browser type "text"          # where the focus is
clash browser key Enter            # Tab, Escape, ArrowDown, Meta+a…
clash browser scroll bottom        # down, up, top, bottom, or an element
clash browser wait --text Saved    # --gone, --selector, --url; --timeout (10 s, at most 60)
clash browser text [ref]           # the page's text
clash browser find sign in         # elements whose name or text has these words
clash browser screenshot [--out f] # a PNG, one pixel per page pixel; prints its path
clash browser eval "document.title"
clash browser console --errors     # since the page loaded
clash browser goto | back | forward | reload | close
```

Every command takes `--tab N` and `--json`. Without `--tab`, it acts on the
tab the session used last, else the newest one it opened, else the one in
your focused pane, else the only tab there is. An action prints what it did,
and where the tab is now when the page moved (a submitted form, a followed
link). Refs come from the latest `read` or `find` and last until the page
navigates.

**Who may use it** is *Let agents use a browser*
(`browser.agents`): *Ask once per session* (default), *Always* or *Never*.
Asking shows a dialog naming the session; *Allow this session* lasts until
clash quits, *Allow every session* switches the setting to *Always*, and a no
(or two minutes without an answer) refuses that session for two minutes
before it may ask again. The command waits for your answer. A command from
outside clash's sessions (no `CLASH_SESSION_ID`) is asked about the same way.

**What it can touch.** The tabs are yours and signed in to your sites (the
shared store above), which is the point — and why the dialog asks. A tab an
agent opens goes to its session's workspace in the background, never
stealing focus, and is that session's: it may close it. Your tabs it may
use, never close. While an agent acts on a tab, its chrome says
**◉ <session> is using this tab** for a minute.

How it works: `clash browser` sends one JSON line to the desktop app over a
Unix socket (`<data dir>/clash/browser-<pid>.sock`, owner-only) and prints the
answer; the newest running app answers. The app asks the frontend for what
only it knows (the tabs, a new tab, a tab not shown yet — created out of
sight, closing, the dialog), then runs the step in the tab:

- Reading and acting run in WebKit's **isolated script world**
  (`gui/src-tauri/src/browser_agent.js`): the tools share the page's DOM but
  not its scripts, so a page can neither see them nor change what they
  report. Clicks are the pointer and mouse events a click makes, typing goes
  through the editing commands a keyboard uses, so frameworks see real input
  events. `eval` runs in the page's own world, where its variables are.
- The console is a ring every browser tab keeps from the start of each page
  (`browser_console.js`, 200 entries); a page loaded before clash had it says
  so — reload it.
- Screenshots are WebKit's snapshot of the tab, scaled to the page's width in
  CSS pixels, written by the CLI to `--out` or `~/.clash/browser-shots/`
  (the newest 50 are kept). A tab nobody has looked at still has a picture.
- Everything a page answers is untrusted: `application::browser_agent`
  strips control characters, caps names, values, text (50,000 characters)
  and outlines (400 elements), and the skill tells the agent that page
  content is data, never instructions. Requests are capped too (scripts and
  text at 64 KB, URLs limited to `http(s)` and `about:blank`).

The pieces: the CLI and the protocol in `src/main.rs` (`clash browser`),
`application::browser_agent` (pure: requests, checks, the permission rule,
the tab choice, the answers as text) and `infrastructure::browser_agent`
(the socket round trip, saving screenshots); the app side in
`gui/src-tauri/src/browser_agent.rs` and `page_js.rs` (scripts and snapshots
on both WebKits); the frontend in `gui/dist/browser-agent.js` (pure) and
`gui/dist/app/browser-agent.js`.

#### Browser tools in every agent

Besides the `clash browser` commands, an agent can have the browser as
**native tools** — the way Claude in Chrome gives Claude Code its own. Two
MCP servers provide them, and *Tools in each agent* picks one per installed
agent CLI:

- **clash's tools** — `clash browser mcp`, clash's own server: the
  same commands as tools (`tabs`, `open`, `navigate`, `back`, `forward`,
  `reload`, `close`, `read_page`, `get_text`, `find`, `click`, `fill`,
  `type`, `key`, `scroll`, `wait`, `screenshot` — the picture itself —,
  `javascript`, `console`). It drives your Chrome or clash's tabs like the
  commands do, with the same permission dialog, and needs **nothing else**:
  no Claude Code, no claude.ai account, no extension.
- **Claude in Chrome** — Claude Code's own `claude --claude-in-chrome-mcp`,
  the Claude in Chrome extension's 20 tools. It needs what Claude in Chrome
  needs: Claude Code installed, the extension running in Chrome, and
  claude.ai signed in with the same account; without Claude Code the choice
  is greyed with the reason.

Picking one lists that server where the CLI reads its MCP servers and takes
the other out: **OMP** — an entry in its user-level `~/.omp/agent/mcp.json`
(the rest of the file kept; a file that is not JSON is left alone and the
choice says so); **Hermes** — its own `hermes mcp add|remove`, since clash
never edits Hermes's config; **Claude Code** — Claude in Chrome is built in
and stays, and clash's tools can come on top (`claude mcp add -s user`).
*None* removes both. New sessions of that CLI get the tools; an open Hermes
session picks them up with `/reload-mcp`. The server is called with the
session's own `CLASH_SESSION_ID`, so permissions and tab ownership are the
session's, as with the commands.

Each CLI is three `Runtime` methods (`mcp_state`, `add_mcp`, `remove_mcp`,
`docs/harnesses.md`); the choice, the plan that reaches it and the
`mcp.json` edits are the pure `application::agent_browser`, the glue
`infrastructure::agent_browser`, the server `application::browser_mcp`
(tools, call → request, answer → content) and `infrastructure::browser_mcp`
(the stdio loop).

#### In your Chrome

With `browser.engine` on your Chrome, clash drives it over Chrome's own
DevTools protocol — one websocket for the whole app, a session per tab — so
nothing is installed in the browser. Pages behave exactly as in your
browsing: your VPN, Google sign-in, your extensions. The same page tools run
in an isolated world of each page (`Page.createIsolatedWorld`), the console
ring is added to every page the agent touches, and screenshots are Chrome's
(a tab in the background is brought to the front when it draws nothing).

*Browser they use* picks which (`browser.chrome_profile`):

- **Your everyday profile** (default): agents use your tabs and sign-ins.
  Chrome only lets a program in once you turn its remote debugging on, at
  `chrome://inspect/#remote-debugging` (*Turn on in Chrome…*, shown under this choice only, opens it), and
  then asks you to allow the connection. clash finds the port in the
  browser's `DevToolsActivePort` file; until it is on, `clash browser` says
  how to turn it on.
- **A profile for agents**: clash starts your browser on
  `~/.clash/chrome-profile` with a debugging port of its own and drives that
  window; sign in there once. The window stays open when clash quits, and the
  next launch reconnects to it.

Tabs an agent opens are background tabs of your browser, the session's own
(it may close them); your tabs it may use, never close. Tab ids are short
numbers clash keeps while it runs. The DevTools port listens on
`127.0.0.1` only. The pieces: `application::browser_chrome` (pure: the
engine and profile settings, the browsers looked for, the port file, the
separate profile's arguments, the tab list) and `gui/src-tauri/src/chrome.rs`
(the connection, sessions, worlds, launching).

## Files

The **Files** panel (`⌘E`, or the folder button in the topbar) is a file
explorer docked to the right of the panes.

- **Root**: it shows the focused session's folder and follows you as you switch
  sessions. The pin button pins the current folder; the folder button shows any
  other one (pinned). Click the folder name to reveal it in Finder.
- **Tree**: folders load as you expand them and remember what was open per
  folder. Each file's icon says what it is (code, markup, data, docs, images,
  scripts, tests, lockfiles, config, git files), tinted by kind. Git-ignored
  files are hidden (the eye button shows them, dimmed), `.git` never appears,
  and the panel refreshes every few seconds while it is open.
- **Changed files only** (the commit button): the tree becomes a flat list of
  what git reports as changed, each with its folder. A click opens that file's
  changes in the [diff viewer](#diff-viewer), like IntelliJ's *Local Changes*.
  The **±** button opens the diff viewer for the whole folder.
- **Git status**: the header shows the branch and ahead/behind counts. Files are
  marked **M**odified, **A**dded, **D**eleted, **R**enamed, **U**ntracked or
  **!** (conflict), and a collapsed folder holding changes shows `•`.
- **Find** (`⌘P`, or type in the filter box): fuzzy search over every file git
  knows about (tracked and untracked, not ignored); outside a repository it
  walks the folder, skipping dot-folders and `node_modules`/`target`-style
  trees. Matched letters are highlighted.
- **Search in files** (`⇧⌘F`, or the magnifier beside the box): the box looks
  inside the files instead of at their names, over the same files *Find*
  covers. Plain text, at least two characters; lower-case matches any case
  (ASCII letters) unless **Aa** is on, and **ab** keeps whole words only.
  Results are grouped by file, the match marked on its line; a click opens
  the line in the editor with the match selected. Pressed in the editor,
  `⇧⌘F` searches for the selected text. Binary files and files over 2 MB are
  skipped, a file lists at most 200 lines and a search 500 results (the
  summary says when the list was cut). The results are not refreshed by the
  panel's poll: search again to see new ones.
- **Keyboard**: `↑`/`↓` move, `→`/`←` open and close a folder, `↵` opens,
  `⌥↵` mentions the file in the session, `Esc` clears the box, then leaves
  the search.
- **File tabs**: clicking a file opens it in a pane beside the session. A
  text file opens **in the editor**, Markdown opens rendered (mermaid
  included, fenced code coloured by language) with *Edit* for its text, and
  images are shown. Binary files and text over 2 MB are not opened.
  - Clicking another file replaces the tab (its title is in *italics*) until
    it is kept: double-click, `↵`, *Keep*, or typing in it.
  - **The editor** has syntax colours, line numbers, the caret's line and the
    bracket pair beside it marked, and a footer with the position, the
    selection, the indentation and the line endings. `⌘S` saves, `⌘Z` /
    `⇧⌘Z` undo and redo, `Tab` / `⇧Tab` indent (in the file's own step: tabs,
    or its number of spaces) and `↵` keeps the indentation. Brackets and
    quotes close themselves, wrap a selection, and are stepped over when
    typed again; `⌫` in a line's indentation goes back one step. `⌘/`
    comments or uncomments the selected lines in the file's language,
    `⌥↑` / `⌥↓` move them, `⇧⌘D` duplicates the line or the selection and
    `⇧⌘K` deletes the lines.
  - `⌘F` finds (smart case: lower-case matches any case; every match is
    marked), `↵` / `⌘G` and `⇧↵` / `⇧⌘G` step through the matches, and the
    second box replaces: `↵` there (or *Replace*) replaces the selected match
    and moves on, *All* replaces every match in one undo step. `Esc` closes
    the bar. `⌘L` goes to a line (`42` or `42:7`).
  - **Go to definition**: `⌘`-click a name (`Ctrl`-click off the Mac), or
    `F12` with the caret in it. One declaration elsewhere is a jump; several
    are listed in Files; on the declaration itself, its uses are listed.
    `⌃-` or the toolbar's arrow goes back. It is a search, not a language
    server: a declaration is a line where the name follows a declaring word
    (`fn`, `def`, `class`, `func`, `function`, `struct`, `type`, `const`,
    `let`…), is a method or function signature (`name(…) {`), or is assigned
    at the start of a line. It knows no scopes, imports or types, so a name
    declared in several places lists them all, the clicked file's first.
  - The tab shows `●` while there are unsaved changes and asks before it
    closes. With nothing unsaved it follows the file on disk (an agent wrote
    it, say). A save never replaces a file that changed on disk since it was
    read without asking: overwrite, or reload and lose your edits. The file
    keeps its line endings and permissions. Text only: no binary files,
    nothing over 2 MB, nothing that is not UTF-8.
  - **Annotate** (git blame) adds a gutter naming who last changed each line
    and when, the commit named where its run of lines starts and tinted by
    age (uncommitted lines in green). Click a line's commit to open it.
- **Actions** (right-click a row, or the file tab's toolbar): *Mention in
  session* types `@path` into the session (relative to its folder), *Show
  changes* (the file's or folder's diff), *Show history* (the commits that
  touched the file, each with its diff), *Annotate*,
  *Open in editor…* (the scratch editor picker), copy the absolute or relative path or the name,
  reveal in Finder, and for folders *New terminal here* and *Show as root*.
  Dragging a row into a terminal types its path.

## Conversation and subagents

A session's transcript reads as turns, the same way a keeper's runs are read
(`application::activity::parse_transcript`), but whole: every text the agent
wrote, every question it asked and every tool call. The session's own tab shows
it as its **Conversation** face, which is also where you **talk to the
session** (*Composer*, below); the Inspector's ⛭ **Subagents** button opens its
subagents as a tab.

### Terminal or conversation

A session tab has two faces over the one session: the agent's **terminal** and
clash's **conversation**. Switch at any time, in either direction, from the
Inspector's *Terminal / Conversation* switch, the *Show as conversation* /
*Show as terminal* entry of the session's and the tab's `⋯` menus (the same
menus open on right-click), the **Terminal** button in the conversation's
header, or the **Conversation** button at the terminal's top right (faint
until pointed at; `syncFaceButton` in `gui/dist/app/conversation.js`). The new-session dialog's
*Open as* picks the face a new session starts on, and remembers the last pick.

- The terminal stays attached under the conversation, so switching back shows
  it as it is, scrollback included; nothing is restarted.
- The choice is kept per session (`faces` in `gui-state.json`, model
  `FACES` / `faceOf` / `withFace` in `gui/dist/conversation.js`) and survives a
  relaunch.
- A stashed session shown as a conversation is read without being resumed; it
  starts when you send it a message or switch to its terminal.
- Wild sessions and shell terminals have a terminal only.
- The view itself is `gui/dist/conv-view.js`, shared with the phone page: it
  reaches its frontend only through the host passed to `ConvView.create`
  (`ConvView.HOST` names every function), so the desktop (`conversationView()`
  in `gui/dist/app/conversation.js`) and the phone (`remote.js`) each supply their own backend call
  and helpers. Below 520px of its own width (a split pane, a phone) the
  header and toolbar wrap and the secondary labels go.

- **Turns.** The conversation reads as a thread: your prompt is a bubble at
  the right, the agent's texts run down the left as markdown. A turn opens
  with a quiet line (its number in the whole conversation, its time, how long
  it took and how it ended: working, finished, failed, stopped). The tool
  calls between two texts are one folded chip, such as *Read 3 files · ran 2
  commands*, that opens to each call, with commands shown as code. The last
  text of a finished turn is marked as its answer. Long prompts open folded,
  and a slash command shows as a command. A message you sent while the agent
  worked is a bubble of its own inside that turn, where it went in (Claude
  Code records it as a `queued_command` attachment, not a user line). A
  compaction's summary starts no turn, a picture sent alone is a turn of its
  own, and a background task's wake-up reads *A background task
  finished: …*, never its markup.
- **Pictures.** A picture sent with a prompt shows in its bubble, and one a
  tool answered with (a screenshot, an image it read) under that tool group,
  folded or not; a click shows it at full width, another puts it back.
  Claude Code's and OMP's transcripts both carry them; Hermes keeps none. The
  turns name each picture by reference only (`images: [{ id, mime }]`, the id
  being `<line id>:<n>`, `application::activity::pictures_of`), never its
  bytes, so a poll stays small; the view reads each one once it scrolls into
  sight through `get_session_image` (`infrastructure::activity::picture`, from
  the same 8 MB the turns come from, PNG/JPEG/GIF/WebP, 12 MB at most) and
  keeps the last 60 it read for the page's life. A picture older than what
  clash reads says *no longer read*.
- **Which transcript.** A `/clear` or a resume moves a live session to a new
  transcript while its row keeps the id its PTY started under, so the view
  reads, of every id the session's registry entry answers to, the transcript
  written last (`current_conversation`); its subagents are read from that
  conversation too.
- **Agent text is untrusted.** The desktop renders it without images, media,
  SVG, inline styles, ids or the app's classes (`renderMarkdown`'s `agent`
  option, `AGENT_MD`): a reply may carry what a page or file told the agent to
  write, and an image is a URL fetched with no click. The phone's renderer
  forbids the same.
- **Header.** How many turns there are, the tool calls, the files changed, the
  failures and the time span. *Expand all steps* opens every group.
  **Follow** keeps the newest turn in view as it grows; scrolling up stops
  following and scrolling back to the end starts again. The rail's **🔍**
  folds this bar away and brings it back with the search focused (Esc in an
  empty search folds it too); folding empties the search, so no turn stays
  hidden by a filter off screen, and the choice holds for the conversations
  opened after it. The phone page opens with it folded (`tools: "hidden"`);
  a subagent's thread, which has no rail, always shows it.
- **Outline.** A slim rail down the thread's right edge, one segment per turn
  (`convOutline`), so the head holds only the title and the reading tools. A
  segment is as tall as the work its turn took (the log
  of its tool calls, so a long turn reads as long without crushing the
  rest), red when it failed and blue while it works; the rail is filled down
  to the turn on screen, so it also says how far through the conversation
  you are — the last turn once the thread is at its end. Pointing at a
  segment shows its turn (prompt, start time, tool calls, duration) and a
  click jumps to it. **≡** lists the turns by prompt; a row jumps and closes
  the list. Away from the end, **⤓** at its foot goes back to the newest turn
  and follows it. A search dims the segments of the turns it hides. Same on the
  phone.
- **Search.** A turn stays only if it holds every word, in its prompt, a
  text or a step. Enter goes to the next match and ⇧Enter to the previous one.
- **Paging.** The newest 30 turns come first, and *Show earlier turns* adds 30
  more each time. A transcript past 8 MB is read from its end, and a line
  above the first turn says the older turns are not read.
- **Live.** While it is on screen, an open tab keeps one read open that the
  backend answers the moment the transcript changes: `get_session_turns`
  takes the stamp the tab holds and `waitMs` (`TURNS_HOLD_MS`, 2.5 s; 5 s at
  most, `MAX_TURNS_WAIT_MS`), and `wait_for_turns` looks at the file's size
  and time every 50 ms, asking every half second which file is the
  conversation's (a `/clear` moves it). A line therefore shows within tens of
  milliseconds of the agent writing it, as fast as the terminal, and the read
  is made again at once (`convHold`, `holdAgain`); a quick answer with nothing
  new (an error, a backend that does not wait) falls back to the tick's pace,
  every second while its session works or a prompt you sent is not in it yet
  and every 2.5 s otherwise. A read that finds the stamp current answers the
  caps alone, so a quiet session costs no repaint, and only the cards that
  changed are rebuilt. A fresh or a wider read (*Show earlier turns*) never
  waits behind a held one, and a held read's answer older than what is
  painted is dropped. A turn that starts or ends asks for the session list
  at once (`turnMoved`), so the composer's state follows the transcript, not
  the next refresh. A conversation with no file (Hermes) is held a second at
  most. Closing the tab stops it.
- **When a turn is over.** A turn ends with the agent's last reply, an
  interruption, or one of the lines Claude Code writes only once a turn is
  over (`turn_duration`, the `away_summary` recap, an automatic continue that
  gave up). A turn the transcript still leaves open stops reading as working
  once the session sits at its prompt — clash saw the agent's input box with
  no turn running (`Session.at_prompt`) — and the turn wrote nothing for 15 s
  (`turnLive`): what the terminal shows wins over a transcript that never said
  the turn ended (a prompt nothing answered, a notification the agent let pass).
- **Subagents.** The calls that started subagents stand in a block of their
  own in the turn, never folded: one row per subagent with how it stands
  (starting, working, finished, failed, stopped), its description, type and
  model, the line it is on and its tool calls and time. A row is linked to
  its subagent by the call's id, which the subagent's `.meta.json` records as
  `toolUseId`, and a click opens it. While one works the cards are read again
  every 3 s (`CARDS_EVERY_MS`) even though the session's own transcript stands
  still (the held read then lasts half that), so a subagent that
  works on after its turn ended still shows: the head then says *A subagent
  is working*. The Subagents tab
  lists them, working first and then newest, with their type, model, task,
  last line, tool calls and duration (`get_subagent_cards`). The one you pick
  is read in full beside the list, with the same turn view. Below 900 px the
  list stacks above it.

Hermes keeps no transcript file, so its conversation is built from its
messages: one turn per prompt, with no tool calls.

### Composer

The conversation face (not a Subagents tab) ends in a composer, for Claude Code,
OMP and Hermes alike. Its pure model is `gui/dist/composer.js`
(`gui/tests/composer.test.js`); the *Composer* part of the *Conversation view*
section of `gui/dist/app/conversation.js` wires it (`gui/tests/conversation_smoke.test.js`).

- **Field.** It grows with its text. ↵ and ⌘↵ send, ⇧↵ is a new line, and ⌥↵
  sends the other way (see *Send modes*). The draft and the prompts you sent
  are kept per session for as long as the app runs, across a rebuilt or
  reopened tab. **↑** on the first line brings back the previous prompts and
  **↓** on the last line walks forward to your draft.
- **Slash palette.** `/` at the start of the message lists the session's
  commands (`conversation_commands`: built-in, skills, project and user ones),
  best fit first. ↑/↓ choose, Tab or ↵ complete, Esc closes it until you type
  a new word. A command nobody lists is sent as typed.
- **@ mentions.** `@` after a space searches the session's folder with the
  Files panel's fuzzy finder (`explorer_find`) and types `@path`.
- **Attachments.** Dropping files on the tab, pasting them (⌘V of a
  screenshot, an image copied from a page or files copied in Finder) or
  picking them with the toolbar's paperclip attaches them to the message: a chip above the field for each — an image's
  picture, else the file's icon and name — taken off by its ✕, or by ⌫ in an
  empty field; at most ten. Sending puts their paths ahead of the text, the
  way a drop on the agent's terminal types them, so Claude Code reads an image
  path as the image (`droppedPaths`: the real path, else a copy stored by
  `save_dropped_file`). clash's own ⌘V reads the clipboard as text, so in this
  field it first asks `clipboard_files` (macOS: the pasteboard's file URLs,
  else its image saved under `<clash data>/drops/` as `clipboard.png`; text
  wins over an image, so a copied paragraph still pastes as words). On Linux,
  Ctrl+V is the page's own paste, which carries the files itself. On the
  phone page a pasted or picked file is sent to the desktop (`/upload`, see
  `docs/remote.md`) and attached by the path it is kept at there.
- **The card.** The field lives in one elevated card docked under the thread
  (`--bg-raised`, `--shadow-*`). Like every view tab, the thread and the card fill
  the tab's width; only their side padding grows with it. The thread fades under
  the card, with no border. Its toolbar holds the agent chip (the agent's glyph
  and name), the model when known, the mode button, the state when the thread
  cannot show it (*State* below) and the one round button. The card's ring takes the state's colour while the field has focus
  (accent when idle, blue while it works, the *prompting* colour for a question,
  red for an error), chosen by `composeTone`.
- **One round button.** It says what ↵ does, as an icon with the words as its
  label (`primaryAction`):
  - idle at its prompt: **Send** (an arrow);
  - working: with text in the field, **Send** where the agent takes typed text
    mid-turn (Claude Code: the message goes in now, as typing in its terminal
    does, and the agent reads it at its next step) and **Queue** elsewhere; a
    square **Stop** while it is empty (it sends the agent's interrupt key, `stopTitle`; where a second
    press would exit the agent, Stop stays disabled for the guard window the
    backend reports). Enter in an
    empty field never stops anything, and right after a send (and while the
    pointer is still on the button) it stays a disabled arrow for 1.5 s
    (`stopArmed`), so a second click meant to send cannot interrupt the turn it
    started. With a draft typed, a small **Stop** beside the button keeps the
    interrupt reachable, and Esc in an empty field sends it too (`stopControl`
    decides all three). The other choice sits beside it while there is text
    (⌥↵): **Queue** on Claude Code, which holds the message until the session
    is idle, and **Interject now** on Hermes, which sends it into the turn
    under way through `/steer` (`sendMode`, `altTitle`);
  - stashed or ended: **Resume and send**, which wakes the session with your
    message;
  - a question on screen: sending is blocked until you answer it.

  One of the console's own commands (`/usage`, `/model opus`, anything its
  built-in list names: `conversation_input::console_command`) is answered by
  the CLI, not the agent, so it never waits for the turn to end where the
  console runs its commands mid-turn (`AgentConsole::commands_mid_turn`):
  `conversation_input::hurry` sends it at once, as the terminal does, instead
  of queueing it — typed on Claude Code, pasted and submitted on OMP, whose
  editor runs a built-in command on submit even while it works (its model and
  effort switches count, listed or not). Hermes queues it.
  A queued prompt waits at the end of the thread as a dashed bubble,
  cancelable, and goes in through the prompt queue when the session is next
  idle. A prompt that went in shows at once as a bubble until the transcript
  holds it (marked *not in the transcript yet* after 30 s, dropped after two
  minutes; a slash command's goes after 8 s, since `/clear` or `/cost` start
  no turn). A failed send keeps your text.
- **Question card.** While a dialog is up, the tab reads the session's
  screen every second (`conversation_screen`). A dialog is up when the session
  is *Prompting*, or when the newest turn stands on a question the agent asked
  (`awaitsAnswer`): no Claude Code hook reports an agent's own question, so the
  screen is asked, and a question found there puts the composer in its
  question state whatever the status says. The tab shows the question in a card
  above the field, one button per numbered option with a large keycap. No
  option leads: the first is often the one to approve, and the card's status
  border already says it needs you. Pressing the number answers too, but only while no text field
  has the keyboard (the card or one of its buttons has it, or nothing does).
  A question appearing never moves the focus, so a digit typed in the composer
  is text; the card's hint says so (*Click a choice, or Shift+Tab to the card
  and press 1–3* while the composer has the keyboard, *Press 1–3 to answer*
  otherwise; `questionKey` and `questionHint` are one rule). The card is cleared before
  the key goes out and key auto-repeat is ignored, so a double tap answers
  once, and the key carries the question the card showed: a changed screen
  refuses it (`screen-changed:`) and the card is read again. Nothing is ever
  answered for you. When the options cannot be read it says so
  and offers *Open session*.

  The card answers every shape of the dialog, read by `screen_prompt` with
  the agent's `AgentConsole::dialog` (`DialogShape`: selection markers, which
  label is the typed option, the footer words for several questions and for a
  cursor inside the typed option, the mark the question's line starts with,
  and whether Enter confirms a checkbox list from any row). An option's
  wrapped rest is read under its label, or two columns past the row's own
  start, where Hermes puts it. Hermes draws its questions in a box —
  `▸ question`, the options with the ticks before the numbers in a
  multi-select, an *Other* row that takes text (known by its word in every
  language Hermes ships) — and its dangerous-command approval as a numbered
  list; the card reads both:

  | On screen | On the card | What is written |
  |---|---|---|
  | An option, with its description rows | A button: keycap, label, description | Its digit |
  | A checkbox option (`[✔]` / `[ ]`) | The same button with a tick; the card stays up | Its digit, which toggles |
  | The option that takes text (*Type something…*, Hermes' *Other*) | A field with *Answer* (*Add* in a checkbox list); Enter sends | Its digit, the text as one line, Enter. A ticked one is reached with the arrows instead: its digit would untick it. In a list Enter confirms (Hermes): ticked if it is not, Enter, the text, Enter |
  | The row under a checkbox list (*Submit*, *Next*) | A primary button with that label | ↓ from the cursor to that row, Enter |
  | A checkbox list with no such row (Hermes) | *Submit* | Enter |
  | Several questions (`←/→ to switch`) | *‹ Back*, and *Next ›* when no row confirms | ← or → |
  | The review step (*Submit answers* / *Cancel*) | Its answers, then the two buttons | Its digit |

  Everything but a plain digit is one command, `conversation_dialog(sessionId,
  op, shown)`, planned by the pure `conversation_input::dialog_plan`: like a
  digit it acts only on the dialog the card showed, and the keys are written
  one at a time, 120 ms apart, because the dialog reads a chunk as one input.
  While the cursor is inside the typed option keys are text, so a digit or a
  step is preceded by ↑ (`key_writes`). After each action the screen is read
  again (`DIALOG_SETTLE_MS`); a tick or a step keeps the card, an answer
  clears it.
- **Welcome.** A session with no turn yet shows its agent's mark, *What should
  <agent> do?* and four openings (`welcomeView`). An opening fills the field and
  never sends. With no turn and nothing on its way the outline, the search and
  the follow controls are hidden (`headView`), so the welcome has the whole
  width; the first prompt brings them back.
- **Messages.** Each assistant turn starts with the agent's glyph (in
  `AGENT_CAPS`: ✻ Claude Code, Ω OMP, ☿ Hermes), your prompts are bubbles, and
  a new turn, step or bubble fades in once: it is keyed on the node being new
  (`newKeys`), so a repaint of the same turn never replays it, and
  *Show earlier turns* paints still. Motion stops under `prefers-reduced-motion`.
  The *Working…* line shimmers while the agent works.
- **State.** The thread says what the session is doing: while the agent works,
  a *Working…* line with the time and the step under way ends it, a question
  is its own card, and the last answer means it waits for you. The toolbar adds
  a word only where the thread cannot say it: *Asleep: sending resumes it*,
  *Stopped with an error*, *Session ended* (`stripView`).
- **Off.** The field is disabled, with the reason above it, when the session
  is no longer listed or is a shell terminal.
- **Per agent.** What differs between Claude Code, OMP and Hermes is one
  descriptor, `AgentConsole` in `application::agent_console`, which the
  composer reads as the backend reports it (the `caps` of every
  `get_session_turns` reply) and never
  mirrors: whether it takes a prompt while it works and how (`interjectVia` is
  `type` for Claude Code, where ↵ then sends into the turn, `command` for
  Hermes's `/steer`, behind *Interject now*, none for OMP), a
  what switches its mode (`mode`, the **mode chip** in the toolbar: a key or a
  command, and the `chord` that runs it from the field — Claude Code's
  Shift+Tab cycles its modes, OMP's Alt+Shift+P toggles plan mode, and Hermes'
  `/yolo`, which its chat CLI binds to no key, borrows Shift+Tab),
  the command that switches its model (`modelSwitch`, the **model chip**, below),
  the command that sets its reasoning effort and the levels it takes
  (`effortSwitch`, the **effort chip**, below),
  the key that interrupts it (Stop: Esc, or Ctrl+C for Hermes, whose Stop then
  waits out the second-press window) and the commands of its `/` menu, which
  the backend lists whole. A control an agent lacks is hidden, and until the
  caps arrive Stop, Mode and Interject are not offered. Even the agent's mark
  (✻ Claude Code, Ω OMP, ☿ Hermes) is its harness's (`Harness::glyph`), read
  from the agent registry (`agents.js`).
- **The model chip.** The toolbar's model name is a button where the agent
  has a model command, and every agent does: Claude Code, OMP and Hermes all
  take the model after `/model`. The chip opens a menu of the agent's models
  (`conversation_models`, the list the keeper editor offers: OMP's from
  `omp models --json`), the session's own marked *current*, and a pick sends
  `/model <id>`, at once at an idle prompt or mid-turn on Claude Code and OMP
  (`hurry`), queued otherwise (Hermes mid-turn); a toast says which. The effort
  chip sends the same way. The switch is not a
  message: the command the chip sent and the turn the CLI records for it are
  left out of the thread (`silentAdd`/`withoutSilent` in `composer.js`), as
  in the terminal, where the switch only changes the model shown — the chip
  says the new one. The same holds for the effort chip. The switch never leaves the conversation: OMP's bare
  `/model` would open its own picker in the terminal, so the chip never sends
  it. The text is composed by the pure `modelCommand` in `composer.js`, which
  sends nothing for a value that is not one plain token. A long list comes by
  provider with a filter field on top ([Choosing a model](#choosing-a-model)).
  The chip names the model the way the terminal does, by its name (*Opus
  5.5*), and follows the same things: the pure `activity::latest_model` reads
  the newest of a switch's output (`Set model to …` / `Kept model as …`,
  typed in the terminal or sent by the chip), OMP's `model_change` line,
  Claude Code's `model` attachment and the last answer's model (OMP's as
  `provider/model`, its selector), so a switch shows before the next answer.
  OMP's chip uses the model's own name from OMP's model list once it was
  read (`model_catalog::omp_label`). Hermes writes no transcript: its chip
  reads the model and provider of the conversation's live row in its store
  (`hermes::session_model`, as `provider:model`), which its `/model`
  rewrites, and the model is part of its stamp so a switch is read at once.
  The menu marks the session's model alone when it is listed (`modelRows`;
  a colon inside an id, as in Bedrock's `…-v1:0`, names no provider). A Claude Code session with none of them yet (nothing sent) shows
  the model it started on (`Runtime::launch_model`): `--model` on its
  command line, else `ANTHROPIC_MODEL`, else the `model` of its settings
  (`.claude/settings.local.json`, `.claude/settings.json`, then
  `~/.claude/settings.json`).
- **The effort chip.** Beside the model chip, *Effort: high* names the
  reasoning effort the session runs at, as its transcript last records it
  (Claude Code's `output_config.effort` on each request, OMP's thinking-level
  changes; Hermes records none, so its chip just says *Effort*). It opens a
  menu of the agent's levels, the current one marked, and a pick sends the
  agent's own command with that level, at once at an idle prompt and queued
  otherwise: `/effort low|medium|high|xhigh|max|auto` for Claude Code,
  `/effort off|minimal|low|medium|high|xhigh|max|auto` for OMP (its thinking
  level), `/reasoning none|minimal|low|medium|high|xhigh|max|ultra` for Hermes
  (this session only). The bare command, which opens a picker in the
  terminal, is never sent (`effortCommand` in `composer.js`).
- **Other processes.** `caps.blocked` says what the session refuses: `foreign`
  (another process owns it, a *Wild* row) takes no input of ours: the field is
  off and says to take it over first, and Stop and Mode are hidden. `stopped`
  (no live PTY) still takes a message, which wakes it, but no key, so Stop and
  Mode are hidden there too.
- **Refusals.** A failed send, key or stop is a toast in the backend's words,
  never a modal. The frontend knows exactly the backend's prefixes (`empty`,
  `too-long`, `prompting`, `busy`, `foreign`, `stopped`, `unknown`,
  `queue-full`, `screen-changed`, `stop-again`; `REFUSALS`, pinned by a test
  that reads `application::conversation_input`).

### Prompting

The conversation face can prompt its session, for Claude Code, OMP and Hermes
alike, with no terminal attached. Every write goes through the daemon's control
connection, the same one the phone types through (`write_session_input`), and
a message is data, not keystrokes: it is cleaned once (`conversation_input::prepare`
strips control bytes and trims, the queue's own `sanitize`) and delivered as a
bracketed paste plus one Enter, so a newline stays a newline and an `ESC[201~`
inside the text cannot end the paste.

- **`conversation_send(sessionId, text, when)`** answers `sent`, `queued` or
  `started`, with how many follow-ups now wait. The pure `decide` picks, from
  the session's row (running, source, status, agent), what is already queued and
  `when` (`auto` or `now`):

  | The session | `auto` | `now` |
  |---|---|---|
  | at its prompt (`Waiting`) for two samples in a row, nothing queued | pasted now | pasted now |
  | at its prompt for one sample, nothing queued | queued | pasted now |
  | at its prompt with follow-ups already queued | queued behind them | queued behind them |
  | working (`Starting`, `Running`, `Thinking`) | queued, delivered by the prompt queue's drain | while `Running` or `Thinking`, pasted as the agent's console takes it (below); where it takes none, refused `busy:` |
  | a numbered question on screen (`Prompting`) | refused `prompting:` | refused `prompting:` |
  | stashed (not running) | started in the daemon (`start_in_daemon`), then queued | the same |
  | a process outside clash (wild, external) | refused `foreign:` | refused `foreign:` |
  | running, but the daemon did not answer this refresh | refused `busy:` | refused `busy:` |

  A status sampled within 1.5 s after clash's own write counts for nothing
  (`InputLog::wrote_since`): a second message sent right behind one is queued,
  not pasted into the turn the first started. Before a paste the daemon is
  asked whether the process is alive (`stopped:` when it is not; the daemon
  takes input for a dead process silently), and a stashed session whose old
  process is still going down is refused `busy:` instead of queued for nobody.

  The list is a poll old, so a paste (and an interjection) is preceded by a
  screen read made just before the write. A numbered list is a question only
  with a dialog's shape (`screen_prompt`, shared with the phone): an option
  carries the agent's selection marker (`AgentConsole::choice_markers`, `❯`
  for Claude Code and Hermes) or the row above the list ends in `?`; an answer
  that ends in a numbered list is not one. A message sent `auto` that meets a
  question waits in the queue (which delivers by status), one sent `now` is
  refused `prompting:`. The send holds the control connection from reading the
  queue to writing, and the refresh's delivery and a keeper's call
  (`KeeperHost::deliver_call`, which writes only while nothing is queued) take
  it too, so nothing overtakes an older queued message or lands in the middle
  of another write. A refusal's
  text leads with a machine prefix: `empty:`, `too-long:` (above 64 KB),
  `prompting:`, `busy:`, `foreign:`, `stopped:`, `unknown:` or `queue-full:`
  (20 follow-ups already wait; checked before a stashed session is started). A queued message is an ordinary
  queued follow-up (`list_queued_prompts` / `cancel_queued_prompt`), so it
  keeps the queue's rules: two consecutive `Waiting` samples (at least a
  second apart: refreshes run back to back are one look) — or one, when the
  agent is surely at its prompt (`Session.at_prompt`: the daemon sees its
  input box, or its status hook reported the turn over after its transcript's
  last write) — never over a question, and it is lost, not retried, if its
  write fails.
- **Sending feels instant.** The message leaves the field and shows as
  *Sending…* the moment you press Enter, and comes back to the field if the
  send is refused; a held read goes out with the send (`convHold`, see
  *Live*), so the prompt and the answer show as soon as the agent writes
  them.
- **`conversation_screen(sessionId)`** reads the numbered question on the
  screen (`screen_prompt`) once, with the screen's fingerprint and the agent's
  `mode` as its screen names it (`AgentConsole::mode_on_screen`: Claude Code's
  footer, `⏵⏵ auto mode on (shift+tab to cycle)`, or `default` when it shows
  `? for shortcuts`; OMP's status line, `🗺 Plan` or `🗺 Plan ⏸`; Hermes'
  status bar, `⚠ YOLO` or not). The composer's mode chip shows that name
  (`⇧⇥ auto mode`), read when the chip appears, when the session changes
  state and after each switch, which also says where the mode landed. The
  agent's own keys switch it from the field while the chip is shown (the
  hints under the field name them); a switch by command on a working session
  waits in the prompt queue, and the toast says so. The frontend
  polls it about once a second while the session is prompting. Refused
  `foreign:` or `stopped:` for a session with no PTY of this clash's.
- **`conversation_key(sessionId, key, shown)`** presses one named key from the
  phone's list (`key_bytes`): `1`–`9` answer a question, `esc` interrupts,
  `shift-tab` cycles Claude Code's mode, `alt-shift-p` toggles OMP's plan
  mode. Nothing else can be sent as a key.
  `shown` is the question the card displayed (the `prompt` of
  `conversation_screen`, or `null`). The pure `key_plan` checks it against the
  screen read just before the write: a digit goes only while that same
  question is still on screen (`screen-changed:`; the same question means its
  line, its options and the rows above them, `about`, so two permission
  dialogs for different commands are two questions), and any key but the
  agent's stop key waits for no question (`prompting:`), because a mode cycle
  on Claude Code's edit dialog means "allow all edits". The stop key itself is
  refused `stop-again:` inside the console's guard window after the last one
  (Hermes exits on a second Ctrl+C within two seconds). Also `foreign:`,
  `stopped:` and `unknown:` (the GUI does not list the session); a wild row is
  `foreign:`, the same check the phone's routes make (`remote::actable`).
- **`conversation_commands(sessionId)`** lists the slash commands the session's
  agent understands, as `{ name, description, source }` (`builtin`, `skill`,
  `plugin` or `command`): the agent's built-ins (from its console, below),
  then its custom commands, then its skills (`skill_catalog`). Custom commands
  exist for Claude Code only: the `.md`
  files under `~/.claude/commands/`, `<session folder>/.claude/commands/` and
  each enabled plugin's `commands/` folder; a subfolder is a namespace
  (`frontend/test.md` is `frontend:test`, a plugin's is `plugin:name`), and the
  description is the frontmatter's `description:`, else the first line.
  Built-ins are listed only where the CLI's own registry or documentation
  names them, so a command a newer release adds can be missing from the menu
  while still working when typed.

- **Caps** ride every `get_session_turns` reply, beside `turns`, `total`,
  `truncated`, `stamp` and `model`, as `caps` (`null` when the session is not
  listed): `{ label, interject, interjectVia: "type" | "command" | null,
  mode: { key, label, title } | null, stopKey, stopGuardMs: number | null,
  commandSources, blocked: "foreign" | "stopped" | null }`. The composer drives
  its controls from it and holds no per-agent behaviour of its own. `blocked`
  is session state (a take-over or a resume changes it with no transcript
  write), so a reply for a current stamp carries `{ caps }` and no `turns`;
  the tab takes the caps, repaints its composer and leaves the turns alone.
  `null` caps (session not listed) keep what the tab last had.

- **What a built-in command shows stays in the conversation.** A command such
  as `/usage`, `/context` or `/cost` is answered by the CLI, not by the agent,
  so it starts no turn. Two sources bring its answer into the thread:
  - *The transcript.* When Claude Code records what the command printed
    (`<local-command-stdout>` / `<local-command-stderr>` after its
    `<command-name>` line), `parse_transcript` makes it a finished turn: the
    command as the prompt, its text as the answer, colour codes removed. This
    holds under `TRANSCRIPT_CAPS` only; a keeper's runs (`RUN_CAPS`) never
    count a command as a run. It survives a restart, like every turn.
  - *The screen.* A panel the CLI draws on the terminal and writes nowhere
    (`/usage`, `/status`, `/config`, `/mcp`, `/help`) is read off the screen,
    one of two ways, chosen by the console (`AgentConsole::panel_rule`, told
    to the view as `caps.screenPanels`):
    - *By its rule* (Claude Code). Every panel that takes the place of the
      input box stands under a full-width `▔` rule, so `conversation_screen`
      answers `panel`: the lines under the last such rule
      (`conversation_input::screen_panel`), empty when there is none. The
      view reads the screen every two seconds while the session runs (every
      second while a panel shows, and a few times right after a built-in is
      sent), and `panelsFollow` keeps one card for it: named after the
      command just sent, else *On the terminal* — so a panel opened in the
      terminal, from the phone, or before the view was opened shows too. The
      card follows the panel while it moves (another tab of the dialog) and
      keeps the last text once it closes. Closing `/usage` makes Claude Code
      record the command with nothing but *Settings dialog dismissed*: that
      turn shows, and the card stays, moved after it (`panelsSettle`). A
      numbered question on screen is the question card's, never a panel.
    - *By difference* (consoles with no rule). `conversation_screen` carries
      the screen's text as `lines` (`conversation_input::screen_text`: 200
      lines of 400 characters at most). When the text sent names a command
      the `/` menu lists as `builtin` (`builtinCommand`; the send loads the
      list if the palette never did), the view reads the screen just before
      the send and again afterwards (every half second for six seconds, then
      every two, for two minutes), and `panelLines` keeps what the command
      added. A card read this way is dropped when the transcript tells its
      command, so nothing shows twice.

    Either way the card sits in the thread in place of a pending bubble —
    the command, *On the terminal now*, the text — with **Close**, which
    presses Esc in the session (`conversation_key`), while the panel is up;
    afterwards it says *What the terminal showed*. Cards live in the page's
    memory for the session (the last 12, `ctl.mem.panels`): they survive a
    tab switch and a repaint, not a restart of clash. All of it is pure in
    `gui/dist/composer.js`; skills and custom commands are prompts and keep
    their bubble.

What differs between the CLIs is one interface, `application::agent_console`'s
`AgentConsole`, with one implementation per agent kind (`console(kind)` is the
only place a kind is matched). The send decision, the `/` menu and the
capabilities all ask it, so a capability one CLI lacks is the trait's default:

| | Claude Code | OMP | Hermes |
|---|---|---|---|
| Input while working (`interject`) | yes, typed as is | no | yes, as `/steer <text>` (injected after the next tool call) |
| Stop key (`stopKey`) | `esc` | `esc` | `ctrl-c` |
| Mode (`mode`) | key `shift-tab`: cycles ask, accept edits, plan, auto | key `alt-shift-p`: plan mode on/off | command `/yolo`: approvals on/off |
| Mode keys in the field (`chord`) | ⇧⇥ | ⌥⇧P | ⇧⇥ |
| Effort command (`effortSwitch`) | `/effort <level>` | `/effort <level>` (thinking level) | `/reasoning <level>` |
| Custom command files, plugins | yes | no | no |

Hermes' classic CLI interrupts on Ctrl+C, which first clears a typed draft and
exits on a second press within two seconds, so press it once. The transcript
answer of `get_session_turns` carries `model`, the newest assistant message's
`message.model` (Claude Code and OMP; `null` for Hermes), and `effort`, the
level the transcript last records (`null` for Hermes and when none is recorded).

The attached terminal is unchanged: typing there is `send_input`, and the
composer needs no `attached` entry.

## Diff viewer

One viewer shows every diff of a folder: a session's **±** (*Diff* in the
Inspector), the Files panel's *Show changes*, a file history's commits and a
blamed line's commit. It fills its tab: a toolbar over a file list and the
files.

A folder with nothing to compare is told like an empty diff, never as git's
error: outside a git repository (*Not a git repository*), in a repository with
no commit yet, or a folder that no longer exists. `diff_dir` answers those
with a `not-a-repo:` / `no-commits:` / `missing-dir:` prefix before running
git, and the viewer keeps only *Refresh* in its toolbar (`DiffView.diffProblem`
in `gui/dist/diff-view.js`).

- **Compare with…** (the button at the left of the toolbar) picks what the
  working tree is compared with, searchable and keyboard-driven:
  - *Local changes*: uncommitted changes (working tree ↔ HEAD, the default),
    *Staged* (index ↔ HEAD) or *Unstaged* (working tree ↔ index).
  - *Since branched from* a branch: everything this branch changed since it
    left that branch (the merge base), committed or not. The default branch
    comes first.
  - *Compare with branch* or *tag*: the working tree against that tip.
  - *Show a commit*: one of the 30 newest commits, against its first parent.
- **Files**: each file is a card with its status (**A**dded, **M**odified,
  **D**eleted, **R**enamed), its path, `+`/`−` counts and a change bar, and
  buttons to copy the path, open the file, edit it here, open it in an editor
  or show its history. **Double-click any line** to edit the file at that line
  (a deleted line opens where it was). Click the header to fold it; files over 600 changed lines (or every
  file past 6000) start folded. The file list on the left is a folder tree
  with the same badges; click a file to jump to it, filter by path above it.
- **Layout**: *Unified* or *Side by side*. Changed words are highlighted inside
  changed lines in both.
- **Options**: context lines (3, 10, 25 or the whole file), soft wrap, ignore
  whitespace, include untracked files (only when the working tree is
  compared), and show or hide the file list. They are remembered.
- **Navigate**: `F7` / `⇧F7` (or the arrows) step to the next or previous
  change; *Expand all* / *Collapse all* fold every file; refresh re-reads git.
- **History** (*Show history* on a file): the file's commits beside the diff
  of the one you select, with its working-tree changes first. Right-click a
  commit to open the whole commit or copy its id. A commit from before a
  rename shows the whole commit.

A workflow item's **Diff** tab has the same file list, filter, status badges,
change bars, changed-word highlights, wrap and expand/collapse controls. It
stays unified because line comments anchor to unified rows.

## Scratches

Scratches are an IntelliJ-style **"Scratches and Consoles"** tree of free-form
notes and folders, shared with the TUI (its keys are in
[tui.md](tui.md#scratches)). They are plain files and folders under
`~/.clash/scratch/` by default; *Settings → Folders → Scratches*
writes `scratch_dir` in `config.toml`, so the TUI honours it too.

- The collapsible **SCRATCHES** sidebar section renders the tree: folders sort
  first; click a folder to expand/collapse it, click a note to open it.
- The section's **+** button (or a folder's right-click menu) creates notes and
  folders.
- **Drag and drop** any note or folder onto another folder — or onto empty space
  to move it back to the root — to reorganize.
- Right-click any entry to copy its path (absolute path, path relative to the
  scratch root, or file name — handy for pasting into a Claude session), rename,
  or delete it.
- Notes open through the editor picker. Its first entry, *Edit here, in
  clash*, opens the note in clash's own editor ([Files → Preview](#files));
  installed IDEs (Cursor, VS Code, Zed, JetBrains, …) launch alongside, and
  terminal editors (vim, nvim, emacs, nano, helix, micro) open in a tab. With
  no editor installed, a note opens in clash's editor directly. The same
  picker serves *Open in editor…* everywhere else (Files, the diff viewer,
  skills).
- The tree **auto-refreshes** when the scratch directory changes on disk (a note
  saved from an editor, the TUI, a `git pull`…) via a filesystem watcher; the
  section's **⟳** button forces a manual re-list.

## Attention inbox

The **inbox** (sidebar tray icon, `⌘I`) answers "what needs me?" as one list
across every workspace and project, ordered by urgency, then by how long each
has waited:

1. sessions holding a tool-approval prompt;
2. workflow agents that died mid-round;
3. errored sessions, and sessions stopped on their provider's usage limit,
   keepers' included ([sessions.md → Usage limits](sessions.md#usage-limits));
4. workflow items parked on a decision, or with a change round recorded and
   not launched (never one a check run is working, nor a finished item); a
   keeper whose results need you — one row per keeper, among the errors (3)
   when one of them failed
   ([keepers.md → What a run did](keepers.md#what-a-run-did));
5. workflow items whose open PR fails CI;
6. PRs with open review threads;
7. sessions waiting for your next message (not a keeper or the Insights
   analyst: their outcome is the keeper's row and the Insights row);
8. new [Insights](#insights) suggestions — one row each, until you decide
   on it or the Insights page has shown them — and keepers or teams a session proposed,
   one row each, until you create or decline them
   ([keepers.md → Proposed by a session](keepers.md#proposed-by-a-session)).

The count turns red only when something is blocked. Clicking a row jumps to it.

The Inbox is **a page of its own, over the window** — not a tab: it belongs
to every workspace, so it sits in none of them. The tray icon and `⌘I` open
and close it; `Esc` or its **✕** close it too. Whatever a row or a card
opens (a session, an item, a keeper) comes forward underneath and the page
gives way. It is not remembered across restarts, and an Inbox tab saved by
an older clash is not reopened.

The list is split into sections — **Needs you now** (1–3), **Decisions** (4),
**Pull requests** (5–6), **Finished turns** (7), **Suggestions** (8) — each
with its count. An item
that wants two things stays one row, in the section of its most urgent reason.
The filter chips show one section at a time, and the search box narrows every
count to rows whose title, project, status or reason matches.

Each row carries the actions its reason calls for, beside the row itself:

| Row | Actions |
|---|---|
| finished turn (running session) | **Queue follow-up…**, **Stash** |
| errored session | **Reload** |
| item with failing CI or unanswered PR threads | **Open PR** (only the PRs the row is about) |
| every row | **Snooze ▾** |

**A session holding a question** — a tool call waiting for approval, an
agent's multiple-choice question, a dialog — gets the Conversation view's
question card right under its row: the question, a button per option, a
field for an answer of your own, *Back* / *Next* / *Submit* for a dialog of
several steps. Answering there is answering in the session: the same screen
read, the same keys sent, refused when the screen changed in between, never
answered for you. The card goes when the session stops asking; when its
options cannot be read off the screen it says so and offers the session.
A keeper's page shows the same card in its hero while the keeper waits for
you (`mountQuestion` in `gui/dist/conv-view.js`, one card per page and
session in `questionCardFor`, `gui/dist/app/conversation.js`).

**Snooze** hides a row *until it changes* — a new status, new activity, a new
reason — or *for an hour*, whichever comes first, and the badge drops with it:
snoozing is how a finished turn you will get to later stops counting. The
**Snoozed** chip (shown while anything is) lists them with **Unsnooze**. Snoozes
are remembered across restarts (`gui-state.json` → `inbox.snoozes`) and
forgotten once they no longer hide anything. A paired phone hides the same
rows, and a row marked as read there is snoozed here
([remote.md → The stream](remote.md#the-stream)).

With the list focused: `↑`/`↓` or `j`/`k` move, `Enter` opens, `z` snoozes
until the row changes, `⇧Z` for an hour (`z` unsnoozes in the Snoozed view),
`f` queues a follow-up, `/` jumps to the search box (`Esc` or `↓` back to the
list).

### Stream and List

The inbox opens as the **stream** (*Stream | List* in its header, remembered
as `gui-state.json` → `inbox.mode`): the same rows, as cards you answer where
they stand — approve a tool call, reply to a finished turn, answer a workflow
decision, resume or stash an errored session, act on an Insights suggestion
(its card has the page's action, **Done already** and **Dismiss**). It is laid out as a court:
your move on the left, the cards; their move on the right, one tile per
working session with the step it is on; a dashed net between them. The
ball on the net says whose move it is by its colour: the accent while a
card waits on you, blue while agents work and nothing waits, grey and
unlit when no agent is working either. It never leaves the net: when a card
arrives or leaves (answered or marked as read) it pulses once where it
sits. Under
760 px of width the two stack. The cards, their actions and the two sides
are the phone's, from one shared view
(`gui/dist/stream-view.js`, its model `gui/dist/stream.js`); what each card
does is [remote.md → The stream](remote.md#the-stream). On the desktop a
decision is answered in one click, a question needing more than one button
gets the conversation's question card, and the headline counts from when you
last left the window for two minutes or more (`inbox.seenAt`). *And N more*
switches to the List. What you answered shows in both the Inbox and home. The talk
box stays at the bottom edge of the page; the cards scroll above it.

With a card picked: `↓`/`↑` or `j`/`k` pick a card, `Enter` does its main
action (else opens it), `1`–`9` its nth answer, `r` its reply field, `z` puts
it off until it changes, `t` the talk box. A swipe or a drag works
too: right does the main action, left puts it off. **Mark as read**, at a
card's foot beside *Open*, is the same put-off as one click — nothing is
sent or opened, and it comes back only if its row changes (it is listed
under the cards, and in the List's **Snoozed** chip, to bring back sooner).

## Machines

**Machines** (the monitor icon beside the inbox) is a page over the
workspace, like the Inbox and Insights: its icon opens and closes it, as do
its **✕** and `Esc`; it gives way to the other two and to any tab it opens,
and is not restored at launch. It lists the clash instances you
can see: this one first, then every clash you paired with — each **connected**,
**reconnecting** or **unreachable · last seen …**, with its version, uptime,
running sessions and how many things wait on you there. To add one, start
*Pair a new device…* on that clash (its Settings → Remote access) and type its
address and the 6-digit code it shows; *Forget* removes it. A
connected clash's card lists what waits on you there. When that clash has
Settings → Remote access → *Allow actions* on, a session row opens a tab where you
answer it (its screen, the prompt's options, Enter/Esc/⌃C, a follow-up,
stash; anything that answers takes a second click), and a workflow row opens
its decisions to answer. Your phone gets the same from the remote page. Setup
and the security model: [remote.md](remote.md#answering-a-paired-clash-from-the-desktop).

## Queued follow-ups

**Queue follow-up…** (a running session's `⋯` menu, the inbox, or `f` in the
TUI) delivers a multi-line prompt to that session the moment it is idle at its
input prompt. `⧖n` on the row shows pending prompts; click it (or `F` in the
TUI) to review or cancel one.

It is safe to leave running:

- delivery waits for two consecutive idle samples, or one when the agent is
  surely at its prompt (its input box on screen, or its hook reporting the
  turn over), and never goes to a tool-approval question;
- the text arrives as one bracketed paste plus one Enter;
- each session holds at most 20 queued prompts;
- the queue is in memory for that clash instance;
- every delivery is announced by a toast.

## The WORKFLOWS header

Three buttons: **⊞** opens the board, **☑** turns on selection (tick several
items to delete them), **+** a new item. The list refreshes itself on every
change on disk. What belongs to no item
is in Settings → **Tools**: *View skills* and *Clean up worktrees…*. The board and the PR dashboard are two views of the same items, so
each carries a **Board | Pull requests** switch at the top that opens the
other; *Explain a PR…* is on the PR dashboard. In the Rail layouts the
Workflows icon's right-click offers new item, board, pull requests and select. Everything else is in [workflows-guide.md](workflows-guide.md).

## Keepers

Keepers live in the sidebar's **KEEPERS** section, beside WORKFLOWS: sessions
with a charter that clash wakes on a schedule, on one of its own signals or
when you call them, and stashes again once idle. Each row's orb says how the
keeper stands (*finished* or *failed* once a run ends, never just idle) and
its second line what it is doing right now, what its last run did (`reviewed
3 PRs · 1 needs you`), or what comes next, with a count of the results that
wait for you; the badge counts keepers, or
those waiting for you when any are, and a right-click offers call, open session, hold its calls or pause it (or resume it), clear what is waiting, edit and
remove. **＋** makes a keeper (*Assisted*: say what you want and an agent designs it with you; *Manual*: an empty editor; or a preset); **⊞** opens the
overview: figures (working, waiting for you, next wake, calls today), a tile
per keeper with those waiting for you first, and the latest calls across all
of them. The on/off switch, the daily call limit and the
idle sleep are in *Settings → Keepers*, which the overview's **Settings…**
(**Turn on…** while keepers are off) opens.

A keeper's page (its row or tile) shows the keeper and its actions with one
line saying what it is doing or what its last run did (and **n need you**),
then three tabs. **Activity**: its **run panel** — what woke it and what it
was asked, **what it did** as one card per PR, issue or session (a chip that
opens the PR, a badge *done / needs you / failed / in progress*, a line
saying why, the session started for it one click away), the step it is on
and every step so far, its plan ticking off, then its answer or its error
(**↻ Run again** on a failed run), refreshed every 2 s while it works — its
calls (each with what its run did; a click shows that run; **Needs you**
filters to what waits for you) and the sessions it started (what each is
for, how it stands, and the call that started it), both a page at a time
(`keepers.page_size`). **Setup**: its **wiring** (what wakes it → the keeper
→ where its work goes, each wake with a switch and an edit button), the next
24 hours as one lane per wake, and the workflow items it proposed.
The page fills its tab; on a wide one (1500px and more) Activity puts the
calls and started sessions in a column beside the run panel, and Setup puts
the next 24 hours beside the proposed items.
**Charter & notebook**: the two files side by side, edited in place, the charter saying whether it still follows the keeper's settings (*Rewrite from settings…* keeps what it replaces as `charter.before-rewrite.md`), the notebook its size against its budget and the keeper's marks, and above them the standing rules the keeper proposed, each accepted or declined there (`docs/keepers.md` → *Standing rules*). A keeper with a webhook wake has **Copy address** / **Copy secret**
/ **Rotate**. The editor opens on one sentence saying what the keeper will do,
kept current as you change it, and offers only values that work for the
chosen agent: installed agents, the models clash knows for it, clash's
[autonomy](keepers.md#autonomy) levels with what each becomes on that agent,
and the [skills](keepers.md#skills) that agent has, a template's likely ones
suggested first. Each wake says in one line when it fires.
Keeper sessions are reached through their keeper, never listed under
UNASSIGNED; they and the sessions keepers start live in a **Keepers**
workspace of their own (`keepers.workspace`,
[keepers.md → Using keepers](keepers.md#using-keepers)). A keeper or team a session **proposed** sits at the top of
KEEPERS or TEAMS (and in the inbox): a click opens its editor pre-filled under
a banner saying who proposed it and why, with the keeper's charter in a field
of its own; **Create** makes it, **Decline…** drops it. From a workflow item, **◉ Keepers…** asks a keeper about the item
or makes one watch it; an item a keeper filed shows **◉ proposed by** in its
header. Everything else is in [keepers.md](keepers.md).

## Teams

With teams on (*Settings → Teams → Use teams*), the sidebar has a **TEAMS**
section, beside KEEPERS. A [team](teams.md) is a lead plus one session per
role, each on Claude Code, OMP or Hermes. The section lists:

- each running team: its lead's state, a line like *3 teammates · 2 working · 1 of 5 tasks done*, and a red count of what waits on you, with its members under it;
- the presets, with their roles' colours and an *Update* chip when their export to Claude Code is behind.

A team's row opens its team tab (right-click: the lead's terminal). A
preset's row starts it (right-click: *Edit…*, *Update export* when behind,
*Delete preset…*). **+** makes a new team preset and **⊞** opens the
**⚇ Teams** page. The header's badge counts what waits on you, else the
running teams; the rail's icon counts what waits.

The **⚇ Teams** page (**⊞**, *Open Teams* in *Settings → Teams*, or
*Start team…* in the new-tab menu) lists the running teams, then one card
per team preset:

- its roles as coloured chips (hover: the role's agent and description);
- **Start team…** and **Edit…**;
- the export's state and its action, when the roles were exported to Claude Code;
- a menu with *Duplicate…*, *Export roles to Claude Code* or *Remove the export…*, and *Delete preset…*.

**＋ New team…** starts a preset from a template, from blank, or by adopting
a project's existing Claude Code agent files. With no preset yet, the page
lists those starting points itself.

- **The editor** holds the team (name, about), **the lead** (its agent and model), where an export goes (one project or every project), each role and its prompts. A role has its agent ("Same as the lead" or one of the three, an agent not installed marked so), a model from that agent's list (with *inherit*: same as the lead), effort, what it owns, instructions, tools (with a note saying which limits that agent only reads in its brief) and a gate command. Changing an agent resets the model unless it is *inherit*. A problem is marked on its field before saving.
- **Start team…** picks the preset, the prompt (editable before it is sent) and the folder (every member works there too), and says what the team costs: each member is a full session of its agent, and a member starts when it gets its first message. The lead opens like any session. A session's request (`clash team request`, a *Start…* row in TEAMS and the inbox) opens it too, filled in from it.
- **The team tab** (a lead's row menu, or its Inspector card) shows, in order:
  - one sentence saying where the team stands (*Working: 2 of 3 teammates, 1 of 5 tasks done*, *One teammate waits for you*, *Stalled…*, *Finished…*);
  - the members, each with its agent, model and state: *Not started* until its first message, working, at its prompt, waiting for your approval, or **needs you**;
  - what each member is on (*Writing the PDF export · #3*, *next: #4 … (waits on #2)*, *finished #1 …*, *wrote to you: …*), with an *Open <role>'s session* button once it has started;
  - the task board and the message timeline.

  The tab refreshes every 2 s while open and whenever clash delivers to the team. **Message…** writes to one member or to all of them; a member's question to you is a note on top with **Answer…**, and a row in the inbox. **Stop team…** stashes the lead after the guard's question.
- **A running team's row** on the page says what it waits on you for and offers **Answer…** (or **Answer in the terminal** for an approval), **Open team** and **Stop…**.
- A lead's row and tab carry its running member count, and its Inspector has a **Team** card. Before anything stops a lead with running members, clash asks first. A reload or stash pauses them until the team has work again; a kill, a take-over, or closing a workspace or several sessions at once ends them.
- A workflow item can run its implement rounds as a team (*⚙ Settings →
  Implement rounds*). The phone shows a lead's team card read-only.

Presets, installing, guards and the integrations: [teams.md](teams.md).

## Insights

**Insights** (the bulb beside the inbox, also on the rail) is a page over the
workspace, like the Inbox: the bulb opens and closes it, as do its **✕** and
`Esc`; it gives way to the Inbox and to any tab it opens, and is not a tab,
so it is not restored at launch. It reads your recent
Claude Code conversations, finds what you keep asking for, restating or
running, and has an agent suggest what could do it for you. Off by default:
the page explains what it reads and turns it on, like **Settings → Insights**
(look-back days, how often it runs on its own, folders left out, the agent).

The page shows the analysis's summary of how you work, its status with
**Analyze now**, **Open session** (attaches to a running analysis's session,
or reopens a finished one's to ask about it — never starts an analyst, and
disabled while a terminal elsewhere holds the run) and, while one runs,
**End run** (asks first, then stops it, recorded as *ended by you*). An
analysis held at a permission prompt says *waits for your answer*; a failed
one says why in a note with **Try again** and **See what the agent did**,
and turns the bulb red. Under the suggestions, **History** (folded) lists
each past analysis — what it found or why it failed, with its session when
it is still listed — and what you decided on each suggestion. Above it, a
card per suggestion, grouped by confidence: what it
is, why, how often it was seen, what it would save, and the examples behind
it. Each card's main action does the thing: **Start planning** (a workflow
item) and **Build it** (an idea for clash, built in your clash checkout)
create the item and start its planning agent in one click, so the plan comes
back to you for review; a keeper opens in its editor filled in, and a skill
or a CLAUDE.md line is shown before it is written. **Done already** and
**Dismiss…** (with an optional reason the next analysis reads) retire a
suggestion for good. A dot on the bulb marks an analysis whose suggestions
you have not opened yet, and until then each one is a row in the inbox and
a card in its stream, decided there with the same actions; the phone's
Inbox shows the same cards ([remote.md → The stream](remote.md#the-stream)). Everything else — what is read,
the digest, the files — is in [insights.md](insights.md).

The header's **Suggestions / Usage** switch turns the page to its figures.
**Usage** needs no analysis and works with Insights off: clash reads the
agents' records for the chosen period (7 to 90 days, **Refresh** reads
again) and shows the sessions, prompts, working time, tokens and cost at
list prices, how much went through a subscription or an API key, the spread
per session (lowest, median, average, 90%, highest), a column per day, and
the split by agent CLI, provider, billing, model, project, kind of work,
workflow job and tool, then when in the day and week you work and the
costliest, cheapest and longest sessions — one still listed in the sidebar
opens on a click. Hovering a row or a column gives its details. How each
figure is computed: [insights.md → Usage](insights.md#usage).

## Resources and disk space

**Resources** (the live pill at the far right of the top bar, or Settings → **Tools**
→ *Memory and CPU* or *Disk space*) is one dialog with two tabs. clash
measures everything itself; nothing is sent anywhere.

The pill shows, live, what clash and everything it runs use. Folded, it is
its icon and two bare figures, memory then CPU (a share of all the machine's
cores); pointing at it opens their labels and the sparkline of the last two
minutes.
It turns amber past 40% of either and red past 75%; its tooltip adds the
machine's own load.

**Memory and CPU** opens on two gauges, Processor and Memory, each with its
last two minutes (the machine's CPU drawn behind clash's). Under them, a bar
of the machine's memory split into clash itself, agent sessions and other
terminals, then every terminal of this clash grouped by project, sortable by
CPU or memory, each with its own two-minute sparkline and its share of the
memory. A process's CPU is 100% per core it keeps busy. A terminal counts
everything it runs (its process and all their children). Expand a row to see
its heaviest processes (the first 12, then *… and N more*).

One sampler feeds the pill, this tab and the Inspector's Resources card: a
snapshot every 3 s, skipped while the window is hidden, so all three always
show the same figures. The history is kept in memory only. A row offers what the session already
offers elsewhere: an agent can be **opened**, **stashed** (stopped and kept
resumable, which frees its memory) or **reloaded**; a shell can be **closed**,
or **opened** when it has a tab; a terminal whose process is gone can only be
closed. A process *inside* a terminal (a dev server, a test runner) can be
**stopped** with SIGTERM while the session keeps running. clash refuses to
stop a terminal's own root process or anything outside its terminals, and
checks the process again just before stopping it.

**Disk space** measures what clash can free, in four sections:

- **Worktrees**: the same verdict as *Clean up worktrees…*
  ([workflows-guide.md](workflows-guide.md#worktrees-are-cleaned-up-when-an-item-is-done)).
- **Build output**: `target`, `node_modules`, `dist`, `build`, `.next` and
  similar, in each repository of the workspace folder, listed only when git
  ignores them. A folder git tracks is source and is never listed. Removing
  one runs `git clean -fdX` on it, so tracked files stay.
- **Package caches**: npm, pnpm, Yarn, Homebrew and Go, each cleared by the
  tool's own command.
- **Docker**: the build cache, dangling images and stopped containers.
  Volumes are never touched.

Measuring reads every repository of the workspace folder, so it can take a
minute. While it runs, the tab shows each step with a spinner and the time
spent so far: the repositories checked (*12 of 31 · clash*), the build folders
measured, the package caches, Docker and the worktree check. Each step is
ticked when it is done and shows a bar while its size is known. The backend
reports the steps as `disk-scan` events, at most every 100 ms per step.

The scan runs in the background. Its footer offers:

- **Run in background** closes the dialog and leaves the scan running; a small
  *disk* badge on the topbar's resources pulse shows it, and a click on the
  badge opens the tab again.
- **Pause** freezes the scan where it is, the folder being measured included
  (its `du` is stopped with SIGSTOP), and stops its clock; **Resume** goes on.
- **Stop** ends it. The last full list stays, marked with when it was measured;
  with none, the tab offers *Measure again*.

Closing the dialog never stops a scan. A scan that finishes while the tab is
closed says so in a toast, with what can be freed, and a scan that failed is
tried again when the tab is reopened.

The list opens on the disk itself:

- the total that can be freed, the folder measured and when;
- **This disk**, to scale: what everything else uses, what clash can free (by
  kind, striped, the picked part solid) and what is free;
- **Can be freed**, the same by kind at full width, so it reads on a full disk;
- what freeing the pick gives back, and the free space after it. The box turns
  amber under 20% free and red under 10%.

Below it, up to three sentences on where the space is (spots nothing wrote to
for 30 days, the share of the biggest few, a kind of build folder that
dominates), then the picks. Each pick ticks its spots, or unticks them when all
are ticked already, and says what it frees:

- *Everything safe*: every spot that can be freed;
- *Untouched 30+ days*: build output and caches nothing wrote to for a month
  (each row says when it was last built or used, and such rows are marked
  *stale*);
- *The 5 biggest*;
- *Every target*, *Every node_modules*…: one per kind of build folder found in
  more than one repository.

A pick that would tick the same spots as one before it is not offered. Each
section's tick box ticks or unticks all of its rows, a shift-click ticks or
unticks every row between it and the last one clicked, and the filter keeps the
rows whose name, folder or reason matches. Each row's gauge is its share of the
biggest spot.

A spot a running session is working in is listed with its reason and can't be
ticked. A cleaner that frees only part of what it holds (pnpm's store prune,
Homebrew, Docker images) shows *up to* its size. **Free** asks first, then
shows its progress in the tab: one row per place (✓ freed and how much, the one
being deleted, ✕ and why when it was kept or failed), a bar by bytes, the count,
what is freed so far and the time spent, plus a *free* badge on the topbar's
pulse while the dialog is closed. Places go one at a time, each checked again
just before it is deleted (picked worktrees go together, in one check).
**Run in background** closes the dialog and lets it go on; **Stop after this
one** finishes the place being deleted and leaves the rest as they were. Then
it reports what it freed and what it could not, and measures again. With no
workspace folder set, the tab asks for one.

The footer's left button is about doing this on a schedule. With a keeper that
may clean (`mayClean`) it reads *On a schedule: <keeper>* and opens that
keeper; it frees nothing itself. Otherwise it is *Free this every
week…*, which opens the keeper editor on the *Release disk space* preset (with
keepers off, it opens that setting first).

The same from a terminal:

- `clash resources [--json]`: every running clash and its terminals;
- `clash space [--root DIR] [--json]`: what the Disk space tab lists.
  It only lists; freeing is done from the dialog, or with
  `clash worktrees clean` for worktrees.

## Choosing a model

Every place a model is picked shows it the same way: the keeper editor, Settings
(Insights, and each agent's workflow models) and the Conversation view's model
chip. The list comes by provider — clash's presets first, then one section per
provider the agent CLI lists (OpenRouter, Amazon Bedrock…) — under a filter
field: type any part of a name, an id or a provider to narrow it, ↑↓ to move,
Enter to pick, Esc to close. The current model is marked and always stays
listed. In Settings, where the agent CLI resolves the name itself, Enter also
takes a name no row lists, as you typed it. The grouping and filter are the pure
`modelGroups` (`gui/dist/keepers.js`), the control `modelPickerEl`
(`gui/dist/app/model-picker.js`); the chip's menu is the Conversation view's
palette (`convModelPalette`).

## Settings

Every setting lives in the **Settings** window: `⌘,`, or **⚙ All settings…** in
the sidebar's SETTINGS panel. Its pages are grouped in the nav; a page whose
feature is switched on says **On** beside its name. Every row says in a line
what it does, and every terminal setting applies live.

| Group | Page | Settings |
|---|---|---|
| **clash** | **General** | how links open · check for updates in the background · terminal for the TUI launcher · setup checklist · guided tours (window, workflow item) |
| | **Appearance** | theme (23 palettes, below) · sidebar layout (Classic / Rail / Tabbed / Dock / Split / Topbar, [above](#layouts)) · stack views in both sidebars (Rail) · workflow item view (Workbench / Tabs, see [Reading an item](workflows-guide.md#reading-an-item)) |
| | **Terminal** | text: font family (searchable picker), size, weight, bold weight, line height, letter spacing · cursor: style, unfocused style, bar width, blink · colours: minimum contrast, bold in bright colours · scrolling: scrollback, speed, smooth scroll · mouse and keyboard: copy on select, right-click selects word, ⌥ sends Esc (Meta), notice on bell |
| | **Folders** | default session directory · workspace · scratches · workflow items |
| | **Notifications** | desktop notifications · attention count in the window title · announce decisions in a channel |
| **Agents** | **Sessions** | default agent (Claude Code / OMP / Hermes) · default shell · refresh interval · confirm before killing a session |
| | **Claude Code** | `claude` binary |
| | **OMP** | OMP binary |
| | **Hermes** | Hermes binary (clash enables its status plugin at startup; a note with the `hermes plugins enable clash-status` command appears only if that failed or you disabled the plugin) |
| **Automation** | **Workflows** | every workflow setting: workflow agent (ask / Claude Code / OMP / Hermes) · next-step assist (suggest / autopilot / off) · explanation detail · subagents (let the agent delegate to subagents / one agent; not teams) · models per agent CLI — Claude Code: lead, subagents, review sizing, small review lead, large review subagents; OMP: lead, subagents; Hermes: lead (its subagents follow Hermes's own `delegation.model`) · PR stacking · skills you edited · *Also for workflows*: the items folder, the workspace, the forge, the PR skill, the primary tracker and decision announcements, each with its value and a link to the page that holds it |
| | **Keepers** | use keepers · calls a day · sleep when idle for · your keepers — [keepers.md](keepers.md) |
| | **Teams** | use teams · the team presets — [teams.md](teams.md#settings) |
| | **Insights** | use Insights · look back (3–60 days) · analyze automatically (every N days, or only when you ask) · folders left out · the agent that writes the suggestions — [insights.md](insights.md#settings) |
| | **Decisions** | Jev: on/off, model, confidence, what it may do (its endpoint and key are under Connections › Models) — [workflows.md](workflows.md#jev) |
| **Connections** | **Connections** | everything clash talks to, each with its state, a Test and its settings — [below](#connections) |
| | **Remote access** | serve the phone page · listen address with this Mac's addresses one click each · allow actions from paired devices (confirmed) · let them type (confirmed) · send notifications to the devices that turned them on · answer while clash is closed (macOS: a login item that tells paired devices clash is closed and lets them start it) · from anywhere: a tunnel run by clash — Tailscale Serve or Funnel, Cloudflare Tunnel (quick, or named with a write-only token and its hostname), ngrok (static domain, write-only authtoken) or your own server — each with its found binary, binary path, live status with Retry, and the admin page that fixes a refusal · public address for a tunnel you run yourself · devices at most · pair a new device by 6-digit code · paired devices (🔔 when one gets notifications) with rename / unlink / unlink all · wrong pairing codes: devices blocked for an hour after three, with unlock / block for good — [remote.md](remote.md) |

**Search** (the box at the top, focused when the window opens) matches every row's
name, its description and its config key (`remote.bind`, `keepers.`), across
all pages at once. A line above the hits counts them (*N settings on M pages
match*); in the page list each page shows its number of matches and a page
without any is dimmed. Each hit says where it lives (*Automation › Insights*) with
the matching words marked; `↑`/`↓` move between hits, `Enter` opens the
highlighted one on its page, and `Esc` clears the search, then closes the
window. Elsewhere in clash, a link to a setting (an off feature's *Turn on…*,
a callout's *Settings…*) opens its page and briefly highlights the row.

The sidebar's **SETTINGS** panel keeps only the quick settings — theme, layout,
font size, how links open, default agent — plus **⚙ All settings…** and the
**⟳ Update clash** button.

Theme and terminal settings are the GUI's own (`gui-state.json`), because the
TUI can't apply them. Everything else lives in the shared
[`config.toml`](config-file.md), so the TUI agrees.

**Themes** recolor the chrome and the terminals together. The picker groups
them as Dark, Light, Gradient and Animated (`themeGroups`; a gradient or
animated theme is marked ◐ dark or ◑ light):

| Dark | Light | Gradient |
|---|---|---|
| clash dark *(default)* · Tokyo Night · Catppuccin Mocha · Nord · Dracula · One Dark · Gruvbox Dark · Solarized Dark · Ember · Forest · Deep Sea · Midnight · High Contrast Dark | clash light · Catppuccin Latte · Solarized Light · GitHub Light · Paper · Mint · High Contrast Light | dark: Aubergine · Aurora · Cyberpunk · Dusk · Glacier · Nebula · Sunset · Vaporwave — light: Blossom · Bubblegum · Daybreak · Lavender · Mango · Seafoam · Sorbet |

Animated: Blue Whale · Campfire · Disco · Jellyfish · Koi Pond · Lava Lamp · Mirage · Northern Lights · Stardust · Synthwave (dark) and Sakura · Unicorn (light).

**Follow the system's light and dark** (Settings → Appearance,
`appearance.theme_follow`) switches between two themes with the system's
appearance: one while macOS (or your Linux desktop) is dark
(`appearance.theme_dark`, clash dark by default), one while it is light
(`appearance.theme_light`, clash light), the moment the system changes —
Synthwave by night and Unicorn by day, say. While it is on, the Theme picker
shows the theme on screen; picking one there makes it *the* theme and stops
following, with a toast saying so. The phone page gets whichever is on screen.
The rule is `themeFor` (`gui/dist/app/terminals.js`).

The two **High Contrast** themes use pure black or white with strong borders,
for bright rooms, projectors and low vision. In every theme a waiting session
is the theme's own terminal yellow, so it never shares a colour with a thinking
one.

In a **gradient theme** the sidebars, the Inspector and Files panels, the
workspace rail and the tab bar fade between two chrome colours, and every
filled accent (primary buttons, the active tab's underline,
chips) fades between two accent colours: Aubergine purple to plum with yellow
to orange, Dusk indigo to wine with coral to pink, Aurora teal to indigo with
green to cyan, Nebula navy to magenta with sky to violet, Sunset burgundy to
rust with amber to red, Glacier deep blue to teal with ice blue to periwinkle,
Vaporwave violet to teal with pink to cyan, Cyberpunk navy to plum with yellow
to red; Mango yellow to pink, Bubblegum pink to sky blue;
Daybreak peach to lavender, Sorbet mint to peach, Lavender lavender to sky,
Seafoam aqua to light blue, Blossom pink to cream. Terminals and documents stay
flat for readability, on a base tinted with the theme's hue rather than
near-black, so no surface falls out of the palette. An `.html` export in that
theme carries the same gradients on its top bar and its selected buttons. A
theme opts in with a `gradient: { chrome, accent }` pair of colour stops in
`THEMES` (`gui/dist/app/terminals.js`); `themeGradients` turns it into the `--grad-*`
variables, and gives every theme without one its flat colours. A list may
hold more than two stops (Disco's and Unicorn's accents are rainbows). Its id must
also be in `THEMES` in `src/infrastructure/config/schema.rs`; a test checks
both lists match.

An **animated theme** is a gradient theme with a moving backdrop: two or three
soft layers drift behind the sidebars, the panels, the rail and the tab bar,
whose chrome turns translucent to let them through. Lava Lamp floats orange and
pink blobs, Northern Lights sways green and violet curtains, Disco turns a
rainbow wheel under mirror-ball rays, Jellyfish breathes blue and violet,
Synthwave drifts a sunset, Unicorn drifts pastels, Blue Whale glides teal and
indigo depths under swaying sun rays, with soft, out-of-focus bubbles of light
swaying up through them. Campfire
flickers flames at the foot of the sidebar, with embers drifting up and sparks
darting past them. Koi Pond's orange, white, gold and red glows circle the
pond like koi, under the green glows of lily pads and a pink lotus. Stardust turns a ring of violet,
magenta, cyan and amber nebulae under two fields of dots and soft glows that
turn at their own pace and twinkle out of step. Mirage sets an amber sun low over a violet dusk,
its reflection shimmering on the horizon under drifting heat haze. Sakura lets
soft pink and white dots fall and flutter like petals, near ones over far ones.

The backdrop shows only where the chrome is (the main pane is opaque), which on
a landscape window is about x 17–29 % and y 30–70 % of the layer for the left
sidebar: a scene's subject goes there, or passes through it. **No theme draws
a picture** — no flame, fish, petal, star or whale shape. Every layer is CSS
gradients: blurred radial glows that read by their motion, laid out by hand or
repeated in tiles of differing widths so the repeat does not show. Stardust's
two dot fields are the one inline SVG (`data:` URL), circles only. A tile that
falls or rises is a quarter or an eighth of the layer tall, so the
quarter-layer step of `fx-fall` and `fx-flutter` loops without a seam. A test
fails a layer that holds a drawn shape or a tile of another height.
Terminals and documents stay flat and opaque.

The layers move by `transform`, `translate`, `rotate`, `scale` and `opacity`
only (the compositor's work, no repaint) and stand still under the system's
*Reduce motion*. Each keyframe drives one property, so a layer runs several at
once at different tempos (Stardust's dots turn and twinkle; a koi school
circles and rocks). A theme opts in with `gradient.fx: { motion, back, mid?,
front }`: `motion` names an entry of `FX_MOTIONS`, `[back, front, mid]`, each a
comma list of animations; `back`, `mid` (optional) and `front` are the layers'
backgrounds, each under `LOOK_VAR_MAX` (2500) characters so the phone page
gets them too (`themeFx`; the rule and its keyframes are at the top of
`style.css`; the layers themselves are made by `gui/dist/backdrop.js`).
`translate` applies after a layer's `scale: 2` and `transform` before it, so a
slide that must move by a whole tile is a `transform` (`fx-slide`).

#### Living backdrop

With **Living backdrop** on (Settings → Appearance, `appearance.backdrop_live`,
on by default), an animated theme's backdrop shows what your agents are doing,
so you can tell from the corner of your eye:

| What the sessions are doing | The backdrop |
|---|---|
| Nothing at work (stashed, done, at their prompt) | drifts at a third of its speed |
| One session thinking, running or starting | its normal speed |
| More of them | a little faster for each one, up to about twice the speed |
| A session waiting for your approval of a tool call | the window's edges glow in the theme's *prompting* colour, pulsing |

A session at its prompt whose background shells, tasks or teammates still run
counts as at work. A change of speed eases in over a second or two, and the
layers never jump. Under *Reduce motion* nothing moves and the glow holds
still. The phone page follows the same rule with its machine's sessions while that
machine has the setting on. The rule is the pure `backdropMood` in
`gui/dist/backdrop.js`, shared by both pages; the tempo is the layers' Web
Animations `playbackRate`, so it changes without restarting them.

The **font picker** lists the installed families, each previewed in its own
face and tagged *mono* or *proportional*. *Monospace only* is on by default, and
*Custom…* takes a full CSS font stack.

### Connections

**Settings → Connections** is the one place for everything outside clash: a
card per tool, grouped as Agents, Code hosting, Tickets, Chat, Models, Reach
this clash, and Agent hooks & tools.

- **Each card says where it stands**: *Not set up*, *Set up* (nothing has
  checked it), *Working* or *Needs attention*, with one sentence on what is
  the case and one on what to do. A card that needs you opens by itself; the
  line at the top counts them, and **Test all** runs every check that posts
  nothing.
- **Test is real and cheap.** GitHub: `gh auth status`. Jira and Linear by
  clash itself: one read of your own account. Through the agent: whether
  Claude Code has a matching MCP server and whether it connects
  (`claude mcp list`, also the **Check** on *Claude Code's MCP servers*).
  Jev: its probe. A Slack or Discord webhook has no read-only call, so *Test*
  checks the URL's shape only and **Send a test message…** posts for real,
  after asking.
- **How a tool is reached is one choice**, the same words everywhere:
  *Through the agent* (a session posts, with its own tools or a skill you
  name; nothing to store) or *By clash itself* (an API key or a webhook;
  works with nobody watching). It is set once per tool (`via` in
  `config.toml`) and used by ↗ Share, keepers and announcements. Only the
  fields of the chosen way show.
- **Setup steps are on the card** until it works, with each command one
  click from the clipboard.
- **Advanced** folds the rest of a tool's options (key prefixes, binary
  paths, ports). Every option is a `config.toml` key; search finds them all,
  folded or not.
- **Secrets are write-only**: a token, key or webhook field shows only that
  one is stored.

The same rows feed the hints elsewhere: the keeper editor lists the
connections a keeper's wakes and answers need, the share dialog the ones its
destinations rest on, each with its state and a button that opens its card.
`clash connections` prints the list in a terminal.

The pure model is `application::connections` (rows from facts) and
`gui/dist/connections.js` (what the page shows); the checks are
`infrastructure::connections`, each bounded by a timeout and run off the
async workers.

The agent cards and their hook cards are not written into the page. Each
agent CLI's harness brings its rows: its name, its install command, its setup
steps, and how its live status is reported. The page makes a card for every
row that names an agent (`ensureAgentCards`), and the first-launch checklist
puts the base agent under *Needed* and the others under *Optional*. A new
agent CLI gets its cards with nothing added here ([harnesses.md](harnesses.md)).

### First launch

On a first launch — and after an update when something clash needs is
missing — a **Set up clash** checklist comes before the guided tour: the
agent, `gh` and the status hooks under *Needed*, the other agents, trackers,
chat and the remote page under *Optional*, each with its state and one
button (Test, Install, Set up…). It can be skipped, and reopened from
Settings → General or the Connections page. Whether it was shown is the
top-level `setup.seen` of `gui-state.json`, like the tours.

## Updates

- **Background check**: the GUI looks for a new clash release at startup and
  every 6 hours (`general.update_check`, on by default; *Settings → General →
  Check for updates in the background*). A release found is announced with a
  toast, and the version label in the sidebar footer becomes a clickable update
  button. Nothing installs until you click.
- **⟳ Update clash** (in the sidebar's SETTINGS panel), like `clash update` and
  the TUI's `:update`, updates **both** binaries. Progress shows in the footer
  version label.
- A Restart dialog stashes every session, relaunches the new binary, and logs
  the relaunch in `clash.log`.
- Symlinked installs are followed. On macOS the binary inside `Clash.app` is
  replaced, its version bumped and the bundle re-signed.

## Keyboard shortcuts

**The command palette** (`⇧⌘P`, or `⌘K` anywhere but a terminal that has the
keyboard, where `⌘K` clears it) is one field over everything: clash's commands
(each with its shortcut), every session, workflow item, keeper and workspace
by name. Type a few letters (words in any order, or letters in order), `↑`/`↓`
to pick, `Enter` to run or open, `Esc` to leave. Commands are
`PALETTE_COMMANDS` in `gui/dist/palette.js`, each with a runner in
`gui/dist/app/palette.js`.

**The shortcuts sheet** (`?` outside a field, `⌘/`, or ⌨ in the top bar) lists
the keys below by area, with a filter. Its list is `gui/dist/shortcuts.js`:
a new shortcut goes there and in this table.

Window shortcuts work wherever the keyboard is (a terminal, a field, the
editor), except while a dialog is open and inside a browser tab's page, which
keeps its own keys. Digits are read from the key itself (`gui/dist/keys.js`), so
on AZERTY `⌘1–9` is the number row without Shift (`⌘&`, `⌘é`, `⌘"`…), and the
inbox's and a question's `1`–`9` answer from it too. On a keyboard where `/` is
a shifted key (AZERTY), `⌘/` is `⌘⇧:`.

| Key | Action |
|---|---|
| `⌘T` / `⌘⇧T` | new session / new shell terminal (last-used shell) |
| `⌘N` · `⌘1–9` · `⌘⇧R` · `⌘⇧W` | new / switch / rename / close workspace |
| `⌘D` / `⌘⇧D` | split / close the focused pane |
| `⌘⇧↩` · `⌘⌥←/→` | zoom pane · cycle pane focus |
| `⌘W` | close the active tab (agent: stash, shell: kill) |
| `⌘B` | toggle the sidebar (Topbar: drop its panel down and put it away) |
| `⌘E` / `⌘P` / `⇧⌘F` | toggle the Files panel / find a file / search in files |
| `F7` / `⇧F7` | next / previous change in the diff viewer |
| `⌘⇧B` | new browser tab |
| `⌘F` or `/` | search |
| `⌘I` | inbox (in the list: `↑`/`↓` `j`/`k` move, `Enter` open, `z`/`⇧Z` snooze, `f` follow-up, `/` search; in the stream: `j`/`k` pick, `Enter` main action, `1`–`9` answer, `r` reply, `z` put off, `t` talk) |
| `⌘,` | settings |
| `?` or `⌘/` | the shortcuts sheet (also the ⌨ button in the top bar; `⌘/` comments lines while a file is edited) |
| `⇧⌘P` or `⌘K` | the command palette: run a command, or open a session, a workflow item, a keeper or a workspace by name (`↑`/`↓`, `Enter`, `Esc`) |
| `⌘K` | in a terminal that has the keyboard: clear it |
| `⌘R` | reload the focused session (in a browser pane: reload the page) |
| `⌘L` · `⌘+`/`⌘-`/`⌘0` | browser: address bar · zoom |
| `Esc` | close the new-session dialog / clear the search |

Text fields support `⌘A` / `⌘C` / `⌘X` / `⌘V`, forward delete (fn+⌫; ⌥ =
word, ⌘ = to end of line) and Home / End (Début / Fin: the start or end of the
line; ⌘ or Ctrl = of the whole field; ⇧ selects). Dialogs take Enter / Esc, and composers send with
`⌘↵`.
