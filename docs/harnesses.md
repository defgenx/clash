# Agent CLIs (harnesses)

clash runs sessions on several agent CLIs: Claude Code, OMP (oh-my-pi) and
Hermes Agent. Everything clash does differently for one of them sits behind a
few interfaces, with one implementation per agent CLI, each in its own file.
The rest of clash asks those interfaces and never matches an agent kind.
That covers sessions, workflows, keepers, teams, Insights, Connections and
both frontends. Adding an agent CLI means implementing the interfaces and
adding a few config rows.

## The interfaces

| Interface | Where | What it answers |
|---|---|---|
| `Harness` | `src/application/harness/` (pure) | How the CLI is launched and named: its fresh and resume arguments, prompt, model, effort, tool and autonomy flags, which tool limits it enforces, its model presets and checks, its status-hook registration, its Connections rows and setup guide, its skill-template tokens, how its transcripts are named and mined, and its mark in the Conversation view (`glyph`). |
| `AgentConsole` | `src/application/agent_console.rs` (pure, returned by `Harness::console`) | How its terminal is driven: built-in slash commands, the Shift+Enter newline, interjecting mid-turn, putting typed text aside, its panels and printed answers, the stop key, the mode switch and how the screen shows it, the model and effort commands, question and dialog shapes, custom command folders. |
| `Runtime` | `src/infrastructure/harness/` (IO) | Where it lives on this machine: its settings (binary, home, lead and subagent models, each with the config key it comes from), its session store, transcripts, model catalog and labels, skills folders and their sync, the status hook's install, how its status reporting stands (`reporting`), provider keys it holds, the transcripts Insights reads, the usage its sessions recorded (`usage`: tokens, models, providers, cost — [insights.md → Usage](insights.md#usage)), and its MCP servers for the browser tools (`serves_chrome_mcp`, `mcp_state`, `add_mcp`, `remove_mcp` — [gui.md → Browser tools in every agent](gui.md#browser-tools-in-every-agent)). |
| `SessionStore` | `src/infrastructure/harness/<agent>/` (IO, returned by `Runtime::store`) | Its sessions: listing them, which watcher events change them, their conversation, subagents and cwd. `FsBackend` holds one store per agent CLI. |

| `TaskBoard` | `src/application/harness/` (pure, returned by `Harness::task_board`, `None` by default) | A lasting task board of the CLI's own, for workflow rounds: the clause the kickoff names it by, the environment that selects it, the arguments that create it, list an item's cards and run one dispatcher pass, how a listing is parsed and which statuses are still open. The IO half is `infrastructure::task_board`. |

A method with a default is one the CLI has nothing for. The defaults are the
"cannot": no status hook, no transcript, no tool limits enforced, no
subagent pin. A new CLI implements only what it has.

