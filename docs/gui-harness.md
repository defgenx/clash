# Rendering the GUI without clash

`scripts/gui-shot.mjs` renders the desktop app's frontend (`gui/dist`) in
Playwright's WebKit — the engine of the WKWebView clash runs in — against a
fake backend, and takes screenshots or checks every scene. No clash process,
no Tauri build, no state of yours is read: use it to look at a screen, a theme
or a layout, and to catch an unstyled button or a broken light theme before a
release. To see a screen, use this rather than launching clash.

## Running it

Playwright is not a dependency of the repository. Install it anywhere, with its
WebKit build, and point the script at it if it is not resolvable from the repo:

```bash
npm install --prefix ~/.cache/clash-pw playwright
~/.cache/clash-pw/node_modules/.bin/playwright install webkit   # --with-deps on Linux
export PLAYWRIGHT_PATH=~/.cache/clash-pw/node_modules/playwright
```

`PLAYWRIGHT_PATH` may name a `playwright` or a `playwright-core` package
directory; without it the script tries `import("playwright")`, then
`playwright-core`. The package's WebKit revision must be installed
(`~/Library/Caches/ms-playwright/webkit-<revision>` on macOS,
`~/.cache/ms-playwright` on Linux), or the launch says which one is missing.

```bash
node scripts/gui-shot.mjs shot                                   # main window, clash dark, Classic
node scripts/gui-shot.mjs shot --theme all --scene settings      # every theme
node scripts/gui-shot.mjs shot --theme clash-light --layout rail --scene all --out /tmp/shots
node scripts/gui-shot.mjs check                                  # every scene, a dark and a light theme
node scripts/gui-shot.mjs check --layout all                     # … under every sidebar layout
node scripts/gui-shot.mjs check --theme clash-light              # one theme: run two at once to finish sooner
node scripts/gui-shot.mjs serve                                  # the harness on a local URL
```

| Option | Values | Default |
|---|---|---|
| `--theme` | a `THEMES` id (`gui/dist/app/terminals.js`) or `all` | `clash-dark` |
| `--layout` | a `SidebarLayout` id (`gui/dist/layout.js`) or `all` | `classic` |
| `--scene` | `main`, `settings` (Appearance), `inbox`, `workflow` (an item at diff review), `board`, `usage` (Insights on its Usage tab), `new-session` (the New session dialog, its model list open), `new-session-form` (the dialog itself, a start mode picked), `keepers`, `keeper` (one keeper's page), `tabs` (a short and a long tab title), `terminal` (a session open as its terminal), `conversation` (the same session as its conversation, pictures included), `picture-viewer` (one of them in the viewer, zoomed) / `picture-menu` (its right-click menu), `model-menu` / `effort-menu` / `mode-menu` (its composer's menus), `editor` (Files searching a checkout, a hit open in the editor), `palette` (the command palette on a query), `search` / `search-open` (the search over every conversation, a result opened), `saved-prompts` / `saved-prompt-form` (the `/` menu with saved prompts, one being edited), `usage-limit` (a session stopped on its limit), `settings-insights` (Settings → Insights at the spending alert), `shortcuts` (the keyboard shortcuts sheet), `browser-agent` (a browser tab an agent session is using), `browser-ask` (the dialog asking whether a session may use the browser), `settings-general` (Settings → General at *Agents in the browser*), `narrow` (both sidebars at their resizers' minimum), or `all` | `main` |
| `--out` | a directory | `./gui-shots` (git-ignored) |

Files are named `<theme>--<layout>--<scene>.png`, 1440×900. Each scene boots a
fresh page, so nothing one scene opened shows in the next.

`check` renders every scene in the first dark and the first light theme and
exits 1 on:

- a page error or an unhandled promise rejection;
- a boot that never logged `frontend booted:` (the boot's last line, the same
  one clash.log shows);
- a visible `<button>` that looks like the browser's own: the same appearance,
  background and border as a bare button in a shadow root, which no app rule
  reaches. On the Settings scene, every Settings page is checked;
- an element that sticks out of a sidebar with no clipping box between them,
  i.e. painted over the panes (the `narrow` scene is where that shows);
- a tab whose ⋯ and ✕ overlap or leave the tab, each tab checked while hovered
  (the hover is what shows an inactive tab's ⋯).

It also lists the commands the fake answered with `null`, which is where a
screen is emptier than it would be in clash.

`serve` prints a URL (`?theme=…&layout=…`) to open in any browser, for a look
at a screen by hand or from a browser-driving agent; stop it with Ctrl+C.

## How it works

The script serves `gui/dist` on `127.0.0.1` (a random port) and injects two
scripts ahead of `index.html`'s own; `index.html` and the app scripts load
unchanged:

- `gui/harness/fixtures.js` — the made-up world: sessions in every status, four
  workflow items, a keeper, an item's `plan.md`. Shapes follow the serde output
  of the Rust types (`Session`, `WorkflowItem`, `KeeperView`).
- `gui/harness/fake-tauri.js` — `window.__TAURI__`: `core.invoke` answers from
  a table of commands, `event.listen` never fires. The query string picks the
  theme and the layout (through `config_get`); the saved state marks the tour
  and the setup checklist seen and opens the Workflows and Keepers sections.
  `pty_drain` never answers, since there are no terminals. Any command not in
  the table resolves to `null` and is recorded in `window.__HARNESS__.unknown`.

`gui/tests/harness_fake.test.js` keeps the table from rotting: it walks the
boot block (the top-level `(async () => {` that logs `frontend booted:`) and
the functions it calls, two calls deep, through every script `index.html`
lists, and fails on a command the boot path invokes that the fake does not
answer — and on a command the fake answers that no script invokes.

A new screen to look at is one entry in `SCENES` (`scripts/gui-shot.mjs`): a
function run in the booted page, usually one of the app's own `open…` calls.
When it needs data, add the fixture and the command that serves it.

## In CI

The `GUI render (optional)` job in `.github/workflows/ci.yml` installs
Playwright's WebKit with its system packages on Linux, runs `check`, and uploads
the dark and light screenshots of every scene as the `gui-shots` artifact. It is
`continue-on-error: true` for now: a flaky render never blocks a merge or a
release, so read its result rather than rely on it. Linux WebKit has no SF Mono
or other macOS fonts, so its screenshots differ from a Mac's in type.
