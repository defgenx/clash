# Configuration file

One file, shared by the TUI and the GUI. Find it with `clash config --path`
(`~/.config/clash/config.toml` on Linux, `~/Library/Application
Support/clash/config.toml` on macOS, `%APPDATA%\clash\config.toml` on Windows).
The GUI's Settings window (`⌘,`) writes the same file — see
[gui.md → Settings](gui.md#settings).

This page is the user-facing reference. How the subsystem works internally —
the schema table, provenance, the write path and migrations — is in
[configuration.md](configuration.md).

## Inspecting it

```bash
clash config                    # the merged config, annotated with where each value came from
clash config --path             # just the path
clash config --defaults         # the full annotated default file, ready to copy lines out of
clash config --show-effective   # same as bare `clash config`
clash config --validate         # check the file; exits non-zero on an error
clash config --schema           # JSON Schema, for taplo / Even Better TOML completion
```

The flags are mutually exclusive. Bare `clash config` exits 1 on a parse error
(after printing the defaults it fell back to). In the TUI, `:config` shows the
path and `:reload` re-reads the file.

## Layers

Later layers win, key by key:

| Layer | Where | Notes |
|-------|-------|-------|
| defaults | in the binary | `clash config --defaults` prints them |
| user | `clash config --path` | what the GUI Settings window writes |
| project | `<repo>/.clash/config.toml` (found by walking up from the cwd) | **restricted** (see below) |
| environment | `CLASH_<SECTION>_<KEY>` | any key, e.g. `CLASH_SESSIONS_REFRESH_SECS=5` |

A project config may set only `paths.claude_dir`, `paths.scratch_dir`,
`paths.workflows_dir`, `[actions]` and `notifications.hooks`. It deliberately
**cannot** change `claude_bin`, `omp_bin`, `hermes_bin` or any other key — clash spawns
processes, so a cloned repo must not be able to decide which binary runs.
Rejected keys and unknown `CLASH_*` variables are reported by
`clash config --validate`, not silently ignored. Five `CLASH_*` variables are
not config keys and are never reported: `CLASH_LOG_RETENTION_HOURS`, and the
`CLASH_SESSION_ID`, `CLASH_BIN`, `CLASH_KEEPER_ID` and `CLASH_ROOT_PATH` that
clash puts in the terminals it starts.

## Settings

```toml
schema_version = 4

[general]
claude_bin = "claude"      # name on PATH, or an absolute path
skills_update = "ask"      # when an upgrade ships skills you edited: ask | all | keep
update_check = true        # look for a new release in the background (GUI: startup + every 6h; TUI: startup)
omp_bin = "omp"            # OMP (oh-my-pi) binary for OMP sessions
hermes_bin = "hermes"      # Hermes Agent binary for Hermes sessions
default_agent = "claude"   # agent new sessions pre-select: claude | omp | hermes
debounce_ms = 200          # filesystem-watcher debounce

[paths]
claude_dir = ""            # empty = ~/.claude
omp_dir = ""               # OMP agent dir; empty = ~/.omp/agent
hermes_dir = ""            # Hermes home (state.db, plugins); empty = $HERMES_HOME, else ~/.hermes
scratch_dir = ""           # empty = ~/.clash/scratch
workflows_dir = ""         # empty = ~/.clash/workflows

[sessions]
default_cwd = ""           # prefill for a new session; empty = home
confirm_kill = true        # ask before removing a session (stash never asks)
refresh_secs = 2           # GUI session-list poll cadence

[terminal]
shell = ""                 # in-app terminals; empty = $SHELL
tui_terminal = ""          # TUI launcher target; empty = auto-detect

[notifications]
enabled = true
title_attention = true     # "clash (2!)" in the window title

[remote]                   # the remote page and its API (docs/remote.md); applied live
enabled = false            # serve it from the GUI
bind = "127.0.0.1:7878"    # host:port; loopback = this machine only, a Tailscale address = your tailnet
actions = false            # let a paired device watch, answer, start, resume, stash, reload and kill sessions (it drives agents as you)
control = false            # also let it type freely into a session (any text and key); needs actions
push = false               # send Web Push notifications to the paired devices that turned them on (the page must be opened over https)
helper = false             # macOS: a login item answers paired devices while clash is closed and lets them start it (needs actions)
max_devices = 5            # most devices paired at once (1–50); a full list refuses a new pairing, lowering it unlinks nothing
public_url = ""            # address devices open when a tunnel/proxy fronts clash (https://host[/path]); empty = the bind address
tunnel = "off"             # off | tailscale (clash runs `tailscale serve`: your tailnet only) | cloudflare (clash runs cloudflared) | ngrok (clash runs ngrok; its address wins over public_url) | ssh (clash keeps an ssh tunnel to your own server, which serves public_url)
tailscale_funnel = false   # tunnel = tailscale: Funnel instead of Serve, which makes the page public
tailscale_path = ""        # the tailscale CLI; empty = PATH, Homebrew's, then /Applications/Tailscale.app
cloudflare_token = ""      # tunnel = cloudflare: a named tunnel's token (handed over as TUNNEL_TOKEN), its hostname in public_url; empty = a quick tunnel, new *.trycloudflare.com address every start
cloudflare_path = ""       # the cloudflared binary; empty = PATH, then /opt/homebrew/bin, /usr/local/bin
ngrok_domain = ""          # override: a domain reserved on your account; empty = the address ngrok gives your account (its static domain)
ngrok_authtoken = ""       # override, handed to ngrok as NGROK_AUTHTOKEN; empty = ngrok's own (ngrok.yml or NGROK_AUTHTOKEN)
ngrok_path = ""            # the ngrok binary; empty = PATH, then /opt/homebrew/bin, /usr/local/bin
ssh_host = ""              # tunnel = ssh: your server, as you would type it after `ssh` (user@host or a ~/.ssh/config name); clash stores no key, and asks for a password (kept in memory only) when the server wants one
ssh_remote_port = 7878     # port the tunnel opens on the server's loopback, which its reverse proxy forwards to
ssh_setup = "auto"         # auto (Linux servers only): "Set up my server" runs a script written for its distribution (Caddy in Docker, ~/clash-tunnel, ports 80/443 or free ones beside them) | manual: clash runs nothing there and shows the steps
ssh_email = ""             # email for certificate notices, written to the server's Caddyfile; empty = none given
ssh_path = ""              # the ssh binary; empty = PATH, then /usr/bin

[teams]                    # clash teams: a lead and one session per role, on any agent (docs/teams.md); off by default
enabled = false            # presets, Start team, and keeper/workflow team rounds appear; off: no team starts and running ones get no deliveries

[workflows]
agent = "ask"              # agent CLI workflow sessions run on: ask | claude | omp | hermes (per-item override)
omp_model = ""             # --model for OMP workflow sessions; empty = omp's default
hermes_model = ""          # -m for Hermes workflow sessions; "provider:model" also sets --provider; empty = Hermes's default (subagents: Hermes's delegation.model)
lead_model = "claude-opus-5-5"     # --model for every Claude workflow session (the lead)
delegation = "subagents"   # subagents: lead fans work out to parallel subagents | solo ("team" = subagents)
assist = "suggest"         # suggest: highlight the next step | autopilot: also start it when it decides nothing | off
auto_limit = 2             # items with an agent working at once before clash starts no more on its own (1–8)
explain_detail = "critical"  # how much an explanation writes up front: overview | critical | full
subagent_model = "claude-sonnet-5-5" # model those subagents run on (Claude Code); empty = inherit the lead's
omp_subagent_model = ""    # model those subagents run on (OMP); empty = omp's own task model
review_sizing = "auto"     # size code reviews (verdicts included) by the change: auto | off (Claude Code only)
small_review_model = "claude-sonnet-5-5"          # lead of a small sized review; empty = lead_model
large_review_subagent_model = "claude-opus-5-5"   # subagents of a large sized review; empty = subagent_model
workspace_dir = ""         # folder holding your repositories (never a repository itself), where new items live; empty = ask
pr_skill = "hivebrite-engineering:github-pr"  # skill the PR phase opens PRs with; "none" disables
forge = "auto"             # code forge for PR features: auto | github | none
pr_stacking = false        # treat an item's PRs as a GitHub stack (per-item override)
notify_webhook = "off"     # announce decision states through chat.<tool>.webhook: off | slack | discord

[jev]                      # Jev, TypeSafe's decision model, in workflows (docs/workflows.md → Jev); off by default
enabled = false            # when on, item excerpts (stage, plan, latest round, hand-off, change; < 24 KB) go to the endpoint
provider = "openrouter"    # openrouter (its Decisions endpoint) | custom (any endpoint speaking the same API)
model = "typesafe/jev-1.14"  # pinned: thresholds are per model
api_key = ""               # empty = OPENROUTER_API_KEY (or JEV_API_KEY) from the environment or login shell, else Hermes's or OMP's OpenRouter key, else none (OpenRouter is then not asked; a custom endpoint gets no key); never shown in the GUI
base_url = ""              # full endpoint URL; empty = https://openrouter.ai/api/alpha/decisions; required for custom
threshold = 0.9            # how sure Jev must be for an answer to count (0.5–0.99)
next_step = true           # suggest the next step (a hint below clash's checks and the agents'; never autopilot)
apply_veto = true          # hold back an automatic apply Jev is sure is not worth a change round
decisions = true           # suggest an option for each open decision (answered only by a click)
review_depth = true        # a risky change makes the suggested code review a deep one

[keepers]                  # sessions clash wakes for you (docs/keepers.md); off by default
enabled = false            # run keepers: wake them, deliver their calls, stash them when idle
daily_calls = 24           # calls a keeper's wakes get a day (0–500, 0 = no limit), unless the keeper sets its own
workspace = true           # desktop: keeper sessions and the sessions keepers start live in a "Keepers" workspace
stash_when_done = true     # stash a keeper, and the sessions it started, a minute after its run is over and nothing runs in it any more, not after sleep_after idle minutes
sleep_after = 20           # idle minutes before a keeper is stashed while stash_when_done is off (0–1440); 0 keeps it running either way
keep_calls = 200           # calls a keeper keeps (50–1000), unless the keeper sets its own; older ones are dropped
page_size = 20             # desktop: rows a keeper's page lists at a time, calls and started sessions (5–100)
webhooks = false           # desktop: accept signed keeper webhooks on the remote server; off = the route refuses every request

[insights]                 # what you keep doing, and what would do it for you (docs/insights.md); off by default
enabled = false            # read your recent conversations and have an agent suggest keepers, items, skills, instructions
days = 14                  # days of history the miner reads (3–60)
every_days = 7             # a run on its own every N days while the GUI runs (0–90); 0 = only when asked
daily_alert = 0            # tell me when a day's usage passes this many US$ at list prices (0–100000); 0 = never
exclude = ""               # comma-separated path prefixes never read, e.g. "~/work/secret, /private"
agent = "claude"           # agent CLI the analyst runs on: claude | omp | hermes
model = ""                 # model the analyst runs on; empty = the agent CLI's own default

[trackers]                 # ticket systems: where keys link, where a share posts
primary = "jira"           # owner of keys no tracker lists: jira | linear | none (no linking)

[trackers.jira]
site = ""                  # yourorg.atlassian.net — keys link to <site>/browse/<KEY>; empty = no Jira
prefixes = ""              # keys owned by Jira when Linear is set too, e.g. "PS, OPS"
via = "agent"              # how Jira is reached: agent (a session, with its tools or the skill) | clash (itself, with email + token)
skill = ""                 # skill a session posts with (via = agent); empty = the session's own Jira tools
email = ""                 # Jira account email (via = clash)
api_token = ""             # Jira API token (via = clash; id.atlassian.com → Security)

[trackers.linear]
workspace = ""             # slug or linear.app URL — keys link to linear.app/<slug>/issue/<KEY>
prefixes = ""              # team keys owned by Linear, e.g. "ENG, WEB"
via = "agent"              # how Linear is reached: agent (a session) | clash (itself, with api_key)
skill = ""                 # skill a session posts with (via = agent); empty = the session's own Linear tools
api_key = ""               # Linear personal API key (via = clash)

[chat.slack]               # Slack, for shares, keepers' replies and decision announcements
via = "agent"              # agent (a session, with its Slack tools or the skill) | clash (itself, to the webhook)
skill = ""                 # skill a session posts with (via = agent); empty = the session's own Slack tools
webhook = ""               # incoming-webhook URL (via = clash, and notify_webhook = slack); empty = clash cannot post to Slack

[chat.discord]             # Discord, for shares and decision announcements
via = "agent"
skill = ""
webhook = ""               # webhook URL (via = clash, and notify_webhook = discord)

[[ides]]                   # extra editors offered when opening a project or note
name = "VS Code"
command = "code"
terminal = false
description = ""           # optional
```

What the workflow keys do is explained in the
[Workflows guide](workflows-guide.md); the tracker and sharing keys in its
[Ticket trackers and sharing](workflows-guide.md#ticket-trackers-and-sharing)
section.

Every outside tool says how it is reached with the same key, `via`: `agent`
(a session posts, with its own tools — an MCP server — or the `skill` you
name; clash stores nothing) or `clash` (clash posts itself, with the key or
webhook beside it). It is set once per tool and read by sharing, keepers and
announcements alike; the two are a choice, never a fallback for each other.
In the GUI all of it is **Settings → Connections**, where each tool also
shows whether it works and has a Test button
([gui.md](gui.md#connections)); `clash connections` prints the same list in a
terminal (`--test` runs the checks that post nothing, `--json` for scripts;
it exits 1 when a connection is failing).

The GUI's 20 xterm-rendering settings (font, cursor, scrollback, scroll, link
handling) and its theme stay in the GUI's own store (`gui-state.json`) — the TUI
can't apply them. Everything above is read by both.

## Behaviour worth knowing

- **Edits apply live.** The config directory is watched; a change by hand, by
  the GUI, or by another clash instance is picked up without a restart.
  `:reload` forces it. `general.claude_bin`, `general.omp_bin`,
  `general.hermes_bin`, `general.debounce_ms`, `paths.omp_dir` and
  `paths.hermes_dir` take effect on restart, and clash
  says so rather than pretending otherwise.
- **A typo never loses your settings.** A parse error keeps the last good values
  in memory, reports the failure with `line:column`, and *blocks writes* until
  you fix it — so the next GUI toggle can't overwrite your file with defaults.
- **Your comments and unknown keys survive a save.** Writes edit the parsed
  document and touch only the keys that changed, so comments, key order, and any
  key this version doesn't know (including one a newer clash wrote) round-trip
  intact.
- **Concurrent instances are safe.** Several clash processes run by design; the
  whole read-modify-write happens under an advisory lock, so two of them editing
  different settings can't drop each other's change.