A session's command line is built in one place, `Agents` in
`src/infrastructure/agent.rs`, for every agent CLI: `Agents::fresh` starts a
new session under a clash id, and `Agents::relaunch` / `relaunch_with` resolve
the id forward (lineage, Claude Code's resume forks), record it, and resume
the conversation or start fresh under the same id. Every spawn site in both
frontends and every workflow, keeper, team and Insights launch goes through
it. The agent is persisted as `agent` on the registry entry (a missing field
reads as Claude Code) and carried on every `Session`. A spawn passes the
launch's own `raw_startup`, never a hardcoded PTY mode
(`agent_spawns_take_raw_startup_from_the_launch`).

`harness::of(kind)` and `infrastructure::harness::of(kind)` are the only places
an `AgentKind` is matched. `harness::ALL` gives the order every list uses, and
`harness::descriptors()` turns it into what the frontend reads.

## Adding an agent CLI

1. **Domain.** Add a variant to `AgentKind` (`src/domain/entities.rs`) with its
   `as_str` id and its spelling in `parse`.
2. **Pure half.** Add `src/application/harness/<id>.rs` implementing `Harness`,
   and its `AgentConsole`. Add its arm to `harness::of` and append it to
   `harness::ALL`.
3. **IO half.** Add `src/infrastructure/harness/<id>.rs` implementing `Runtime`,
   plus a `SessionStore` for its sessions. Add its arm to
   `infrastructure::harness::of`.
4. **Config.** Add the `PROPS` rows in `src/infrastructure/config/schema.rs`:
   `general.<id>_bin`, `paths.<id>_dir`, and `workflows.<id>_model` (plus a
   subagent row if something can pin its subagents). Add its id to the
   agent enums (`general.default_agent`, `workflows.agent`,
   `insights.agent`). Add the matching `Config` fields.
5. **Settings page.** In `gui/dist/index.html`, add one
   `<section class="settings-tab" data-agent="<id>">` holding its binary row
   (`data-key="general.<id>_bin"`, an input with a `<input id>-browse`
   button), and a *Models · <label>* group under Workflows with its model
   rows (`data-key` = the keys above). These rows stay static because the
   settings search indexes them. Everything else on the page is filled from
   the registry: pickers, bindings, the plugin note, file pickers.
6. **Colour.** If its `glyph` uses a new hue, add a `.conv-glyph[data-hue]`
   rule to `gui/dist/style.css` and add the hue to `GLYPH_HUES` in
   `gui/dist/composer.js`.
7. **Fixture.** Run `CLASH_WRITE_FIXTURES=1 cargo test --lib
   the_frontend_fixture_is_the_descriptors` to refresh
   `gui/tests/fixtures/agents.json`. Then add its entry to the GUI harness's
   `gui/harness/fixtures.js`.

You don't edit anything else. Workflows, keepers, teams, Insights, the skills
installer, Connections (its rows, cards and guides), the badges, every agent
picker in both frontends, and the phone page all read the interfaces or the
registry built from them.

### What keeps it that way

- `no_code_outside_the_harnesses_names_an_agent`
  (`src/infrastructure/harness/mod.rs`) fails if an agent variant or id is
  named outside the harness modules, the domain and test code. A short
  allowlist names the few remaining lines and why each one is Claude Code's
  own.
- `every_setting_a_harness_names_is_a_config_row` and
  `the_agent_settings_offer_every_harness` (`schema.rs`) pin the config rows.
- `the_frontend_fixture_is_the_descriptors` pins the JS tests' registry to the
  backend's descriptors.
- `no frontend script names an agent` (`gui/tests/agents.test.js`) fails if
  any `gui/dist` script uses an agent id as a string literal.

## The frontend registry

`gui/dist/agents.js` is the one list of agent CLIs on both pages. Each entry is
a `Descriptor` (id, label, short tag, full name, mark and hue, badge title,
whether it is the base agent, newline, enforced limits, whether it keeps a
transcript, its plugin's enable command). On the desktop, `get_agent_settings`
adds how the CLI stands here (`AgentInfo`: installed, binary, setting keys and
values, plugin state). On the phone, every `/api/state` answer carries the
descriptors, and the page reads them as untrusted input (`cleanAgent`).

Scripts ask it, never an id: `agentList`, `agentInfo`, `baseAgent` (what an
empty or unknown id means), `agentLabel`, `agentBadge`, `showsAgent`,
`agentInstalled`, `agentMissing`, `agentNewline`, `agentKeepsTranscript`,
`agentToolsNote`, `agentChoices`, `agentOfKey`. Pure modules reach it through
`require("./agents.js")` under node and `window` in the page.

## Per agent CLI

| | Claude Code | OMP | Hermes |
|---|---|---|---|
| Id, binary | `claude`, `general.claude_bin` | `omp`, `general.omp_bin` | `hermes`, `general.hermes_bin` |
| Session id | clash's own, passed as `--session-id` | the `--resume` file name's suffix | a title, `clash:<id>` |
| Sessions | `~/.claude/projects/*.jsonl` | `~/.omp/agent` session buckets | `~/.hermes/state.db` (read-only) |
| Live status | hooks via `--settings` | an `-e` extension | a plugin it loads once enabled |
| Transcript | yes | yes | no file: its store hands over lines built from its messages (`SessionStore::lines`) |
| Tool limits | both lists | allow list only | neither (asked in the brief) |
| Subagent model | `workflows.subagent_model` | `workflows.omp_subagent_model` | its own `delegation.model` |
| Badge, mark | CC, ✻ | OMP, Ω | HM, ☿ |

The full contracts for status and sessions are in [hooks.md](hooks.md). Models
for workflow sessions are covered in [workflows.md](workflows.md) → *Lead and
subagents*. Teams are in [teams.md](teams.md).

A few features stay Claude Code's own on purpose: native agent teams, read from
`~/.claude/teams`; the `claude mcp list` row in Connections; Insights writing
instructions to `CLAUDE.md`; and the `--data-dir` / `--claude-bin` flags.
