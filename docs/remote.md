# Seeing clash from elsewhere

clash can tell you, from your phone or from another machine's clash, whether an
instance is running and what waits on you there — and, once you allow it, let
you **answer it from your phone**: open a session, read its conversation and write to it, see its screen, pick an
option of the prompt it is waiting on, press Enter/Esc/⌃C, queue a follow-up,
stash it, or answer a workflow item's decisions.

## Same look as the desktop

The phone page is the desktop GUI laid out for a phone, not a page of its own:

- **The same stylesheet and components.** It loads the desktop's `style.css`
  and builds the desktop's own markup: the sidebar's session rows and move
  sections, the WORKFLOWS rows, the inbox tab, the Machines cards and the
  Decisions cards. The status vocabulary and relative times
  (`status-info.js`), the backdrop (`backdrop.js`), the decision model (`wf-decisions.js`) and the PR model
  (`wf-prs.js`) are the desktop's modules, served as-is.
- **The desktop's theme, always.** Whenever the desktop applies a theme or
  changes the terminal font, it pushes its look (`set_remote_appearance`: the
  theme's CSS custom properties exactly as `applyTheme` set them, light or
  dark, the xterm palette and font). The page reads it from `/api/appearance`
  on every poll and repaints. It never follows the phone's own light/dark
  setting. A test fails if the page's CSS carries a colour of its own. In an
  animated theme with the desktop's *Living backdrop* on (`backdropLive` in the
  look), the backdrop follows that machine's sessions as its window does
  (`backdrop.js`, [gui.md → Living backdrop](gui.md#living-backdrop)).
- **Laid out as a phone app.** A tab bar at the bottom with four tabs —
  **Inbox**, **Sessions**, **Workflows** and **More** — with badges (the
  inbox count without the cards marked as read or put off, red while
  something is blocked on you; prompting sessions; open decisions; keepers
  waiting for you, on More). **More** opens a sheet with **Keepers** and
  **Insights** (`MORE_TABS`), and **＋** in the top bar opens **New**. On the
  rail (a tablet, a phone on its side) all six sit side by side and the
  top bar has no ＋. The top bar names where you are, after clash's mark, and
  carries the machine as a pill (its connection dot and name); tapping
  either, or swiping in from the left edge, opens the **machines drawer**. A session or a workflow item opens on
  top of its tab with a back chevron (or a swipe from the left edge). Rows and
  buttons are finger-sized, inputs use 16px so iOS doesn't zoom, lists pull
  to refresh, and taps give a short vibration where the phone supports it.
- **An app on the home screen.** The page has a web manifest and clash's
  icon (`/remote/manifest.webmanifest`, `/remote/icon.png`): installed, it
  opens standalone, without browser bars, and the icon carries the inbox
  count where the phone supports app badges. In a browser the page offers the
  install (the pure `appView`): a **Get the app** card at the top of the lists
  until dismissed, and in the machines drawer for good — the browser's own
  *Install* where Chrome or Android offer one, the Share → *Add to Home
  Screen* steps on iOS (with *Open as Web App* on: off, iOS's icon only opens
  a Safari tab), *File → Add to Dock* in Safari on a Mac. On iOS the
  installed app keeps its own storage, so it is paired from the app itself.
  Installed (`body.r-installed`), the page reopens on the tab it was left on,
  the composer clears the home indicator, and a long press on a control is a
  press, not a text callout. The icon's long-press shortcuts open Inbox,
  Sessions and New session (`#tab=<name>`, read by `tabFromHash`).
  The status bar is iOS's `default` style, not `black-translucent`: under a
  translucent bar iOS 26 blurs the top of an installed app, whatever it draws
  there. iOS reads this style only when the icon is added, so an icon added
  before it keeps the blur until it is removed and added again. Even under an
  opaque bar, iOS 26 blurs the top edge unless WebKit's hit test at the top
  centre, 4px down, walks up to an opaque `fixed` or `sticky` box at least 90%
  of the width and over 10px tall; it then fills the bar with that box's
  `background-color` instead (`theme-color` is never read). The top bar alone
  fails that in the rail layout (a phone on its side, a tablet), where it spans
  only the main column, and while the machines drawer covers the top centre.
  So the page's first element is `#r-top-edge`: a 12px band, fixed, full
  width, above everything, ignoring taps, in the top bar's colour, painted
  invisible by `background-clip: text`. Without a machine (pairing), where
  there is no top bar, it takes the page's colour. The same app opened under a translucent bar is given a
  viewport short by the bar until the page is as tall as the screen, hence the
  standalone `min-height` on `html` that keeps the tab bar on the bottom edge.
- **Sheets close by a swipe down.** A bottom sheet (a change request, a
  keeper's call, a check run) follows the finger dragged down by its handle or
  title, or by its content when that is scrolled to the top, and closes past a
  third of its height or on a flick (the pure `sheetDragCloses`), else springs
  back; **✕** and a tap on the dimmed page close it too.

## The model: instances

Everything here is built on one idea, an **instance**: a clash GUI you can see.

- **local** — the clash you are looking at. Its status comes from its own
  state: no network, no token.
- **remote** — another clash, reached over HTTP with the pairing token it
  handed out. It may run on another machine, or on the same one.

Status, polling and the inbox work the same for both. Only the transport
differs. One model, `gui/dist/remote-model.js`, drives both clients:

| Client | Where | Instances | Transport |
|---|---|---|---|
| **Machines view** | inside the clash GUI (the monitor icon beside the inbox) | this clash first, then every paired one | the GUI's backend: it polls peers with their tokens, so the webview never holds one |
| **Remote page** | any browser, typically your phone: `http://<address>/remote/` | the instances paired on that phone | `fetch` from the page |

Each instance shows as:

- **connected**: the last poll answered. You see its version, uptime, running
  sessions and how many things wait on you.
- **reconnecting**: it answered before, but the last one or two polls did not.
- **unreachable · last seen …**: no answer for three polls (15 s), or never.
- **not paired**: it answers, but refuses the token (this device was unlinked
  there).

**Pairing is a screen of its own**, shown only while there is nothing to talk
to: no machine yet, or the selected machine refuses this device (it was
unlinked there). Six code boxes take the code the desktop shows and pair as soon
as the sixth digit is typed; a wrong code shakes the boxes. Once paired the
page never shows a pairing form: the drawer says *This device is paired*, and
*＋ Pair another machine* opens the same screen with an address field.

The **Inbox** is the **stream** (below) or, switched to **List**, the
desktop inbox's own rows (`attention.js`) with its filters under a briefing
of what happened since you last looked (`briefing.js`). The choice is kept
on the device.

**Sessions** has the desktop's **workspaces** as chips (from the GUI state
the desktop last saved): each shows the sessions it owns, then UNASSIGNED —
the ones no workspace owns — as the desktop sidebar does; *All* lists every
session. Switching on the phone never changes the desktop's own workspace.

**Workflows** lists the open items, the ones parked on you first.

### The stream

The phone's home: what happened while you were away, as cards you answer
where they are. The desktop shows the same stream in its Inbox and its empty
pane ([gui.md → Stream and List](gui.md#stream-and-list)). Its pure model is
`gui/dist/stream.js` (tested in `gui/tests/stream.test.js`); it reads the
inbox's rows, the briefing's sentences and the workflow decisions, and
decides every card and action. Both pages paint it with
`gui/dist/stream-view.js`, through a host each gives it (`StreamView.HOST`,
pinned for both by `gui/tests/stream_view.test.js`).

- **Your move and their move.** The cards are your move, headed by how long
  the oldest has waited. Their move lists each session an agent is working
  on, the longest at it first, with the step it is on (`turns`, read every
  5 s); a tap opens it. On the phone the two stack.
- **The headline** says how long you were away (measured from your last
  visit, kept on the device) and what is on you: *2 things are stuck on you
  and 1 session finished.*
- **One card per inbox row**, in the inbox's order, at most eight (*And N
  more* opens the list):
  - a session asking for approval shows the question read off its screen
    (`question`) and its numbered options; a tap presses that digit
    (`conv-key`, sent with the question it answers, so a changed screen
    refuses it). A question with checkboxes, a typed answer or several
    steps opens the conversation instead;
  - an errored session offers *Resume* (stopped) or *Reload* and *Stash it*
    (still running); one stopped on its usage limit offers
    *Continue when it resets* when the reset time is known, else only opens;
  - a finished turn quotes its last answer (`turns`) and takes a reply in
    place (`say`, queued when the session is not ready);
  - a workflow item with open decisions shows the first one with its
    options, the recommended one marked, and *Let the agent decide*;
    answering takes a second tap, as everywhere on the phone; a more
    pressing reason the item also has is a note under it;
  - a new Insights suggestion says what it is, why and what it would
    save, with **Done already** and **Dismiss**; **Start planning** and
    **Build it** are offered when the desktop can create the item without
    asking for a folder. A keeper, a skill and a CLAUDE.md line are
    reviewed before they are written, so they are created on the desktop.
    The desktop pushes the suggestions (`/api/state` → `insights`, each
    with `remote` when a device may start it), the phone asks through
    `POST /api/insights/act`, and the desktop carries it out as its own
    card would (`remote-insight`). The cards go once the Insights page has
    shown that analysis on the desktop;
  - anything else (a wedged agent, CI, PR threads, a keeper) opens.
- **Swipe** a card right to do its main action (the first option, the
  recommended answer, *Resume*; else *Open*), left to put it off — or tap
  **Mark as read**, which puts it off too. A card put off is gone until its
  row changes, and listed at the bottom to bring back. **The desktop keeps
  that list**, so a card marked as read on the phone goes on the desktop
  and the other way round, at once: the desktop pushes the keys of the rows
  it hides (`/api/state` → `read`, part of the fingerprint), and the phone
  asks through `POST /api/inbox/read`, which the desktop applies as its own
  snooze (`remote-inbox-read`). With actions off, or a clash that sends no
  `read`, the phone keeps its own put-offs on the device as before, and
  still hides what the desktop marked.
- **What you did** this visit is a line each under the cards, and a card
  you answered stays gone until the machine's next poll moves its row.
- **The box at the bottom** starts a new session with what you type: it
  opens the New tab with the text as its *first message*, sent once the
  session is ready. To write to a running session, reply on its card or
  open it.

Without **Allow actions** every card only opens what it names.

### Layout: a phone and a tablet

The page is two panes: a **list** (the tab) and **what is open from it** (a
session or a workflow item). On a phone the open pane slides over the list
like a pushed screen; **‹** or a swipe from the left edge goes back, and the
list keeps its scroll and its search. From 900 px wide and 561 px tall (an
iPad, a desktop window) the tab bar becomes a rail on the left and the two
panes sit side by side, so a tab changes the list and leaves the open session
where it is; with nothing open the right pane says so. A phone on its side
(600 px wide or more, at most 560 px tall) gets the rail too, since a bottom
bar would eat its height, but keeps the phone's pushed screens: side by side,
an open session would be left a strip too narrow and too short for its
thread. There the top bar is slimmer and the composer drops its hint line.
The rail is as wide as the notch's inset more, and the content keeps clear of
the right inset and the home indicator.

The page fills the screen, and with the phone keyboard up it is exactly the
part of `window.visualViewport` above the keyboard, so the composer sits on
the keyboard and nothing is pushed off screen. Only the keyboard (a focused
field and a viewport over 120 px shorter, `keyboardFrame`) sizes it: iOS can
report a shorter viewport with the keyboard down, which would leave a band
empty. It is read on every viewport change and again when a field takes the
focus, since the keyboard can be up first; a zoomed page is measured as if it
were not. While it is up, a drag that nothing under the finger can scroll is
dropped (`pinMove`, `scrollsInside`), and once it is gone a page iOS left slid
goes back to its top: the header never leaves the screen. In a conversation a long message scrolls in its field and a long
question in its card, so the composer always fits. Safe areas are padded, targets
are at least 44 px, and `prefers-reduced-motion` turns the transitions off.
A poll never moves what you are touching: a repaint waits while a finger is
down or a list still glides, and each part of a view is rebuilt only when
what it shows changed, so a search field keeps its focus.

### Live status

The lists are **streamed, not polled**: each `GET /api/state` names the
state the page already shows (`?after=<hash>`) and the machine answers as
soon as it differs (checked every 300 ms, held up to 12 s), so a status
flips on the phone when it flips on the desktop. The machine keeps its own lists
fresh while a device is listening: a heartbeat re-runs the desktop's session
and workflow refresh while a paired device called in the last 45 s, so the
phone is right even with the desktop window in the background. An older clash
(no `hash` in its answer) is polled every 5 s instead.

**The page follows clash's version.** An open page keeps the code it loaded,
so after clash updates it would talk to the new clash with the old page —
and keep doing what the old one did (its own read list, say). When the
clash that served the page answers with another version (`pageStale`), the
page reloads itself, once nothing is being typed.

The machine pill's dot is the connection (connected / reconnecting / lost).
While the machine does not answer, a line under the top bar says so on every
screen, with how old what you see is (*Reconnecting to studio… Showing what
it said 2 min ago.*). Coming back to the page, or back on a network, restarts
every held request at once.

## Answering a session from your phone

Turn on **Settings → Remote access → Allow actions from paired devices**
(`remote.actions`, off by default). Then, on the phone page, tap a session in
the inbox or the Sessions tab:

- **A status line**: the session's state, agent and branch, a
  **Conversation / Terminal** switch, and **Live** while the screen stream
  answers (*Connecting…* otherwise). **⋯** opens the session's sheet: its
  folder, how the screen is shown, and its actions.
- **Its conversation, by default**: the desktop's Conversation view itself
  (`gui/dist/conv-view.js`, `docs/gui.md` → *Conversation and subagents*) —
  the turns, the question card with its choices, the composer with the `/`
  menu, Stop, the mode key, the model and effort chips, the queued follow-ups
  and the card a built-in command's answer (`/usage`) is kept in — over
  the Conversation routes below. The page's own bars carry the title, the
  status and the switch, so the view's header starts folded: **🔍** on the
  turn rail shows its search, figures and Follow. On a phone-width screen the
  composer's tools stay on one row, made smaller rather than wrapped: model
  and effort fold into **…** (the mode stays in view), *Interject now* and the queue count become
  icons, and the agent chip and the state text go, the header's agent
  badge (*CC*, as in the session list) and the field's placeholder naming it; Stop and Send, one size, never move
  ([docs/gui.md](gui.md) → *A narrow composer*). A message sent while the agent works queues;
  sending into a turn under way is offered only with `remote.control`. The switch shows the
  terminal instead and back at any time; the phone remembers a switch to the
  terminal (`localStorage`, nothing else), and a wild session, which has a
  terminal only, shows no switch. The thread itself only scrolls up and down:
  tables fold and diagrams are drawn to the width as in a document, and only a
  long line of code scrolls sideways, in its own box. The paperclip attaches
  photos and files. A picture's corner button opens it in the desktop's
  viewer: pinch or double-tap to zoom, drag to move, swipe for the next one.
  Subagents show as on the desktop, in the turn that started them and over the
  field while they work; a tap reads one in a sheet (`subagentSheet`). Not on
  the phone yet: `@` file mentions.
- **Its screen, live**, on the Terminal side of the switch: drawn by the desktop's terminal (xterm) with your
  terminal palette and font, filling the pane with its latest line at the
  bottom — it stays there when the dock grows or the keyboard opens. Each
  request names the screen the phone already shows and the machine answers as
  soon as it changes (checked every 60 ms, held up to 12 s), so output
  appears as it comes. **Sized to be read**: the session is laid out for the
  device ([Fit to the phone](#fit-to-the-phone)) and the text is fitted to
  the columns actually in use. Claude Code's prompt box and rules span every
  column and don't count, and the fit only widens as more columns fill, so
  the text never changes size as output streams. It never draws glyphs
  smaller than 7.5 px, nor more than 1.6× the desktop's size. **Pinch** to
  zoom (from the whole grid, never below 4 px glyphs, up to 3×), keeping what
  is under your fingers in place; **double-tap** switches between the fit and
  the desktop's size. The zoom is remembered on this device; the page itself
  never zooms over the terminal. Without typing (below) a tap on the screen
  never raises the keyboard; with it, a tap types straight into the session.
- **Its history, above the screen**: scroll up and the session's scrollback
  is there, in the same look — what a desktop terminal opened on the session
  now would show, rebuilt by the machine from the session's output history
  (up to 4 MB of output, at most 10,000 rows, replayed at the session's
  current size; a `/clear` starts it over, as on the desktop). It comes in
  pages: the newest 500 rows when the screen opens, twice as many each time
  you scroll near the top of what is loaded, until the whole history is
  there. While output streams, the rows that scroll off the screen join the
  history within two seconds whenever you are near the latest line; further
  up, what you are reading stays still. A clash without the route shows the
  screen alone. **An app that keeps its own history** — one that reads the
  mouse, as Claude Code's full-screen view does (the alternate screen, so
  nothing ever scrolls off) — is scrolled the way the desktop's terminal
  scrolls it: a swipe on the screen (or a wheel) turns the session's mouse
  wheel at the cell under the finger, one turn per two rows of travel, and
  a flick glides on (`wireWheel`, `/scroll`). The rows above the screen are
  then not shown, as a desktop terminal hides them over such an app.
- **The next one that needs you**: while another session is blocked on a
  prompt, a line above the screen names it (*◆ api tests is asking · 1 more*)
  and one tap opens it — no trip back to the list.
- **A dock at the bottom**, within thumb reach, in the page's flow — it never
  covers the screen, and it rides on the phone keyboard while that is open:
  - **The prompt on screen**, when there is one — a permission dialog, a
    question — as a sheet of big buttons, one per option (`1 Yes`,
    `2 Yes, and don't ask again…`, `3 No…`), under the question. Options the
    terminal does not number (OMP) go through `/conv-key`, which walks the
    cursor to the one shown. The phone
    vibrates when a prompt appears. With the keyboard up the sheet folds to
    one row of numbered answers, so the screen and the composer keep the room.
  - **A key strip**: ↑ ↓ ⇧⇥ to move a selection, ⏎ Enter, Esc, ⌃C. A key
    keeps the keyboard up while you type, so Esc or an arrow never closes it.
  - **The composer**: a native text box and a button. With typing off it
    queues a **follow-up** exactly like the desktop's *Queue follow-up…* —
    delivered when the session is next idle at its prompt, never typed into a
    turn in flight — and says so.
  - **What the last send became**, in one line above the composer: *Sending…*,
    *Sent ✓*, or *Not sent —* and why. A message that did not go stays in the
    box; the button is locked while one is in flight, so nothing is sent twice.

Anything that answers, interrupts or stops (an option, Enter, Esc, ⌃C)
takes **a second tap** within 3 seconds: the first one arms the button and says
*Tap again*. Moving the selection goes at once.

### Changes and search

- **± See its changes** (a session's ⋯ sheet, with actions on) shows the diff of
  its folder, read-only: what is not committed, or everything since the branch
  left the default one. *See the changes* on a workflow item shows the item's
  own diff. Files and lines look as in the desktop's viewer
  (`DiffView.fileBodyHtml`); a file of more than 400 changed lines starts
  folded, and past 1 MB whole files are left out and counted.
- **Search every conversation** appears in the Sessions tab once its filter has
  three letters: the desktop's search
  ([gui.md](gui.md#search-all-conversations)). A result opens its session's
  conversation on the match; one clash no longer lists can only be opened on
  the desktop.

### Running sessions

With actions on, the phone runs sessions as the desktop does:

- **▶ Start** on a stashed session resumes its latest conversation
  in its folder, through the same code as opening it on the desktop.
- **⟳ Reload** (in the ⋯ sheet) restarts it on the newest agent binary (the
  desktop's ⟳), and **⏸ Stash** stops it and keeps it resumable. Where the
  desktop asks first — a turn in flight on a reload, a lead whose teammates
  would stop — the button takes a second tap and says why.
- **✕ Remove** stops it and removes it from the list (a second tap).
- **＋ New** (the top bar's ＋, or the rail's last entry) starts one: a folder (the configured default directory,
  `sessions.default_cwd`, selected first when set, as on the desktop; then the
  folders your sessions use, or *Another folder…* to type any folder on that
  machine, starting from the default directory), the desktop
  **workspace** it is filed in (shown when there are several), a name,
  the agent (Claude Code, OMP or Hermes) and the **model** it starts on, from
  that agent's own list, and the **mode** it starts in where the agent has
  one to set, as on the desktop. The workspace follows the folder:
  choosing one picks the workspace that holds most of the sessions already
  there (`folderWorkspace`), and a folder no session uses keeps the one
  picked in the session list. A tap on another workspace overrides it.
- **＋ New → A team**, when [teams](teams.md) are on over there
  (`teams.enabled`): pick a preset, see its roles, choose one of its first
  prompts (or edit the text), a folder (the preset's project first, else
  `sessions.default_cwd`), and
  read what it costs — *3 teammates and the lead: each is a full Claude Code
  session, so this costs about 4× one session* — before **▶ Start the team**.
  It runs the desktop's own *Start a team* and opens the lead. Presets are
  made on the desktop.

Every start says it is starting, locks its button until the machine answers,
and shows a refusal under the form.

### Typing into a session

Turn on **Let paired devices type into sessions** too (`remote.control`, off
by default, asks to confirm) and the phone is a keyboard on that session:

- **Tap the screen and type**: the keyboard comes up and every key goes to
  the session as you press it — letters, ⌫, Return, and on a hardware
  keyboard Esc, the arrows, Tab and ⌃ combinations — the way the desktop's
  terminal does. The screen gets an accent frame and a *Typing live · Done*
  tag; *Done* (or a tap anywhere else) puts the keyboard away. A paste goes
  as one bracketed paste, so its newlines do not submit. The keyboard's
  autocorrect and suggestions find nothing to rewrite (every edit is sent
  and cancelled), so for dictation or a long message use the composer.
- **The composer sends now**: type in the text box and press Send (or Enter
  on a hardware keyboard; Shift+Enter, and Return on the on-screen one, is a
  new line). What you type while a message goes out stays for the next one. The text goes to the session as one bracketed
  paste followed by Enter (`{ text, submit: true }`), so dictation,
  autocorrect and emoji arrive as you see them. An empty composer's button
  is ⏎: it presses Enter.
- **The key bar adds what a message can't say**: Esc, ↑ ↓, ⏎, ⇥, ⇧⇥, ← →, ⌫,
  ⌃C, ⌃D, ⌃L — none of them waits for a second tap, and neither do a
  prompt's answers.

The desktop's Machines view does the same for a paired clash that allows it.

With actions off, the page still shows the inbox; tapping a session says the
actions are off on that clash.

### Fit to the phone

A session is laid out for the desktop's terminal, so on a phone it used to be
the whole wide screen shrunk to fit. With actions on, opening a running
session **sizes it to the phone**: the page works out how many columns and
rows its screen holds in the desktop's terminal font and asks the machine
for that size (`POST …/fit`), so Claude Code redraws itself — its input box
included — for the phone, at a readable size. A tablet gets its own width
the same way.

The desktop gets its size back as soon as you leave the session on the phone,
put the page in the background, or switch off **Lay it out for this device**
in the session's ⋯ sheet (which keeps the desktop's size for this device,
remembered) — and whenever you use that terminal on the
desktop: a click into it or a key resizes it back first. Meanwhile the
desktop's terminal shows the session laid out for the phone. clash keeps the
desktop's last size per session to give back (`GuiState.desktop_size` /
`phone_fit`); `application::remote::fit_size` bounds what a phone may ask
(30–300 columns, 8–200 rows).

The size is asked again each time the terminal comes back from the
Conversation view, one request at a time, so a late release never undoes it.
The page draws and measures the terminal only while it is shown: xterm reads
no size from a hidden box and would come back blank.

### Workflows from your phone

The **Workflows** tab lists the open items by whose move they are on —
**YOUR MOVE** (parked on you, the edge glowing brighter the longer it waits),
**THEIR MOVE** (an agent works it) and **AT REST** — with *Needs you* /
*Open* / *All* and a search over title, project, branch and reason. Each card
shows the item's status, its PRs, waves and questions, why it waits on you,
and a bar for how far along the pipeline it is.

Tap an item for its page:

- **The desktop's pipeline stepper**, scrolling sideways, under the title.
- **Next**: the one thing to do now, with its button. That is the agent's
  terminal while one works, your open questions when there are any, and
  otherwise the stage's own decision (start planning, approve the plan,
  approve → done…).
- **Overview**: the actions the stage allows, the agent (and its terminal),
  the last hand-off, the check run, the last agent review, the PRs with
  their CI, conflicts, review and unanswered threads, and the waves. Open
  PRs come first; more than three merged or closed ones with nothing left
  to answer fold behind *Show N merged or closed*.
- **Questions**: the decisions its agents asked in their hand-offs. Answer
  one by tapping an option, typing your own words, or *Let the agent
  decide*; *Drop* removes one nobody needs. The answer is the one the
  desktop's Decisions tab records, and it reaches the next round the same
  way. The second tap sends; words you have not sent stay in their field.
  When Jev is on and confident, its pick carries *Jev · NN%* on the
  option, the tab lists its picks with *Take Jev's picks* (two taps; nothing
  is answered until then), and *Next* says how many it has a pick for.
- **Docs**: the plan, the hand-off, the change requests, the agent reviews,
  the explanations and the plan-vs-changes report, as rendered markdown. On
  a phone a table of three columns or more becomes one card per row, each
  value under its column's name. Tap a diagram to see it at full size,
  scrolling sideways, and again to fit it. A drawn page is as tall as its
  content and follows clash's theme, not the device's.

The page is laid out for a phone first. On a tablet the list becomes a grid
of cards, and held sideways an item's page splits in two: where it stands
(title, stepper, *Next*) on the left, its sections on the right. A poll never
repaints under your finger: a list or page is rebuilt only when what it shows
changed, and not while you touch or scroll it.

With actions on, the phone can, depending on the stage:

| Action | When |
|---|---|
| **Start planning** / **Relaunch** / **Resume the agent** | a draft (full mode), a planning or implementing item whose agent is gone, a recorded change round |
| **Approve & implement** / **Approve, start later** | plan review, unless the plan is in waves |
| **Request changes** | plan review, diff review, a draft or ready PR: a note (up to 8000 characters) and, optionally, the round launched at once |
| **Approve → done** | diff review, a draft or ready PR, once every wave is signed off |
| **Run checks** | plan review (plan review, plan explanation); a diff stage (code review, plan vs changes, change explanation); never while a check run is in flight |
| **End the round** | while a review round runs |

Each takes a second tap. Some things are left to the desktop: anything that
posts to a forge (opening, readying or commenting on a PR, verdicts),
picking or signing off waves, a round that opens a PR, moving an item back,
abandoning or deleting one. When a stage leaves something to the desktop, the
page says why.

The **Keepers** tab lists the desktop's keepers as its tiles — state, next
wake, autonomy, today's calls — grouped like the desktop's overview into YOUR
MOVE, THEIR MOVE and AT REST, and its badge counts the keepers waiting for
you. A tap opens a keeper's page as a sheet: its wakes with their next times
and skills, where its work goes, its recent calls, the sessions it started
and **Open session** for its terminal. With actions on, a keeper is run, asked,
paused, answered and cleared from there (`docs/keepers.md` → *On the phone*).

Each keeper tile shows its last run's one line and, when results of its runs are waiting for you, an **n need you** badge. The keeper's sheet lists **What it did**: one card per thing the run acted on, with its outcome (done, needs you, failed, in progress), the reason, the PR as a link that opens outside the page (https only), and the session started for it, which opens on the phone. The calls list has an **All / Needs you** filter. A keeper with results waiting for you also has a row in the Inbox, which opens the keeper on that filter. The phone reads all of this from `GET /api/keepers` (`outcomes`) through the desktop's own model (`gui/dist/keepers.js`).

The desktop decides, not the page. Every action is one `op` checked against the
item as the GUI last listed it (`application::remote_workflow::plan`), and a
refusal comes back with its reason, which the phone shows as is. The work
then runs through the same commands as the desktop's buttons.

### Insights from your phone

The **Insights** tab has the desktop page's two faces, **Usage** and
**Suggestions**.

**Usage** is the desktop's Usage view itself (`gui/dist/usage-view.js`,
[gui.md → Insights](gui.md#insights)): the same time control (**Live ·
Day · 7 d … 90 d**, opening on the desktop's `insights.days`, sent in
`/api/state` → `usageDays`), the same filters, tiles, columns and tables,
laid out in one column. The time control and a **Filters** button stay at
the top while the figures scroll; the button carries the count of filters
in force, and the chips of what is kept follow it (a chip's **×** lets its
value go). **Filters** opens a bottom sheet listing every dimension: its
pills, or a row per value with its cost and a bar against the costliest;
**Clear filters** and **Done** at its foot, the figures following each tap
behind it. There is no Refresh button: pull the list down. A session's
spread is a line per figure, its median first. A suggestion's main action
spans the card, the two that retire it side by side under it. It reads
`GET /api/usage` and `GET /api/usage/live` (token only: figures, no
action); Live reads every 5 seconds while the tab is shown and the phone
awake, and a session the machine lists opens on a tap. Leaving the tab or
switching machines stops it.

The machine computes each answer on its blocking pool, **one at a time**:
a second read while one runs is 429. The page then keeps what Live
shows, and for a range says to Refresh in a moment.

**Suggestions** lists every open suggestion as the desktop's page groups
them, in the desktop's cards (`gui/dist/insight-card.js`): the desktop
pushes them with the new ones (`set_remote_insights` → `/api/state` →
`suggestions`) and the page reads them as untrusted (`remoteSuggestions`).
**Done already** and **Dismiss** decide one through
`POST /api/insights/act`, as the inbox's cards do; **Start planning** and
**Build it** are there when the desktop marked the card `remote` (it can
create the item without asking for a folder). A keeper, a skill and a
CLAUDE.md line are reviewed before they are written, so their card says to
do it from the desktop. Without **Allow actions** every button is off.

## Notifications

The phone can be told when a session needs you, with the page closed and the
phone locked. Turn on **Send notifications to paired devices** in Settings →
Remote access (`remote.push`, off by default), then open the machines drawer
on the phone (tap the machine's name) and tap **🔔 Notifications → Turn on**.
**Send a test** checks the whole way.

- **What notifies**: a session that starts waiting for your answer, one that
  errors, and a turn of yours that ends — the changes that raise the
  desktop's own notification, and only while the clash window is not in
  front. A keeper's turns, and those of the sessions it started, end all
  day: they notify only for a question or an error. A tap opens that
  session on the phone.
- **A keeper's result that needs you**: when its turn ends and that run left
  something for you (*needs you* or failed), one notification says what, or
  how many. A tap opens the keeper on them, to answer or mark done.
- **The day's usage passed your amount** (`insights.daily_alert`,
  [insights.md](insights.md#spending-alert)): once a day; a tap opens the usage.
- **A workflow item handed back**: a plan or a change ready for review, a
  review round finished, a draft PR to validate. Only an agent's move
  notifies, never your own click, and the agent's *finished its turn* is not
  sent as well. A tap opens the item.
- **Where it works**: Web Push needs a secure page. Open the page at an
  https address — `tailscale serve`, a Cloudflare or ngrok tunnel, or your
  own server (*From anywhere*) — not `http://<LAN address>`. On an iPhone or
  iPad (iOS 16.4 or later), add the page to the Home Screen (Share → Add to
  Home Screen) and open it from there; Safari in a tab has no notifications.
  Android browsers and desktop browsers subscribe from a tab.
- **Which machine**: a subscription belongs to the address the page is
  opened at, so a page notifies only for the clash that serves it. A phone
  watching two machines turns notifications on in each machine's own page.
- **What leaves the machine**: the notification (session name, what happened,
  the page path to open) goes from clash to the phone's push service —
  Apple's, Google's, Mozilla's or Microsoft's, whichever the browser uses —
  encrypted for that phone alone (RFC 8291): the push service sees who it
  is for and when, never what it says. clash posts only to those services'
  addresses, so a device cannot make clash post anywhere else.
- **Turning it off**: **Turn off** on the phone, unlinking the device, or
  the setting. A subscription the push service reports gone (the app
  removed, permission withdrawn) is dropped at the next send. Settings →
  Remote access marks a device that turned them on with 🔔.

clash signs its pushes with its own key (VAPID, RFC 8292), made on first use
and kept in `<clash data>/remote-push.json` (0600). Removing that file makes
a new key, and every device then turns notifications on again.

## When clash is closed

A paired phone that finds no answer cannot tell a closed clash from a computer
that is asleep or off the network. Turn on **Answer while clash is closed**
in Settings → Remote access (`remote.helper`, off by default, macOS only) and
a small helper takes the page over whenever clash is not running: the phone
then says *clash is closed on <machine>* and, with **Allow actions** on,
offers **▶ Start clash**, which opens the app on the Mac as a click in the
Dock would.

- **What it is**: clash's own binary run as `clash-gui --remote-helper` by a
  login item (a launchd agent, `~/Library/LaunchAgents/dev.clash.remote-helper.plist`),
  written when the setting is turned on and removed when it is turned off.
- **Who holds the port**: clash, whenever it runs. Before it binds
  `remote.bind` it asks the helper to let go (over `<clash data>/remote-helper.sock`,
  0600), and the helper stays off until that clash has exited; then it binds
  the same address again within a couple of seconds.
- **What it answers**: the page, `/api/status` and `/api/state` (with
  `closed: true`, no sessions, no items), `/api/appearance` (the look the
  desktop last pushed, kept in `<clash data>/remote-appearance.json`) and
  `/api/launch`, to paired devices only — the same device file and the same
  constant-time token check as clash's own server. Everything else is 503.
- **Where it is reached**: at `remote.bind`. A tunnel clash runs stops with
  clash, so from outside your network the closed state is seen only through
  a proxy or tunnel you run yourself.
- **A start** is refused with 403 while actions are off, and runs at most once
  every 30 seconds (a second tap answers 202 and starts nothing).

## Answering a paired clash from the desktop

The Machines view does what the phone does, for every clash paired with this
one (that clash must have **Allow actions** on):

- Each connected card lists **what waits on you there**, as the inbox's own
  rows (up to eight).
- **A session row** opens a tab: its screen (live, like the phone's, drawn
  with your terminal palette), the prompt's options as buttons, the key bar, a
  queued follow-up and *Stash session*. An option, Enter, Esc, ⌃C and Stash
  take **a second click** within 3 seconds, like the phone's second tap.
- **A workflow row** opens its open decisions: answer by option, in your own
  words, or *Let the agent decide*. The answer reaches that item's next round
  on that clash.

Every call goes through the backend's `peer_call`, which holds the peer's
token. The webview names a call (`state`, `screen`, `keys`, `followup`,
`stash`, `decision`), never a path, and `application::remote::peer_route`
builds the request: only the phone page's routes, with each id kept inside
its path segment and a key from the named list. A refusal says why (actions
off, not paired, session gone).

## Setting it up

1. On the machine whose clash you want to see: **Settings → Remote access**, tick
   **Serve the remote page**.
2. Choose the address it listens on (`remote.bind`). Settings lists the ones
   this computer has, one click each:
   - **This computer only** (`127.0.0.1:7878`, the default). Another clash on the
     same machine can pair with it; your phone cannot reach it.
   - **Tailscale** (`100.x.y.z:7878`): every device on your tailnet, including
     your phone with the Tailscale app connected, over plain HTTP. It is
     offered only while Tailscale is up. For HTTPS (phone notifications need
     it) use *Reach this clash through Tailscale* instead
     ([Tailscale](#tailscale)); while it is on, the page listens on this
     computer's loopback whichever address is picked here.
   - **Local network** (a wired or Wi-Fi address — `en0` on macOS, `eth0`/`wlp2s0` on Linux — e.g. `10.0.0.12:7878`):
     your phone on the same Wi-Fi. Anyone else on that network can try the
     token too, and traffic is not encrypted (see below). Office and guest
     networks often block one device from reaching another, and then the page
     never loads.

   VM bridges and other VPN interfaces aren't offered, since a phone can't
   reach them. Any other `host:port` can still be typed in.
3. Pair, like a TV: **Pair a new device…** shows a **6-digit code** for two
   minutes, with the address devices reach this clash at (and a QR code of
   it). That address follows the connection that runs
   (`remote::device_address`): with a tunnel chosen, the tunnel's own address
   once it is up — never the Public address or this computer's, which belong to
   other routes; with none, the Public address when set, else the address
   the page listens on. Until a device can reach it (a tunnel still
   starting, a page on this computer only), *Pair* is off and Settings says why;
   an address that moves while the code shows (the tunnel comes up) moves
   the panel's address and QR code with it. On the device:
   - **a phone**: open the address (scan the QR code with the Camera app, or
     type it), then type the code (and a name for the phone, if you like).
     *Add to Home Screen* installs it as an app.
   - **another clash**: **Machines → Pair**, type the address and the code.

   The code works once. Five wrong codes close the window (start it again);
   *Cancel* closes it at once. Neither the address nor the QR code carries a
   secret: whoever has them still needs the code on this screen. When the
   address is on your local network, the panel says so (see *Plain HTTP*).

**Paired devices** lists every device — at most **Devices at most** of them
(`remote.max_devices`, 5 by default, up to 50). A full list refuses a new
pairing, on the desktop and at `/api/pair` (409, before the code is tried, so it
costs the window no attempt), until one is unlinked or the limit raised;
lowering the limit unlinks nobody. Each row shows its name, what it is (*iPhone ·
Safari*, *clash*), when it was paired and last seen. **Rename** it, or
**Unlink** it: its token stops working at once, and the other devices keep
theirs. **Unlink every device** locks everything out. A clash that had a
phone paired with the single token earlier versions shared keeps that
pairing working, as one device named *Paired before the device list*. A
pairing link from those versions (`#token=…`) no longer pairs anything: the
page only drops it from the address bar; unlink that device if the link
leaked.

The server starts, moves or stops as soon as you change the setting, whether in
Settings or by hand in `config.toml`. No restart is needed.

### From anywhere

Your phone can reach this clash away from its network through a tunnel or a
reverse proxy that forwards to `remote.bind`. Set **Public address**
(`remote.public_url`, `https://host[/path]`) to the address the tunnel gives
you, and with no tunnel of clash's chosen the pairing QR code and address
show it instead of the bind's (a tunnel clash runs shows its own). Only
an origin and a path prefix are taken: credentials, a query or a fragment are
refused, since the QR code is on screen. The server checks no `Host` header,
so it answers whatever name the tunnel forwards under; the bind can stay on
`127.0.0.1`, with the tunnel the only way in.

clash runs four tunnels itself, one at a time (`remote.tunnel`), each set up
under Settings → Connections → *Reach this clash*, where its card shows
whether it works:

- **Tailscale, run by clash (recommended)** — the page on your tailnet only,
  or public through Funnel. See below.
- **Cloudflare Tunnel, run by clash** — a free quick tunnel with no account,
  or a named tunnel at your own hostname. See below.
- **ngrok, run by clash** — see below.
- **Your own server, over ssh, run by clash** — see below.
- Any other tunnel or proxy works through **Public address**.

The four share one lifecycle — start with the remote server, follow it to a
new bind, restart on a settings change, stop with it or with clash's quit,
never retry a failed start on its own (change a setting or press **Retry**)
— behind one interface, `Provider` in `gui/src-tauri/src/tunnel/`, with one
implementation per tool.

A public address stays safe to pair over: a token comes only from the 6-digit
code on this screen (two minutes, five tries, once), and every other call
needs a token. What it adds is *who can try*: whoever finds it can spend a
window's five tries (closing it — open it again), and the tunnel's operator
relays the traffic, screens and keys included, decrypted at its edge. Prefer
Tailscale; keep `remote.control` off over a public tunnel unless you need it.

A device keeps the address it paired with: pair over the public address to
use it from anywhere (the same machine can be paired twice, once per address).

#### Tailscale

With **Reach this clash through Tailscale** (`remote.tunnel = "tailscale"`),
clash has Tailscale serve the page: `tailscale serve --bg` (or `tailscale
funnel --bg` with **Public, through Funnel**, `remote.tailscale_funnel`, off
by default and confirmed) forwarding `https://<mac>.<tailnet>.ts.net/` to the
remote page, with a certificate Tailscale provides. Tailscale keeps serving it
in the background; clash runs nothing long-lived, checks every 30 s that it
still serves the page (a dropped tailnet reads as *reconnecting*, and the
page is served again when it is back), and turns it off when the tunnel
stops — only while it is still clash's page that is served.

- **The page listens on this computer's loopback.** Tailscale forwards to the
  page there, so while the Tailscale (or SSH) tunnel is on, the server
  listens on `127.0.0.1:<port>` whatever `remote.bind` names, and Settings'
  status line says so (`tunnel::server_addr`): the macOS Tailscale app's network
  extension never answers a proxy to the machine's own tailnet address — the
  HTTPS address took the connection and then hung, pairing included — and a
  tunnelled request must arrive from loopback for the pairing guard to tell
  callers apart. Devices open the `ts.net` address, not `100.x.y.z:7878`.
- **Serve is private.** Without Funnel only devices signed in to your
  tailnet open the page, so it is not confirmed as public. The phone needs
  the Tailscale app, signed in to the same account.
- **Checks before serving.** Tailscale running and signed in, a MagicDNS name,
  HTTPS certificates on, and for Funnel the tailnet's `funnel` attribute;
  each missing one is said with the admin console page that fixes it
  (**Open the admin page** on the card). When `tailscale serve` waits for a
  feature the tailnet has not turned on, clash stops it and offers the link it
  printed.
- **Nothing of yours is replaced.** Another page already served at the
  machine's HTTPS address refuses the start, naming it.
- **The binary.** `tailscale` on `PATH`, else, on macOS, the Tailscale app's own CLI
  (`/Applications/Tailscale.app/Contents/MacOS/Tailscale`); `remote.tailscale_path`
  names another.

#### Cloudflare Tunnel

With **Reach this clash through Cloudflare Tunnel** (`remote.tunnel =
"cloudflare"`, confirmed: the page is public), clash runs `cloudflared
tunnel --no-autoupdate` with the remote server and supervises it like ngrok.

- **A quick tunnel** (no token): no account, a `https://*.trycloudflare.com`
  address read from cloudflared's log. It changes at every start, so the
  status says when devices paired at the old one must pair again
  (`~/.clash/cloudflare-url` holds the last one).
- **A named tunnel** (`remote.cloudflare_token`, write-only, handed to
  cloudflared as `TUNNEL_TOKEN`, never on the command line; pasting the
  dashboard's whole install command keeps only its token): its public
  hostname, set in Cloudflare's dashboard to forward to
  `http://127.0.0.1:<port>`, is the **Hostname** field (`remote.public_url`),
  which goes in the QR code. The address is the same at every start.
- **Status.** *Online* once cloudflared registers a connection to Cloudflare's
  edge; its error lines read as *reconnecting* (it retries on its own); an
  exit says its last error. The pid is kept in `~/.clash/cloudflared.pid`
  so a crashed clash's cloudflared is stopped at the next start.

#### ngrok

With **Reach this clash from anywhere through ngrok** (`remote.tunnel =
"ngrok"`, off by default and confirmed when turned on), clash runs ngrok
itself: it starts with the remote server, follows it to a new bind, and stops
with it, with clash's quit, or when the setting goes off. Its `https://`
address goes in the pairing QR code and address, in place of
`remote.public_url` (the Public address field is disabled meanwhile).
Its card in Settings → Connections says whether ngrok was found (and its
version) and what the tunnel is doing: starting, online at its address,
reconnecting (ngrok retries a dropped session on its own), or stopped with
the reason.

- **ngrok's own setup is used as it is.** `brew install ngrok` and
  `ngrok config add-authtoken <token>` once (a free account at ngrok.com) are
  all it takes: clash passes your `ngrok.yml` along and Settings says where
  the authtoken was found (`ngrok.yml` or `NGROK_AUTHTOKEN`). Without a
  domain, ngrok uses the one it gives your account — on current accounts a
  static domain, the same at every start — and clash remembers it
  (`~/.clash/ngrok-url`) to show it before the tunnel runs. If a start
  ever lands on another address, the status says so: devices paired at the
  old one must pair again.
- **Overrides.** `remote.ngrok_domain` (another domain reserved on your
  account), `remote.ngrok_authtoken` (write-only: the page only learns
  whether one is stored; handed to ngrok as `NGROK_AUTHTOKEN`, never on the
  command line) and `remote.ngrok_path` (a binary not on `PATH`,
  `/opt/homebrew/bin` or `/usr/local/bin`).
- **What clash turns off.** ngrok runs with `--inspect=false` (its inspector
  would record every request, device tokens included) and with a config
  overlay clash writes to `~/.clash/ngrok-clash.yml`, merged after your
  own `ngrok.yml`, that sets `web_addr: false`: no local agent API on
  `127.0.0.1:4040`, where any process could list or open tunnels. clash never
  edits your `ngrok.yml`.
- **Errors say the fix.** A missing or refused authtoken, a second agent on a
  free account, a domain that is not yours or already online: each reads as
  what to do, with ngrok's `ERR_NGROK_…` code. A failed start is not retried
  on its own — change a setting or press **Retry**.
- **The browser warning.** ngrok's free tier shows a warning page before the
  first visit to the page; continue once. The page's API calls send
  `ngrok-skip-browser-warning`, so they never get it.
- **A crash.** clash records ngrok's pid in `~/.clash/ngrok.pid`; the
  next start stops an ngrok left behind, only if it is still an ngrok
  orphaned by its clash.

#### Your own server (SSH)

With a server of your own (a small VPS) and a domain name, clash reaches it
with nothing but `ssh`: **Settings → Connections → Reach this clash → Your
own server** (`remote.tunnel = "ssh"`, off by default and confirmed when
turned on). Two fields:

- **Your server**: what you would type after `ssh` — `user@host`, or a name
  from your `~/.ssh/config`. clash uses your own keys and agent and stores
  none of them. *Set it up for me* needs a **Linux** server (below); the
  tunnel itself works with any server running sshd.
- **Password**: for a server that has no key of yours. clash never stores
  it. ssh first tries your keys with `BatchMode`; when the server refuses
  and its `Permission denied (…)` lists `password` or
  `keyboard-interactive`, clash shows a dialog asking for it (from the
  tunnel starting, from **Check now**, or from **Enter password…**). The
  password is then held in clash's memory, for that server only, until
  clash quits, so a dropped tunnel can reconnect without asking. It is
  never written to disk, never put on a command line or in an environment
  variable. A server that refuses it makes clash forget it and ask again;
  changing *Your server* or **Forget** drops it. ssh reads it through
  `SSH_ASKPASS` (`SSH_ASKPASS_REQUIRE=force`): a helper clash writes,
  `remote-ssh-askpass` (no secret in it), reads a named pipe that clash
  creates owner-only for that one ssh, in an owner-only folder
  (`ssh-askpass/`). clash writes the password into the pipe once, when ssh
  asks, and removes the pipe after that, when the ssh exits, or after a
  minute. The data goes through the kernel and never reaches a disk. The
  helper refuses every other question (a new host key to accept, a key's
  passphrase), so those fail as they do without a password. Keys are still
  tried first, and ssh asks for the password once
  (`NumberOfPasswordPrompts=1`), so a wrong one fails at once. A password
  an older clash saved (`remote-ssh-password`) is deleted at startup.
- **Your domain**: a name you own, pointed at the server
  (`clash.example.com`). It is stored as `remote.public_url`
  (`https://<domain>`, or `https://<domain>:<port>` when the server's setup
  had to serve on another port), so it is what the pairing QR code shows.

While the remote page is on, clash runs
`ssh -N -R 127.0.0.1:<remote port>:127.0.0.1:<bind port> <server>`: the
server's loopback port (`remote.ssh_remote_port`, 7878) leads back to this
clash, and a reverse proxy on the server serves the domain over HTTPS to that
port. While it is on, the page listens on this computer's loopback whatever
`remote.bind` names ([Tailscale](#tailscale) says why). The tunnel follows the remote server like ngrok's does (starts with it,
moves with the bind, stops with it or with clash). A dropped connection is
retried by itself, waiting 2, 4, 8… up to 60 seconds; a failure a retry
cannot fix (the key refused, the host key changed, the port taken by
something else, no ssh binary) stops and says what to do, until a setting
changes or **Retry**. clash records ssh's pid in `ssh-tunnel.pid` and stops
one a crash left behind.

The card's checklist ticks by itself, in both setup modes:

1. **Server reachable over ssh.**
2. **Server set up.**
3. **DNS points at the server**: until the domain resolves to the server's
   address it says exactly what to create, e.g. *Point clash.example.com at
   203.0.113.7 (an A record at your DNS provider)*.
4. **Tunnel connected.**
5. **Public address answers**: `https://<domain>[:port]/api/status` is this
   clash. On a port other than 443, no answer says to open that port in the
   server's firewall and in the cloud provider's.

**Check now** logs in once and runs one `sh -c` probe, whatever the login
shell. The probe reports the system (`uname -s` and `/etc/os-release`),
whether clash's Caddyfile serves the domain and which ports it names, and
which TCP ports are listening (`ss`, else `netstat`). The checklist then
names the system (*`me@vps` logs in: Ubuntu 24.04 LTS (Debian / Ubuntu)*).

**The server's side** is a choice (`remote.ssh_setup`):

- **Set it up for me** (`auto`), **Linux servers only**. The script is
  written for the distribution the last **Check now** found, so the button
  waits for a check. A server that is not Linux (macOS, FreeBSD…) gets
  *clash sets up Linux servers only* on *Server set up* and is pointed at
  the manual mode. *Set up my server…* shows the script in full first
  (*This is what will run on <server>*), with what it is written for, the
  ports, and what it asks. It then runs the script in a clash terminal tab
  with a single ssh login that sends the script base64-encoded and runs it
  with a tty. That one login is answered by the password clash holds, if
  any, and `sudo` and the script's own questions can be answered in the
  tab. The script:

  - stops unless it runs on Linux, and on the os-release `ID` clash saw;
  - when Docker is missing, asks before installing it with the
    distribution's own packages:

    | Family | Install |
    |---|---|
    | Debian, Ubuntu (and their derivatives) | `apt-get install -y docker.io` |
    | Fedora | `dnf install -y moby-engine` |
    | RHEL, Rocky, Alma, CentOS, Oracle | Docker's `docker-ce` repository (`rhel` for RHEL, `centos` for the others) |
    | Amazon Linux | `dnf install -y docker` (or `yum`) |
    | Alpine | `apk add docker` (OpenRC) |
    | Arch, Manjaro | `pacman -S docker` |
    | openSUSE, SLES | `zypper install docker` |

    Another Linux gets no install: Docker must already be there. Then it
    starts Docker with systemd, or OpenRC on Alpine.
  - refuses ports something else holds right now (*press Check now*);
  - writes `~/clash-tunnel/Caddyfile`, for example:

    ```
    clash.example.com {
        reverse_proxy 127.0.0.1:7878
    }
    ```

  - when ufw or firewalld is on, asks before opening the two ports;
  - runs `caddy:2-alpine` as the container `clash-caddy` (`docker run
    --network host --restart unless-stopped`, mounts labelled `z` for
    SELinux on Fedora and the RHEL family). It replaces the compose
    container and `docker-compose.yml` that an older clash's setup made.

  **Ports.** The check reads what listens on the server. Caddy takes 443
  for HTTPS and 80 for HTTP when they are free. When something else holds
  one of them (nginx, apache), it takes the next free one of 8443, 9443,
  10443 (HTTPS) or 8080, 8880, 10080 (HTTP), and turns off the certificate
  challenge that port would break: Let's Encrypt only calls on 80 (HTTP-01)
  and 443 (TLS-ALPN-01). The Caddyfile then carries `https_port` /
  `http_port` and `cert_issuer acme { disable_…_challenge }`. When 443 is
  moved, the public address carries the port (`https://<domain>:8443`), and
  clash writes it into `remote.public_url` at setup time and after every
  check of a server it set up. When both 80 and 443 are taken, no
  certificate can be issued: the step says so and points to the manual
  mode, so you can add the domain to the web server that holds them. A
  re-run keeps the ports clash's Caddy already holds.

  Caddy gets and renews the certificate itself. The script can be run
  again, and ends with `clash-setup: done`. *Email for certificate notices*
  (`remote.ssh_email`, under Advanced, never prefilled) adds `email …` to
  the global block; empty gives Let's Encrypt no address.
- **I'll set it up myself** (`manual`). clash runs nothing on the server.
  The card shows the same files and commands with the values filled in, each
  with **Copy**, and **Copy all as a shell script**: make `~/clash-tunnel`,
  write the two files, `docker compose up -d` — or, without compose:

  ```sh
  docker run -d --name clash-caddy --network host --restart unless-stopped -v $PWD/Caddyfile:/etc/caddy/Caddyfile:ro -v $PWD/data:/data -v $PWD/config:/config caddy:2-alpine
  ```

  then the DNS record. Any other reverse proxy works as well: it only has to
  serve `https://<domain>` and forward to `127.0.0.1:<remote port>`. In this
  mode *Server set up* is judged from outside, by the public address
  answering.

Behind the proxy every request reaches clash from loopback, so the wrong-code
lockout reads the caller from the last `X-Forwarded-For` entry, which Caddy
sets: each device keeps its own address. The public-address trade-offs above
apply; keep `remote.control` off.

No server? **Cloudflare Tunnel** gives a public address without one, run by
clash too ([Cloudflare Tunnel](#cloudflare-tunnel)).

## Security model

- **Off by default.** Nothing listens until you enable it, and the default
  address is loopback. A repository's `.clash/config.toml` can't turn it on:
  `remote.*` is not project-overridable.
- **One token per device.** Each is 32 random bytes from the OS, made when
  that device pairs, stored in `~/.clash/remote-devices.json` with
  mode 0600, and never logged or shown on this machine. A file that no
  longer reads is moved to `remote-devices.json.bad` (its devices then pair
  again) rather than written over. Every `/api/*` call
  but `/api/pair` must send `Authorization: Bearer <token>`, compared against
  every device's in constant time (`find_device`). A `remote-token` file — the
  single token every device shared before each had its own — is adopted once
  as one device, then removed. The page itself (HTML/JS) is public; it
  shows nothing without a token. The one other public route is a keeper's
  webhook. It refuses every request unless `keepers.webhooks` is on (off by
  default), and then answers only when the HMAC signature matches that
  keeper's secret (`docs/keepers.md` → *Webhook*).
- **Pairing by code, never by link.** A token is handed out only as the
  answer to `POST /api/pair` with the code shown on this machine's screen:
  six digits from the OS's random source, valid for 120 s, compared in
  constant time, used once. A wrong code costs 600 ms and one of five tries;
  the fifth closes the window. So a guesser on the network has 5 tries in a
  million per window, and the worst it can do is close the window (open it
  again). Nothing secret is ever put in a URL, a QR code or the clipboard.
- **Three wrong codes block a device for an hour.** It is recognized by
  three marks, any one of which matches: its address, the random id the
  page keeps for itself, and on this computer's own network its MAC address
  (read from `arp`, or `/proc/net/arp` on Linux). Behind ngrok, the address is the last
  `X-Forwarded-For` entry, which ngrok appends. The header is trusted only
  from a connection made by this computer itself (loopback, or its own address).
  A code sent while no window is open counts as a wrong one, so a device
  polling for the next window is blocked before it opens and cannot spend
  its tries. A blocked device is refused before its code is tried, so it
  costs the window nothing, and the desktop shows a notification. **Settings → Remote access → Wrong pairing codes** lists these
  devices: **Unlock** lifts a block, **Block for good** keeps one out
  until it is unlocked. The list is kept in `~/.clash/remote-blocks.json`
  (0600; at most 200 entries, and a block is never dropped to make room).
  None of these marks is proof of identity. A MAC is visible only on the
  local network (iPhones and Android phones use a private one per network),
  and a page id is whatever the page sends. The block slows a guesser down;
  the 6-digit code and its 120 s window are what keep it out.
- **A bounded device list.** At most `remote.max_devices` devices (5 by
  default) hold a token; the pair route refuses past it before the code is
  tried.
- **No device, no answers.** With nothing paired the page still loads, and
  every API call is refused.
- **Unlink** one device when it is lost: that device reads *not paired* at
  once; the others are untouched. A device's last-seen time is saved off the
  request, at most once a minute, from the list as it is when the save runs
  (under its lock), never from a copy taken at the request: a copy would bring
  back a device unlinked in between.
- **Peers' tokens stay in the backend.** The Machines view's paired instances
  live in `~/.clash/remote-peers.json` (0600). The webview only ever
  sees their names and URLs.
- **A peer is untrusted input.** What a paired clash answers is rendered as
  text, its counts are coerced to numbers (`instanceView`) and its terminal
  size is bounded (`termSize`, 500 × 300) before anything is drawn: a
  compromised peer must not reach this GUI's webview, where the Tauri bridge
  lives.
- **Read-only unless you allow actions.** With `remote.actions` off the API
  has its GET routes and no way to change anything. With it on, the action
  routes act on a session — only on one the GUI lists — and the screen route
  shows its terminal. Every action route checks the token, then the setting,
  then the session, before it reads or does anything (a source test pins the
  order).
- **Allowing actions is allowing agents to run.** A device that may answer a
  permission prompt, queue a follow-up or start a session in a folder is
  driving an agent that runs commands as you; turning it on asks to confirm.
  What stays out of reach without `remote.control` is *typing*: the keys
  route accepts a fixed list (`1`–`9`, `enter`, `esc`, `ctrl-c`, `ctrl-d`,
  `ctrl-l`, `tab`, `shift-tab`, `alt-shift-p`, the arrows, `backspace`, `space`), and a
  follow-up goes through the prompt queue — delivered only at the session's
  idle prompt, as a bracketed paste with control bytes stripped. Only
  `remote.control` (confirmed too) opens the `input` route, which types any
  text, 16 KB at a time, into shells as well.
- **The Conversation routes are the desktop's commands.** `turns`, `image`, `say`,
  `conv-key`, `conv-mode`, `conv-dialog`, `commands`, `models`, `question` and the queue's list and cancel run the
  same functions as `get_session_turns`, `get_session_image` and the `conversation_*` commands
  (`gui/src-tauri/src/conversation.rs`), through `refuse` first. `say` with
  `when: auto` is the follow-up queue's rule (an idle prompt, nothing
  waiting ahead, no question on screen, else it waits), so it needs only
  `remote.actions`; `when: now` writes into a turn in progress and needs
  `remote.control`. A message is 16 KB at most and stripped of control bytes
  (`conversation_input::prepare`), keys are the fixed list, a subagent id
  that is not plain letters, digits, `-`, `_` and `.` is refused before it
  reaches a path, and the queue routes show and drop only the named
  session's own follow-ups.
- **Bounded.** At most 64 connections at once (one more is closed on
  accept), 10 s to send a request's headers (a client trickling them is
  dropped — `axum::serve` would have waited forever), 64 KB per request body
  (413 past it), and 16 held screen watches across every device (429 past
  them; the page retries).
- **Workflow actions are a fixed list.** The action route takes one of seven
  ops, each with its fields allowlisted (an unknown op or field is 400), and
  checks it against the item's status before anything runs (409 with the
  reason otherwise). No op names a phase, a status to move to, a branch, a
  PR or a command. The phone can launch the agents the stage already calls
  for, never a PR phase, and nothing it does posts to a forge or deletes
  anything. The document route serves nine named files of an item the GUI
  lists (`plan.md`, `handoff.md`, `review.md`, `agent-review.md`,
  `explain-plan.md`, `explain-diff.md`, `drift.md`, and the two drawn
  overviews `explain-plan.html` and `explain-diff.html`). The page renders
  the markdown through DOMPurify with no scripts, styles, forms, images or
  frames, and a link opens only as an `https:` tab of its own. As on the
  desktop, code fences are then coloured and `mermaid` fences drawn
  (`securityLevel: "strict"`), with the desktop's own libraries, fetched
  from this server the first time a document needs one; a fence that
  cannot be drawn stays as code. A drawn
  overview is served as plain text and shown in an
  `<iframe sandbox="allow-same-origin" srcdoc>` with no `allow-scripts`, as
  the desktop does: nothing in it runs, it never enters the page's own
  markup, and its links leave the same way. The levels under an overview
  (`explain-diff/<id>.html`) are not served.
- **Plain HTTP.** The server speaks HTTP, not HTTPS. Over Tailscale that is
  fine: the tailnet encrypts and authenticates every packet. On a LAN or
  anything else, the token, the screens and what you type travel in clear,
  so prefer Tailscale; the pairing panel warns when its address is not one.
  An HTTPS tunnel in front of it (*From anywhere*) encrypts the way there;
  the panel then warns that the address may be public instead.
- **Notifications go only to push services.** A device can ask for
  notifications to itself and nothing else; the push routes need the token
  and `remote.push`, never `remote.actions`. A subscription naming any
  address but Apple's, Google's, Mozilla's or Microsoft's push service is
  refused (`web_push::endpoint_allowed`), and the payload is encrypted for
  the phone (*Notifications*).
- **CORS is open (`*`).** A phone page served by one instance polls the
  others, so the API answers any origin. The bearer token, never a cookie, is
  what authorizes a call, so a foreign page gains nothing without it — at
  most it can spend the pairing window's tries.

## API

| Route | Auth | Answer |
|---|---|---|
| `GET /remote/` (+ `remote.js`, `remote-model.js`, `remote-wf.js`, `attention.js`, `status-info.js`, `wf-decisions.js`, `wf-pipeline.js`, `wf-prs.js`, `keepers.js`, `conversation.js`, `composer.js`, `image-viewer.js`, `conv-view.js`, `loader.js`, `insights-usage.js`, `usage-view.js`, `insight-card.js`, `icons.js`, `marked.js`, `purify.js`, `style.css`, `xterm.js`, `xterm.css`, `logo.svg`, `icon.png`, `manifest.webmanifest`, `sw.js`) | none | the remote page, the desktop's own assets it uses, what installs it as an app, and the service worker that shows notifications |
| `POST /api/pair` | none — the code | `{ "code": "424242", "name": "iPhone", "device": "<page id>" }` → `{ token, name, host }`; a wrong code is 403 (`wrong code — N tries left`), no open window 410, a full device list 409 (`remote.max_devices`), a blocked device 429 (the third wrong code in a row included) |
| `GET /api/push` | token | `{ enabled, key, subscribed }`: whether this clash sends notifications (`remote.push`), the key a subscription is made with (base64url), and whether the calling device has one |
| `POST /api/push/subscribe` | token + push | the browser's `PushSubscription` as JSON (`{ endpoint, keys: { p256dh, auth } }`) → 204; an endpoint that is not a known push service, or a key that is not a P-256 point, is 400; `remote.push` off is 403 |
| `POST /api/push/unsubscribe` | token | 204: the calling device's subscription dropped (works with `remote.push` off) |
| `POST /api/push/test` | token + push | 204 once a test notification is accepted by the push service; 409 when this device has none, 502 with the reason when the service refused |
| `GET /api/appearance` | token | the look the desktop last pushed: `{ theme, light, vars, terminal }` (`{}` before the first) |
| `GET /api/status` | token | `{ app: "clash", hostname, version, pid, startedAt, now, sessionsRunning, needsYou }`, plus `closed: true` when the helper answers for a closed clash |
| `POST /api/launch` | token + actions | helper only (*When clash is closed*): 202 once clash is being started (at most once per 30 s); 502 with the reason when it could not be |
| `GET /api/state` | token | `{ status, sessions, workflows, workspaces, read, insights, suggestions, usageDays, allow, hash }`: the lists the GUI last built, the keys of the Inbox rows the desktop hides as read (`read`), the new Insights suggestions as the desktop last pushed them (`insights`: `null`, or `{ runId, finishedAt, items }`, each item `{ identity, kind, kindLabel, title, why, saves, act, remote }`), every open one as its page groups them (`suggestions`: `null`, or `{ runId, finishedAt, summary, groups: [{ id, label, hint, cards }] }`, each card insights.js `insightCard` plus `remote`; each list dropped past 128 KB), the period the Usage view opens on (`usageDays`, `insights.days`), the folder a new session starts in (`defaultCwd`, `sessions.default_cwd`; empty when unset), its workspaces' names and owned session ids (`{ list, active }`, nothing else of gui-state.json), what this device may do (`allow: { actions, control, teams }`) and the state's fingerprint. With `?after=<hash>&wait=<s>` the answer is held until the state differs from that one, up to `wait` seconds (10 by default, 15 at most); past 16 held watches, 429 |
| `GET /api/sessions/{id}/history` | token + actions | `{ ansi, rows, total, cols }`: the newest `?rows=` rows (500 by default) of scrollback above the screen; `ansi` = base64 of bytes that draw them on a blank terminal `cols` wide and `rows` tall, `total` = rows there are (at most 10,000). Older rows come by asking for more, never as a page of their own |
| `GET /api/sessions/{id}/screen` | token + actions | `{ lines, prompt, view, hash }`: the visible rows; `{ question, choices: [{ key, label }] }` when a numbered prompt is on screen (else `null`); `view`, the screen with its colours (`{ ansi, cols, rows, cursor, cursor_hidden, mouse }`, `ansi` = base64 of bytes that redraw it, `mouse` = how the app on screen reads the mouse, `sgr`, `utf8` or `x10`, empty when it does not); and `hash`, its fingerprint. With `?after=<hash>&wait=<s>` the answer is held until the screen differs from that one, up to `wait` seconds (10 by default, 15 at most); past 16 held watches, 429 |
| `POST /api/sessions` | token + actions | `{ "cwd": "/path", "name": "…", "agent": "claude", "model": "claude-opus-5-6", "mode": "plan mode", "workspace": "main", "first": "…" }` → `{ id, queued }`: a new session there, started on that model (empty or absent = the agent's default; one the agent could not be given is 400) and in that mode (one of the agent's `startModes` in `/api/state`; the same rules), filed in the desktop workspace of that name (the active one when none matches; the page sends the one picked in its session list); `first` is queued as its first message (`queued` says so); not a folder, or a name or a workspace past 200 characters, is 400 |
| `GET /api/models/{agent}` | token + actions | `[{ value, label, detail, group, efforts? }]`: the models a new session of that agent can start on, *Default* (an empty value) first |
| `POST /api/sessions/{id}/start` · `/reload` · `/kill` | token + actions | 204: start a stashed session (resume), restart it on the newest binary, stop and remove it (the route keeps its name) |
| `POST /api/sessions/{id}/input` | token + actions + control | `{ "text": "ls\r" }` → 204: typed as is; `{ "text": "…", "submit": true }` sends it as one bracketed paste followed by Enter (control bytes stripped); empty or over 16 KB is 400, typing off is 403 |
| `GET /api/teams` | token | `{ enabled, presets: [{ id, name, about, project, roles, prompts: [{ id, label, text }] }] }`: the team presets, as a start form needs them (no role bodies, gates or tools); `presets` is empty while teams are off |
| `POST /api/teams/{id}/start` | token + actions | `{ "promptId": "…", "text": "…", "cwd": "/path" }` (all optional; `text` replaces the prompt's own, `cwd` the preset's project) → `{ id }`, the lead's session; 400 with the reason for a prompt over 8000 characters, a folder that is not an absolute path, or whatever the desktop's *Start a team* refuses (no such preset, teams off, not a folder) |
| `POST /api/sessions/{id}/keys` | token + actions | `{ "key": "1" }` → 204; an unknown key is 400 |
| `POST /api/sessions/{id}/scroll` | token + actions | `{ "turns": -3, "col": 10, "row": 4 }` → 204: turn the mouse wheel over the screen (`turns` < 0 scrolls up, at most 30 a call, at the 0-based cell, kept on the screen), as reports in the screen's own encoding built by `wheel_bytes`, never bytes from the device; a screen that reads no mouse is 409 `no-mouse:` |
| `POST /api/sessions/{id}/fit` | token + actions | `{ "cols": 47, "rows": 34 }` → 204: size the session for the phone (outside 30–300 × 8–200 is 400); `{ "release": true }` gives the desktop its size back |
| `POST /api/sessions/{id}/followup` | token + actions | `{ "text": "…" }` → `{ queued }` |
| `GET /api/sessions/{id}/subagents` | token + actions | the session's subagents as cards, what the desktop's `get_subagent_cards` answers; one is read in full by `/turns?agent=<id>` |
| `GET /api/sessions/{id}/image` | token + actions | `?image=<id>&agent=` → what the desktop's `get_session_image` answers: `{ mime, data }`, one picture a turn names (`images[].id`), base64; an id that is not `<line id>:<n>` is 400 |
| `GET /api/sessions/{id}/turns` | token + actions | `?count=&stamp=&agent=&wait=` → what the desktop's `get_session_turns` answers: `{ turns, total, plan, stamp, model, caps }`, the transcript flattened into turns (the newest `count`, 30 by default, 5000 at most), the session's `plan` as it stands and `caps`, what the session's agent can do (`blocked` says no message or key can be sent: `foreign` or `stopped`); with `stamp` current, `{ caps }` alone. `wait` (ms, 5000 at most) holds a read whose `stamp` is current until the transcript changes, so the page shows a line as soon as the agent writes it (docs/gui.md → *Live*). `agent` reads one of the session's subagents instead; an id that cannot name a transcript, or a count or a wait that is not a number, is 400 |
| `POST /api/sessions/{id}/say` | token + actions (`now`: + control) | `{ "text": "…", "when": "auto" }` → `{ outcome, queued }` as the desktop's composer: `outcome` is `sent` (pasted now), `queued` (waits for an idle prompt) or `started` (a stashed session was started, then queued). `when` is `auto` (default; the follow-up queue's rule, so it never lands in a working session) or `now` (interjects into a working session: needs `remote.control`, else 403). Over 16 KB or an unknown `when` is 400; a refusal is 409 with its text, which leads with `empty:`, `prompting:`, `busy:`, `foreign:`, `stopped:` or `queue-full:` |
| `POST /api/sessions/{id}/conv-key` | token + actions | `{ "key": "esc", "shown": { question, choices } }` → 204: one named key (the `keys` list) from the Conversation view; a digit is pressed only while the question in `shown` is still the one on screen, any other key but the agent's stop key only while none is. Refusals are 409 (`screen-changed:`, `prompting:`, `stop-again:`, `foreign:`, `stopped:`); an unknown key is 400 |
| `POST /api/sessions/{id}/conv-mode` | token + actions | `{ "mode": "plan mode" }` → the mode it ends in, as a JSON string (`conversation_mode`) |
| `POST /api/sessions/{id}/conv-dialog` | token + actions | `{ "op": { "kind": "type", "key": "3", "text": "…" }, "shown": { … } }` → 204: an action on the dialog the question card showed, beyond a digit (`conversation_dialog`): `type` (a typed answer, one line), `submit` (a checkbox list's confirming row), `back` / `next` (the dialog's questions). Refused with `screen-changed:` (409) when the screen shows another dialog. |
| `POST /api/sessions/{id}/resume-later` | token + actions | `{ at }` (epoch ms): have a session stopped on its usage limit go on after the reset; 409 when it is not, or the reset is unknown |
| `GET /api/sessions/{id}/diff?since=branch` | token + actions | `{ text, against, more }`: the unified diff of the session's folder against `HEAD`, or since its branch left the default one; `more` counts the files left out past 1 MB. 409 with `not-a-repo:`, `no-commits:` or `missing-dir:` when there is nothing to compare |
| `GET /api/workflows/{project}/{slug}/diff` | token + actions | the same for a workflow item, as its Diff tab shows it |
| `GET /api/search?q=` | token + actions | `{ found, searched, total }`: the past conversations answering the query |
| `POST /api/sessions/{id}/prompts` | token + actions | `{ was, prompt: { name, text } \| null }` → 204: save, rename or delete a saved prompt; 409 with the reason when refused |
| `GET /api/sessions/{id}/commands` | token + actions | `[{ name, description, source, text? }]` (`name` without the slash): the `/` menu of the session's agent (built-ins, skills, custom commands) |
| `GET /api/sessions/{id}/models` | token + actions | `[{ value, label, detail, group }]`: the models the session's agent can be switched to with its model command (`caps.modelSwitch`); empty where the agent has none |
| `GET /api/sessions/{id}/question` | token + actions | `{ prompt, hash, mode, lines, panel }`: the numbered question on the session's screen now (`null` when none), the screen's text (`lines`, bounded) and the panel it holds in place of the input box (`panel`, empty when none), which the view reads to keep a built-in command's answer; `foreign:` or `stopped:` is 409. `?above=1` leads `lines` with the scrollback. Held with `?after=<hash>&wait=<s>` like `/screen`, on the same 16 slots |
| `GET /api/sessions/{id}/queued` | token + actions | `{ queued: ["…"] }`: the follow-ups waiting for this session, oldest first |
| `POST /api/sessions/{id}/queued/cancel` | token + actions | `{ "index": 0 }` → `{ queued }`, the count left; a position a delivery has moved is 409 |
| `POST /api/sessions/{id}/upload?name=<file name>` | token + actions | the file's bytes as the body (up to 25 MB, 120 s to arrive; every other body is 64 KB, 10 s) → `{ path }`: kept under `<clash data>/drops/` with the name reduced to `[A-Za-z0-9._-]`, as a file dropped on the desktop is (`drops::save_dropped_file`). The Conversation composer attaches pasted or picked files this way and sends their paths ahead of the message; its thumbnail of the file is a `blob:` image, which the page's `img-src` allows. An empty body is 400 |
| `POST /api/sessions/{id}/stash` | token + actions | 204 |
| `POST /api/inbox/read` | token + actions | `{ key, read }`: mark an Inbox row read, or bring it back, on the desktop and every device. 204; 400 for an empty or over-long key |
| `POST /api/insights/act` | token + actions | `{ identity, what }`: decide on a suggestion in `insights` or `suggestions` — `done`, `dismiss`, or `act` (start it) for one marked `remote`. The desktop carries it out. 204; 400 for anything else |
| `GET /api/usage` | token | `?days=N` (clamped to 1–90; absent: `insights.days`) or `?day=YYYY-MM-DD`, and `&filter=<Filter as JSON>` → the [usage report](insights.md#usage), as the desktop's `insights_usage`; a filter that does not parse is 400, a day out of range 400 with the reason, a read while another runs 429 |
| `GET /api/usage/live` | token | `?filter=<Filter as JSON>` → the [live view](insights.md#usage), as `insights_usage_live`; 400 and 429 as above |
| `POST /api/workflows/{project}/{slug}/decisions/{id}` | token + actions | `{ "answer": "a) …" }` → the item's decisions; empty or over 4000 characters is 400 |
| `POST /api/workflows/{project}/{slug}/action` | token + actions | one op: `{"op":"launch"}`, `{"op":"approve-plan","launch":true}`, `{"op":"approve-done"}`, `{"op":"request-changes","note":"…","launch":true}`, `{"op":"end-round"}`, `{"op":"check","passes":["diff","drift"],"interactive":false}`, `{"op":"drop-decision","id":"D2"}` → `{}` (`{ session }` when it launched an agent); an unknown op or field is 400, one the stage does not allow is 409 with the reason |
| `GET /api/workflows/{project}/{slug}/docs/{name}` | token | the text of one of the nine named documents; any other name, or one not written yet, is 404 |
| `GET /api/keepers` | token | `{ settings, keepers, installed }`: the desktop's keeper list with each keeper's last 10 calls, folders left out, and the agent CLIs installed there |
| `POST /api/keepers/{id}/call` | token + actions | `{ "text": "…" }` → 204: a call, as if typed on the desktop; empty, over 4000 characters, keepers off or an unknown keeper is 400 |
| `POST /api/keepers/{id}/pause` | token + actions | `{ "mode": "full" \| "hold" \| "off" }` → 204: pause it fully, hold its calls, or resume it (`docs/keepers.md` → *Pausing and holding*) |
| `POST /api/keepers/{id}/clear` | token + actions | `{ "stop": false }` → 204: every waiting call (held or not), every waiting start request and every skipped call removed, and every result that needs you marked done; `"stop": true` also stops the run in progress with its agent's stop key |
| `POST /api/keepers/{id}/recall` | token + actions | `{ "call": "…" }` → 204: one of its calls, raised again |
| `POST /api/keepers/{id}/cancel` | token + actions | `{ "call": "…" }` → 204: a call still waiting is dropped |
| `POST /api/keepers/{id}/settle` | token + actions | `{ "call", "kind", "thing" }` → 204: a result that needs you is marked done |
| `POST /api/keepers/{id}/rule` | token + actions | `{ "proposal": "…", "accept": true }` → 204: a rule it proposed is accepted or declined |
| `POST /api/keepers/{id}/continue` | token + actions | `{ "agent": "omp" }` → 204: it goes on with another installed agent; its session stops |
| `POST /api/keepers/{id}/hook` | none — the signature | a keeper's [webhook](keepers.md#webhook): 202, or 401 (bad signature), 404 (`keepers.webhooks` off, or no such webhook), 409 (already delivered) |

Action routes answer 403 while `remote.actions` is off, 404 for a session or
workflow item the GUI does not list, and 502 when the daemon refused (a
stashed session has no screen). Any body over 64 KB is 413.

`needsYou` counts the inbox's session and workflow rows
(`application::remote::needs_you` mirrors `sessionReason` and
`workflowReasons` of `attentionRows`); team, keeper-result, proposal and
Insights rows are not in it. `/api/state` reads the GUI's caches: the session list
`list_sessions` last merged and the workflow list `list_workflow_items` last
returned. It never rebuilds them, so a phone poll can't run the session merge
or drain the prompt queue. A source test pins that. The data is as fresh as
the GUI's own refresh.

## Where the code is

- `src/application/remote.rs`: the pure half (token shape and constant-time
  check, bearer parsing, bind parsing, the pairing window and its codes
  (`open_pairing`, `try_code`), the address a device opens (`page_url`,
  `parse_origin`), the device and peer lists,
  `InstanceStatus`, `needs_you`, the named keys `key_bytes`,
  `screen_prompt`, which finds a numbered prompt's options on a screen (only with a dialog's shape: the agent's selection marker or a question line above, never a plain numbered list; OMP's boxed lists carry no number and are numbered by place), the
  state fingerprint and heartbeat rule (`state_hash`, `heartbeat_due`), a
  composer message's bytes (`typed_input`), and what a device may read of a
  team preset and send to start one (`team_card`, `team_start`)).
- The daemon's `Screen` request (`daemon/protocol.rs`, answered from the
  session's vt100 mirror): the screen as text, and as `ScreenView` (the same
  screen with its colours). The mirror keeps no scrollback (a vt100 row of a
  wide screen costs kilobytes); the daemon's `History` request rebuilds it on
  demand instead: `daemon::history::scrollback` replays the session's output
  history at its current size on the blocking pool (about 100 ms for 4 MB)
  and keeps each row as it scrolls off, as bytes that draw it. The phone
  draws them in an xterm of their own above the screen's
  (`pumpHistory`/`paintHistory` in `remote.js`; what to ask for next is the
  pure `historyAsk` in `remote-model.js`).
- `gui/src-tauri/src/remote.rs`: the server (axum routes behind its own
  accept loop, `serve`, which holds the limits above), the device file, the
  settings commands, the Machines view's commands, and the plain-HTTP client
  that polls peers. Every action route goes through `refuse` (token, setting,
  then a session or item the GUI lists: `Target::Item` for workflow items) and
  then the desktop's own command: `answer_workflow_decision` for decisions,
  `run_workflow_step` for a workflow op, `start_in_daemon` for a start,
  `queue_prompt` for a follow-up, `teams::team_start` for a team. Under
  `cfg(test)` its files (`data_dir()`) live in a temp folder, because the
  tests pair devices whose tokens are written in the source.
- `application::remote` also holds the device list (`PairedDevice`, whose
  push subscription lives on it — an endpoint belongs to one device), the
  address a device pairs at (`device_address`: the running tunnel's own
  address once it is up, else `remote.public_url`, else a non-loopback bind;
  an error turns *Pair* off with the reason) and the Public address check
  (`public_page_url`).
- `application::remote::peer_route` / `peer_call_error`: the Machines view's
  named calls on a peer, and what a refusal means.
- `src/application/remote_workflow.rs`: the workflow ops a device may send
  (`parse_op`), what each does at each stage (`plan`, `device_passes`), and
  the documents it may read (`DEVICE_DOCS`).
- `src/application/tunnel_services.rs`: Tailscale's and Cloudflare's pure
  halves — `tailscale status`/`serve status` parsing, the blockers and their
  admin pages, the conflict check, cloudflared's arguments, token and log
  lines. `infrastructure::{tailscale, cloudflared}` run them;
  `infrastructure::tunnel_proc` is the process supervision cloudflared and
  ngrok share.
- `gui/src-tauri/src/tunnel/`: the lifecycle (`mod.rs`: the `Provider`,
  `Launch` and `Handle` interfaces, generations, status) and one provider per
  file (`tailscale.rs`, `cloudflare.rs`, `ngrok.rs`, `ssh.rs` with the own
  server's commands). `gui/dist/tunnels.js` is the frontend's counterpart:
  one descriptor per tunnel, painted by one renderer. A new tunnel is a
  provider, a descriptor and a card; the one status they share
  (`TunnelStatus`, with a fix-it `link`) carries whatever the richest
  provider reports.
- `src/application/tunnel.rs`: ngrok's and ssh's pure halves — for ssh, the
  arguments (`ssh_args`), why it ended and whether to retry
  (`classify_ssh_exit`, `ssh_backoff_secs`), the DNS verdict, the checklist
  (`ssh_setup_steps`), the ports Caddy takes (`choose_server_ports`) and the
  server's files and script (`server_caddyfile`, `server_setup_script`).
  `infrastructure::ssh_tunnel` runs and supervises ssh and holds the password
  in memory (`Secret`).
- `src/application/pair_guard.rs`: the wrong-code lockout (`record_failure`,
  `refusal`, `unlock`, `ban`, `caller_ip`, `parse_arp_mac`).
- `gui/dist/remote-wf.js`: the phone's workflow screens, pure (the list, the
  cards, the actions a stage offers, mirroring `plan`, and the next step),
  tested in `gui/tests/remote_wf.test.js` against the Rust rules.
- `gui/dist/remote-model.js`: the client model shared by the Machines view and
  the remote page, including the session view's buttons and the second-tap
  rule (`choiceButtons`, `KEY_BAR`, `tapButton`), what the page says about
  the connection and the next session asking (`connectionBanner`,
  `nextNeedingYou`), the team start form (`teamCards`, `teamStartBody`,
  `teamCostLine`), and the phone's look helpers (`lookVars`, `termScale`,
  `sessionSections`).
- `gui/dist/status-info.js`: the status vocabulary and relative times
  (`agoWords`) both the desktop and the page use.
- `pushRemoteAppearance` in `gui/dist/app/terminals.js`: what the desktop pushes.
- `src/application/web_push.rs`: notifications, pure — which status change
  notifies and its words (`session_notice`), the payload encryption
  (`encrypt`, RFC 8291, pinned by the RFC's own test vector), the VAPID
  authorization (`vapid_authorization`) and the push services allowed
  (`endpoint_allowed`); `infrastructure::web_push` posts one with `curl`
  (endpoint and token in a 0600 config file); `gui/src-tauri/src/push.rs`
  holds the key and sends from the session refresh; `pushView` in
  `remote-model.js` is the phone's control, `gui/dist/remote/sw.js` the
  service worker.
- `src/application/remote_helper.rs`: the closed-clash helper, pure — the
  launch agent's plist (`plist`), the yield message, when the helper holds
  the port (`should_listen`) and may start clash (`launch_due`), and its
  `/api/state` (`closed_state`); `infrastructure::launch_agent` installs and
  removes the agent (`launchctl bootstrap`/`bootout`);
  `gui/src-tauri/src/remote_helper.rs` is both sides — the GUI's install and
  yield, and the helper process with its routes. `startOffer` in
  `remote-model.js` decides the phone's **▶ Start clash**.
- `gui/dist/stream.js` and `gui/dist/briefing.js`: the Inbox's stream and
  briefing, pure ([The stream](#the-stream)); `gui/dist/stream-view.js`
  paints it, on this page and the desktop's.
- The Insights tab: `gui/dist/usage-view.js` and `gui/dist/insight-card.js`,
  the desktop's own view and card, given this page's `usageHost` and
  handlers in `remote.js` (`renderInsightsTab`); `remoteSuggestions` in
  `remote-model.js`; the routes `api_usage`/`api_usage_live` in
  `gui/src-tauri/src/remote.rs` (one read at a time, `usage_slot`).
- `gui/dist/remote/`: the remote page. Every script it loads must compile
  (`every script the phone page loads compiles` in
  `gui/tests/remote_model.test.js`): a redeclared name is a blank phone, with
  no log to say why.
- `gui/dist/app/machines.js`: the desktop view.

## Not yet

- **Waves and PRs from the phone**: picking and signing off waves, opening
  and readying PRs, posting verdicts. They stay on the desktop.
- **The closed-clash helper on Linux** (a systemd user unit); it is macOS only.
- **A native iOS app.** Notifications come through the Home Screen web app
  (*Notifications*).
- **A relay of clash's own** for reaching an instance without Tailscale, a
  third-party tunnel or a server of yours.
