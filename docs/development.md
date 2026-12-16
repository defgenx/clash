# Development

## Building

```bash
cargo build --release           # builds BOTH binaries: clash and clash-gui
./target/release/clash-gui
cargo run -- --debug            # run the TUI with debug-level logging
cargo run -- --data-dir /path/to/test/data   # run against test data
```

A recent stable Rust (1.82+) is required. On Linux the GUI build needs the Tauri
system packages: `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libxdo-dev`.
The GUI is self-contained: there is no external daemon and no node build step,
since the frontend in `gui/dist/` is vendored and embedded in the binary.

`make install` (or `make install-tui` / `make install-gui`) installs from a
clone; see [Installation](../README.md#installation).

## Tests and lint

```bash
cargo test --all-targets            # Rust tests
node --test "gui/tests/*.test.js"    # GUI frontend tests
cargo clippy -- -D warnings         # Lint (as CI runs it)
cargo fmt --check                   # Formatting
node scripts/gui-shot.mjs check     # GUI rendered in WebKit, no clash (needs Playwright)
```

The last one renders the frontend against a fake backend and fails on page
errors and unstyled buttons; it also takes screenshots
([gui-harness.md](gui-harness.md)).

Some tests read the documentation: `tests/docs_consistency_test.rs` and the
skills tests require README.md and [workflows.md](workflows.md) to keep naming
certain features and every embedded skill.

### Releases

Releases are automatic — push with conventional commits (`feat:`, `fix:`) and
CI handles the rest (`.github/workflows/release.yml`). **A tag exists only with
its release**, so the self-updater never sees a version it cannot download:

1. **Version.** The commits since the newest tag decide the bump (`feat` →
   minor, `fix` → patch, others none).
2. **Build.** Every target is built from the pushed commit with that version
   set in `Cargo.toml` locally (`.github/actions/build`), nothing committed:
   Linux x86_64 and arm64, and both macOS targets in one job — run twice at
   once, on the arm64 pool and the Intel pool (`macos-15-intel`). GitHub's
   macOS arm64 pool is often short and cancels a job no runner takes after
   about 15 minutes; with the Intel build already under way, that costs the
   release nothing. The release takes the arm64 runner's archives when it ran,
   else the Intel runner's, and needs only one of the two.
3. **Tag & Release**, only when all four archives exist: commit
   `chore(release): vX`, push the tag, create the release with the archives
   and `SHA256SUMS.txt`. A failed release withdraws the tag it pushed. Then
   `main` is moved to the release commit; if someone pushed in the meantime it
   stays as is, and the next run starts from the tag.

The last job, **Release verdict**, says whether the version shipped: it passes
(with a notice when the macOS archives are the Intel runner's) or fails naming what
was missing — every release needs Linux x86_64 and arm64 and macOS arm64 and
x86_64.

Runs are serialized (`concurrency: release`), so two never race for a version
or for `main`; a waiting run that a newer push replaces shows as *cancelled*,
and its commits ship with the newer one. A run that failed tags nothing: *Re-run failed jobs*, or let
the next push release its commits too. A tag left without a release (from
before this order) is published with **Actions → Release → Run workflow**
and its name: that builds the tag and releases it, as *Latest* only when it is
newer than the current one.

## Architecture

clash follows **The Elm Architecture** (TEA) with clean architecture layers:

```
User Input → Action → reducer() → (State', Effects) → execute_effects() → draw()
                        (pure)                          (infrastructure IO)
```

| Layer | Purpose |
|-------|---------|
| **Domain** | Entities, port traits — no dependencies |
| **Application** | State, actions, effects, pure reducer, pure workflow/session logic |
| **Adapters** | Input mapping, view rendering |
| **Infrastructure** | Event loop, filesystem, in-process PTY daemon, session refresh, config, hooks, windowing, git/`gh`/forge, skills, self-update, TUI widgets |

Two frontends share that core: the TUI (`src/main.rs`) and the GUI — a Tauri 2
app (`gui/src-tauri`) whose frontend is plain JS in `gui/dist` with its pure
modules tested under `gui/tests`. [CLAUDE.md](../CLAUDE.md) maps every
subsystem.
