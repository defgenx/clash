# clash documentation

Start with the project [README](../README.md). The guides below go into detail.

## User guides

| Document | What it covers |
|---|---|
| [gui.md](gui.md) | The desktop app: workspaces, panes and tabs, sessions, terminals, browser and links, Files panel, scratches, attention inbox, queued follow-ups, settings, updates, keyboard shortcuts |
| [workflows-guide.md](workflows-guide.md) | Workflows from the user's side: the pipeline, action bar, reviews, explanations, check runs, PRs, multi-repo work, ticket trackers and sharing, models and skills |
| [keepers.md](keepers.md) | Keepers: sessions with a charter that clash wakes on a schedule, on its own signals or when you call them — starts with a map by task, by question and a glossary; wakes, calls, runs and results, replies, sessions and teams, sleep, what clash enforces, troubleshooting, limits, `keeper.json`, CLI, settings |
| [teams.md](teams.md) | Teams on any agent: presets and their roles, how a run works (board, messages, delivery), per-agent flags (`Harness`), the gate, starting and watching a team, guards, keepers and workflow rounds as teams, exporting roles to Claude Code, CLI, settings |
| [insights.md](insights.md) | Insights: what you keep doing, mined from your conversations, and the keepers, items, skills and instructions an agent suggests for it — the digest, runs, suggestions, usage figures, CLI, settings |
| [tui.md](tui.md) | The terminal UI: every keybinding and `:` command, attached mode, scratches, opening sessions in external panes |
| [sessions.md](sessions.md) | The session model shared by both frontends: status detection, session sources, wild sessions, OMP sessions, session presets |
| [remote.md](remote.md) | Seeing clash from your phone or another machine: the Machines view, pairing, the remote page, Tailscale setup, the security model |
| [config-file.md](config-file.md) | The `config.toml` file: location, `clash config`, layers, every key with its default, live-reload behaviour |
| [data.md](data.md) | Every file and directory clash reads or writes |

## Reference

| Document | What it covers |
|---|---|
| [workflows.md](workflows.md) | The workflow file contract the GUI and the agents' skills follow, and the design behind each rule |
| [configuration.md](configuration.md) | Configuration internals: the schema table, provenance, the write path, live reload, migrations |
| [harnesses.md](harnesses.md) | The agent CLIs behind one set of interfaces (`Harness`, `AgentConsole`, `Runtime`, `SessionStore`), the frontend registry, adding an agent CLI step by step, the tests that keep per-agent code in its place, and a per-agent table |
| [hooks.md](hooks.md) | How status hooks are registered (`claude --settings`), the events they record, and the OMP status extension |
| [development.md](development.md) | Building, tests, lint, releases and the architecture |
| [gui-harness.md](gui-harness.md) | Rendering the desktop GUI in WebKit without clash: screenshots of any theme, layout and scene, and a check for page errors and unstyled buttons |
