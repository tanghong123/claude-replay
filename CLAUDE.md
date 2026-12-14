# CLAUDE.md — claude-replay

A Rust + ratatui terminal UI viewer (**binaries: `agent-replay` / `agent-monitor` /
`agent-monitor-fleet` since v1.101.0** — crate and repo names keep the `claude-` prefix;
the old `claude-*` command names brew kept as symlinks, and the tap's rename map, were retired
by #s15). It is **fully testable headless (no TTY)** —
never skip, stub, or defer a feature "because it needs a terminal."

## Work tracking
**The `tasks/` queue is the state of record for pending work** (owner, 2026-08-30; it
replaced `BACKLOG.md`, now a pointer). Design docs argue, issues discuss, the queue tracks
— don't trust a `design/*.md` status header alone, since the tracker exists because those
drift. How the queue is driven is a local-agent concern and lives in the machine-level
`CLAUDE.md`, not here.

**Two habits this repo cares about, because it is the thing that RENDERS the result.**
Both are unrecoverable after the fact, and both were learned from real damage here:

- **Never pipe or redirect a mutation.** `taskq` prints its `##taskq/v1` record as the last
  line of stdout, and that record is how the work reaches the task panel of every agent's
  transcript. `| tail`, `| head`, `> /dev/null` and `2>&1 |` all destroy it. Measured on one
  session: 17 `done` commands, every one piped, 6 records surviving — and 12 tasks still
  rendering as pending when the owner looked. v1.128.0 recovers much of it from the command
  line and from taskq's own prose, but recovery is guesswork where the record was fact.
- **Pass `--description` as a literal, never `"$D"`.** The shell expands the variable before
  taskq sees it, so the task file is right and the TRANSCRIPT holds `$D`. Multi-paragraph
  text in single quotes is fine; a heredoc into a variable is the trap.

## How this file is kept
Every session in this repository loads this file on every model call, so it holds only what applies
everywhere: the rules below, the gates, the release and landing policy, and a map. Each area's detail
(what the owner ruled, what was measured, and the cases that hold it) is in that area's note under
`docs/notes/`. Read the note before you change its area. When you change an area, update its note,
not this file. A new area gets a new note and one line in the map. `tests/claude_md.rs` keeps this
file under 32 KB, checks that the map and `docs/notes/` name the same files, and refuses an `@`
import of a note, which would load it into every session again.

## Map: read the note before you change its area
- The app shell's modules, its mount and how it shares a window; the sidebar head; the generated
  stylesheets; `shared/`; the kit; `ui_contract.mjs`: `docs/notes/app-shell.md`
- Anything a phone or a touch screen shows (the drawer, the dock and its sheets, the pane held
  sideways, the breakpoint, safe areas, hover on touch): `docs/notes/phone.md`
- The compose box on a phone or a desktop, its target line, a resume: `docs/notes/compose-box.md`
- In-session search (its query prefix, where a step lands): `docs/notes/search.md`
- What a write to the page costs, and writes held under a finger: `docs/notes/page-performance.md`
- The outline's drawers and its panes' filters: `docs/notes/outline.md`
- The preview pane, mdrev and its pin, tabs of their own, print, shared review:
  `docs/notes/preview-pane.md`
- The virtual window (`viewport.js`): its trace, history, sandbox and framework:
  `docs/notes/viewport.md`
- How a session's records reach the page (the stream, the tail-first open, records by turn, the turn
  index, search on the server): `docs/notes/loading-records.md`
- The session list: how a session's state is decided (the client's own waits, herdr's status), the
  filter, several machines: `docs/notes/session-list.md`
- Which process runs which session (`index.rs` `link()`, process records, moved and parked sessions,
  one-shots, workers, side sessions, forks and branches, the bounded probes, `session_processes`):
  `docs/notes/sessions-and-processes.md`
- Which panes may be typed into and when, the tmux and herdr sends, images, answering a dialog:
  `docs/notes/sending.md`
- `agent-monitor relay`: `docs/notes/relay.md`
- The gate, pairing, tailnet names and relays, gzip, the Home Screen icon:
  `docs/notes/pairing-and-access.md`
- File links and their stamps, render and mask policy, handed files, reveal and download:
  `docs/notes/local-files.md`
- The transcript format: `--unknown`, the key censuses, `--field-coverage`, the sweeps:
  `docs/notes/format-watch.md`
- What a session costs in the special cases (data residency, no usage reported): `docs/notes/cost.md`
- The task panel: its sources, the `taskq` records and commands, a call whose records were lost
  and the journal fallback: `docs/notes/task-panel.md`
- Messages the person did not type (another session's, pasted text, Hong's signed relays,
  agent-accounts notices, relay envelopes): `docs/notes/messages-from-others.md`
- The QoderWork family and Qwenwork's mirrored chats: `docs/notes/qoderwork.md`
- The browser suite: running it, the harness, its hazards, scratch roots, the width study:
  `docs/notes/browser-tests.md`
- Where a module lives in the engine and the adapter families: `docs/notes/code-map.md`

## Rules that hold everywhere
Each is the owner's ruling or was learned from damage done here. The note named has the detail.

**Anything under `design/` is PUBLIC.** `.gitignore` keeps real session content out via `*.jsonl`
and it cannot enforce that on an `.html` — a demo page carrying a real prompt timeline reached
review this way. Design fixtures are written by hand.

- **Generated files are never hand-edited.** `scripts/extract-agent-monitor-demo.mjs` reads two
  sources, `design/agent-monitor-codex-demo.html` and `production.css`, and writes the rest in
  `claude-monitor/src/codex-ui/`: `reference.css`, `reference-shell.html`, `icons.js`,
  `app-shell.html`, the three `*-markup.js` and the three stylesheets it derives (`app-shell.css`,
  `session-list.css`, `session-view.css`). Tests hold each byte for byte. Change a source, then run
  the script (`app-shell.md`).
- **`vendor/mdrev` is one public mdrev release, unmodified.** The pin moves only by
  `scripts/vendor-mdrev.sh <version>`. mdrev's source repository is private: only its public
  release may enter this one (`preview-pane.md`).
- **A module the page imports is registered in `ui::asset()`.** A shared module
  (`claude-replay-html/src/html/shared/`) has no imports, ends with one `export { … };` line, and is
  one row in `SHARED` (`app-shell.md`).
- **The session view reaches the page only through `viewRoot`, and the app's chrome through `page`**,
  never `document`, and it draws no class the collaboration app styles (`app-shell.md`).
- **The shell's styles never reach into a guest.** A rule for the shell's chrome that names a
  generic class (`.topbar`, `.iconbtn`) is scoped so it cannot match inside the guest
  (`.workspace>.topbar`, never `#app .topbar`): mdrev's toolbar in the pane is a `header.topbar` too,
  and `#app .topbar` outranked mdrev's own rules (`phone.md`).
- **A phone is one media query, `PHONE_QUERY`** (`shared/capabilities.js`), written in both
  stylesheets and read by every JS check. Every `min-width` rule also carries
  `(min-height:501px)` or `(pointer:fine)`, unless it is `WIDE_PHONE_QUERY` exactly (`phone.md`).
- **On a touch screen hover reveals nothing, and a write that changes nothing writes nothing:**
  compare before writing (`phone.md`, `page-performance.md`).
- **Record ids are positional, and the records change in two ways besides growing.** A queued
  prompt's pickup rewrites records from `changed_from`, and the tail-first open's head landing is a
  prepend (`{from, shift}`). An anchor, a height cache or an index must survive both
  (`loading-records.md`).
- **A change to what the fold produces moves `FOLD_VERSION`** (`engine/meta_stream.rs`), and one to
  the rendered records `RECORD_SCHEMA` (`html_export/serve.rs`): nothing cached is made again
  otherwise (`format-watch.md`, `cost.md`).
- **A key goes on an `--unknown` ignored list only deliberately**, in the commit with the look that
  decided it carries nothing we render, never to quieten the output (`format-watch.md`).
- **Nothing a test runs reaches this machine's desktop.** A case that clicks a reveal records
  `/__reveal` and never sends it, so `open -R` never runs, and no case raises a real pairing dialog
  (`browser-tests.md`, `pairing-and-access.md`).
- **Tests are hermetic.** A case's sessions come from the harness's `Stores`, and every store, key
  and state folder a test reads is moved into its scratch by its override (`*_PROJECTS_DIR`,
  `QWENWORK_*`, `ARIES_STATE_DIR`, `AGENT_ACCOUNTS_STATE` and the like), never this machine's. A test
  that drives tmux or herdr runs a private server or a stand-in, never this machine's. Tests never
  touch the signing key or the policies on disk: they get fixed values, under `cfg(test)` or, for
  claude-monitor's, its `hermetic-tests` feature, which only dev-dependencies enable since with it
  every stamp is forgeable (`local-files.md`, `qoderwork.md`, `messages-from-others.md`, `relay.md`).
- **A test's fake secret is assembled at run time**, never written whole: CI's
  `secrets · blocked emails` check runs gitleaks over every commit, so a key-shaped literal fails it
  even in a fixture (`local-files.md`).
- **A case whose failure is a queued bug carries `known_red_<task>`**, which the gate skips until the
  fix removes the marker. The case is never weakened (`browser-tests.md`).
- **A viewport bug is reproduced from the shortest synthetic transcript that shows it** before it
  is fixed. A saved history fixture carries kinds, heights, indices, turns and timings, never
  content. A scroll or viewport change to `export.js` or `codex-ui/` extends the scenarios
  (`viewport.md`).

## The monitor's page
`agent-monitor` serves one frontend, the app shell (`claude-monitor/src/ui.rs` and
`src/codex-ui/*`). The session view is a module of its own (`session-view.js`, `mountSessionView`);
the app around it is `app-mount.js` (`mountApp`); `pane-layout.js` decides how the session, the
right pane, the outline and the list share a window. "The classic page" means `export.js`, the
offline viewer's page (`agent-replay --html`, `--dump-html`), which is the browser suite's
reference. The detail is in the notes the map names, starting with `docs/notes/app-shell.md`.

## Serving local files
A served page's file links are capability-stamped (`claude-replay-html/src/html_export/sig.rs`):
`/file` and `/__reveal` act only on a path that carries the stamp for that capability. Which paths
may render is `<state>/render-policy.json`; what leaves the machine may have its secrets masked
(`<state>/mask-policy.json`). The detail is in `docs/notes/local-files.md`.

## Test the TUI without a TTY
- **Deterministic (preferred):** drive `view::View` under ratatui **`TestBackend`**
  — render to an in-memory buffer, call the view's methods, assert cells. See the
  `#[cfg(test)]` tests in `src/view.rs` for the pattern. All viewer state lives in
  `View`, separate from the terminal wiring in `app.rs`, precisely so it's testable
  this way. Add a `TestBackend` test for any new interactive behavior.
- **End-to-end:** `tests/tmux_smoke.rs` runs the real binary inside a private
  `tmux -L` server with no controlling TTY and drives it via `send-keys` /
  `capture-pane` (`tmux new-session -d` works without a TTY). `#[ignore]`d; run
  `cargo test --test tmux_smoke -- --ignored`.
- **Browser (real Chrome):** `claude-replay-browser-tests/` drives the pages in headless Chrome
  over CDP — the follow/anchor viewport contract lives in renderer-fired scroll events, layout
  clamping and native scroll anchoring, which only a real engine has, and twice in one day a
  shell that failed to LINK passed every static gate and was caught only here. Everything is
  `#[ignore]`d; the gate is
  `cargo build --release -p claude-monitor --features claude-monitor/codex-native && cargo test -p claude-replay-browser-tests -- --ignored --skip known_red`
  (a local Chrome; CI runs the same split into five `browser` legs on separate runners, #s448, whose one result is the check `browser (real Chrome)`).
  The suite runs on Linux (`scripts/browser-suite.sh`). A Mac runs only the cases with a macOS
  half (`scripts/browser-mac-only.sh`): once a day on main (#s837), and for a change to
  macOS-specific code. Writing a case, the harness and its hazards: `docs/notes/browser-tests.md`.
  Debugging the viewport: `docs/notes/viewport.md`.
- **Quick plain check:** `agent-replay <path|--latest> --dump -` renders to stdout
  (no TUI) — good for verifying parsing/markdown/diffs in a pipe. (`--dump <stem>` or
  bare `--dump` instead write `<stem>.txt` + `<stem>.ansi` at the terminal width or
  `--width N`; bare `--dump` deduces the stem.) `--dump` renders through the View
  pipeline and applies the TUI's default fold policy (add `--full` to expand all).
  `--dump - --json` instead emits the structured block stream (#34): JSON Lines, `kind`
  from the shared classification, per-TURN timestamps, tool `status`/`exit`/`ms` — the
  content half of the shell-out vocabulary (`--paths --all` is the discovery half).
  `--cache` (#10, `src/dump_cache.rs`) makes that dump resumable for a collector's daily sweep:
  the same bytes, from a `json` entry in the durable cache, folding only what was appended since
  the last cached dump. The entry holds BLOCKS in the TUI's format and the stream is projected at
  emission, so the one version that can make it stale is `FOLD_VERSION` — which therefore has a
  PROGRAM consumer now: an un-bumped change to what a block carries reaches a script as silently
  as it reaches a page. Opt-in, because the plain dump is read-only and lock-free; a held entry,
  an unwritable cache or a transcript caught mid-line gets the plain dump.

## When the transcript format moves
`agent-replay --unknown` is the ten-second check: it prints every shape the adapters did not
recognise, and silence is the good answer. `agent-replay --field-coverage` catches a known field
going empty after a client update. Both sweep every store. The detail is in
`docs/notes/format-watch.md`.

## Test scratch
Tests build their scratch under `std::env::temp_dir()` — ~100 call sites across the
crates — and `.cargo/config.toml` points `TMPDIR` at the workspace's own `target/`,
so all of it stays inside the repo and `cargo clean` (or `scripts/sweep.sh`) clears it
(#164). It used to land in macOS's opaque `/var/folders/…`, which nothing sweeps: 8,014
directories and 267 MB had accumulated there.
The browser harness's roots and how they are pruned are in `docs/notes/browser-tests.md`.
Scratch inside the repo is scratch inside a GIT repo, so the same file sets
`GIT_CEILING_DIRECTORIES=target` — a fixture that shells out to `git` sees no
repository, exactly as it did in the system temp. A test that spawns a `tmux`
server must hold the `Server` Drop guard (`tests/tmux_smoke.rs`), or a failed
assertion strands the server and whatever runs inside it.

## Releasing
After each completed CODE task (docs/design-only changes need no release), release with
**`scripts/release.sh <version> --subject "<what shipped>" [--message-file <body>]`** — the
one mechanical path (#200): a clean tree on main that origin/main is an ancestor of; the
version guard (`scripts/release-check.sh --next <version> --fetch`: refuses a version at or
below the highest tag on either side, or one already tagged, unless `--allow-backwards`, which
is printed); the bump of `[workspace.package] version` and nothing else (the SECTION — a naive
`^version` match hits `version.workspace = true` first, which is how a release once moved main
from 1.259.0 back to 1.258.0 while another tree was releasing); `cargo build` for Cargo.lock;
the gates; the release commit and the signed annotated tag, the commit verified before the tag
(a failed commit with the tag commands still running once shipped a tag pointing at the wrong
commit); the push to `origin main`, then the tag — the tag push triggers the Release workflow,
which publishes binaries and bumps the Homebrew tap (`tanghong123/tap`) — then the post-release
hook when this machine has one (below). `--dry-run` stops after the gates. CI's `version guard`
job runs the same check on every push to main (the workspace version never below the highest
tag; a release commit names its own version and owns its tag), and the Release workflow refuses a
tag that does not name the workspace version, so a release cut by hand is still refused where it
went wrong before.

**Then sweep: `scripts/sweep.sh`.** A version bump changes the metadata hash of every
crate and every test/example/bin target, so it mints a COMPLETE new set of artifacts and
orphans the previous one — and cargo never garbage-collects `target/`. Releasing per task
without sweeping is what grew `target/` to 64 GB (241 hash-variants of the engine rlib,
345 of the root test binary) against ~200 MB of live artifacts. The script asks cargo which
units the real gates need (`--message-format=json`, dev `--all-targets`, release, and `clippy
--all-targets -D warnings` with and without `--all`) and deletes only what none of them names:
files in `deps/` and `examples/`, each unit's folder under `build/` (#s840: cargo 1.100 keeps a
unit's whole output in `build/<package>/<hash>/`, which on denali was 54 GB of a 59 GB `target/`
the old sweep never saw), and each `.fingerprint/` folder whose hash no kept unit carries (never
by age: cargo dates the folder when it makes it). cargo names a binary, an example and a
workspace library's rlib only by its copy in `target/<profile>/`, a hard link on Linux and a COPY
on macOS, so its hashed file is found by inode or by its bytes (the sweep before dropped every
workspace rlib, and the next build compiled the workspace again). A profile whose build failed
is left whole, and each profile is pruned under cargo's own lock files. So those gates cost no
rebuild after it — run it right after the build and the next one is still warm. What they do not
build is not kept: the browser suite's `codex-native` monitor and its test binaries, `cargo doc`
and CI's `cargo test --all`. `--dry-run` first if in doubt.

`origin` (GitHub) is where the code is developed, where releases are cut, and where issues are
filed. Steps specific to the owner's environment are not in this repository: `release.sh` runs
`~/.claude/claude-replay/release-hook.sh` when it exists, and their notes are imported below. On
a machine without them, a release ends with GitHub and the public tap.

@~/.claude/claude-replay/internal.md

## Teammates' pull requests land without the owner
Most of this repository is the owner's; teammates contribute now and then by pull request (or by a
merge request on the owner's mirror, which the internal notes cover). **The owner is not in the
merge path** (owner, 2026-10-16): the owner's agent reviews a teammate's change and, when it is low
risk, approves and lands it under the owner's account without asking, once all three hold:

1. **Reviewed twice.** The agent's own review: the gates below, the browser cases the change
   touches, and an iOS Simulator walk for a phone UI change. Then an independent review of the exact
   head commit by a fresh subagent or another agent, never the session that lands it. Every thread
   on the change is answered. For a change to page code the whole browser suite runs ONCE, on
   Linux (`scripts/browser-suite.sh`), on the head that lands (main merged in), and a review round
   before that runs the cases the change touches there, or leans on CI's browser legs on the change
   (the owner, 2026-11-18, then 2026-12-04, #s833). The cases with a macOS half
   (`scripts/browser-mac-only.sh`) run on a Mac only for a change to macOS-specific code; the
   recurring task #s837 runs them on main once a day.
2. **Green.** CI passed on that exact head: `fmt · clippy · test`, `secrets · blocked emails`,
   `version guard` and `browser (real Chrome)`.
3. **Current.** main is merged in (or the branch rebased onto it), and the result is still green.

Then approve, land it fast-forward only under the landing lock, post a note on the change naming the
reviewed commit and the checks, and close its review task with what landed. One review task carries
the change from first review to landing, every task about it tagged `mr-<n>`: see the taskq skill's
`references/merge-requests.md`. Requested changes go to the author as findings on the change, never
to the owner; the owner hears of a disagreement only when a second round still has one. A change
that cannot land fast-forward gets main merged into its branch first, then lands fast-forward: never
a server-side merge commit.

**Still the owner's** (narrowed by the owner's ruling of 2026-11-20 on aries#s264: a reviewed,
green change lands unless it loosens access or a check, changes auth, secrets or a contract beyond
what the owner decided, or removes a feature). Review it, then bring it to the owner in one line
instead of landing:
- a change that loosens access or a check: one that opens a port or a network path, widens what an
  unpaired or remote client reaches, or loosens or removes a check in CI, a workflow or a gate
  (`.github/`, `scripts/gate/`, `.gitleaks.toml`) on a contract that is not changing. A change
  that only tightens access is the agent's;
- authentication, pairing, the file gate and its capability stamps, or secret masking, changed
  beyond what the owner decided;
- the public contract (CLI flags, the `--json` streams, the on-disk formats other tools read),
  changed beyond what the owner decided;
- removing a feature;
- releases, version numbers and the Homebrew formulas, which keep this repository's own rule.

**The owner's choice on a change covers landing it as chosen** (the same ruling): once an
independent reviewer approved the exact head and CI is green on it, note the decision on the change
and land it, with no second request to land.

**A first-time contributor's** fork PR needs its workflow runs approved in the GitHub UI: approve
them only after reading the diff for changes to workflows or anything that reaches secrets, which is
part of the review. CI must run and pass BEFORE the merge. Never `gh pr merge --admin` past pending
checks: the pre-push hook cannot see a server-side merge, so CI's guard job is the ONLY identity
check on that path (#16 leaked a work email exactly this way; the accepted commits are
sha-allowlisted in ci.yml).

## Gate every change on
`cargo fmt --check`, `cargo clippy --all-targets` (no new warnings), `cargo test`
(runs BOTH crates via workspace default-members; deterministic — no terminal needed;
the tmux e2e is opt-in), and `scripts/gate/gate.sh` printing `BYTE-IDENTICAL: PASS`
(fixture data lives in `$SC_GATE_DIR`, default `~/.cache/claude-replay-gate`; intentional output
changes are verified line-by-line then re-baselined — see `scripts/gate/README.md`).

For adapter event-mapping changes, also follow
`docs/adapter-rendering-validation.md`: render a minimal Claude-shaped reference and the target
agent transcript through the same binary/options, compare their semantics under default and
`--full`, and keep all agent-specific normalization inside the adapter.

## Layout
A Cargo **workspace** with eight library/binary crates, layered for multi-level reuse
(#71, #87): engine → agents → core (facade) → present → {tui, html} → the root binary
crate — plus `claude-replay-browser-tests/`, a member deliberately kept OUT of
`default-members` so its headless-Chrome dep never reaches an ordinary build — plus
`vendor/mdrev/`, the PINNED mdrev release (#274): data only, versioned as the release it holds,
and a dependency of `claude-monitor` alone — plus
**`claude-monitor/`** — the machine-wide session index (#98): a loopback web service whose
page is the app shell; scan/state/cards in `src/index.rs`; lazy population — a session's durable
entry (at the monitor's OWN root, `~/.cache/claude-monitor`) is written by VISITING it,
never by a sweep. It is **lib + bin**: `src/lib.rs` exposes `index` (the scan and the send
DECISIONS), `consent` (grants + the passcode), `cost`, `state`, `control` (the pairing
token and the two send transports, #133), and `routes` (THE route table, #47: the API arms,
the assets and the service fallthrough). Each
crate re-exports the lower layers' modules at its root (`crate::model`, `crate::present`,
…), so moved code reads unchanged. One shared version: bump `[workspace.package] version`
in the root Cargo.toml — the single spot per release.

**`claude-replay-engine/`** — the agent-FREE machinery (#87 step 3): the data model, the
fold, sessions/stores, the follower, the discovery vocabulary, the `TranscriptAdapter`
trait, and `seam` — the audited contract adapter code builds on. A third party adds an
agent against this crate alone.

**`claude-replay-agents/`** — the built-in adapter families (`agents/{claude,codex,
qoderwork}/{model,metrics,discover}.rs`), their `TranscriptAdapter` impls, and the
`REGISTRY` slice. The crate boundary + the `agents_import_only_the_seam` audit keep
family code on the seam. The machinery-with-real-adapters integration tests live in
`tests/engine_integration.rs` (a dev-dep cycle would compile two engines inside engine).

**`claude-replay-core/`** — the FACADE: engine wired to the agents' registry, presenting
the same API core always had (`adapter()`/`adapters()`, registry-driven discovery
(`detect_agent`/`resolve_any`/`candidates_all`), `Transcript`, the `parse_session*`
dispatchers; everything else re-exported from the engine). **No** TUI/HTML/CLI deps
(only `serde`/`serde_json` + `anyhow`, and `libc` on unix for the process probes); the crate
boundary enforces "core is presentation-agnostic".
Which sessions a live process runs now is core's too (`session_processes`):
`docs/notes/sessions-and-processes.md`. The module map of the engine and the adapter families is in
`docs/notes/code-map.md`; the QoderWork family, which also serves Qwenwork and mirrors its opencode
chats, in `docs/notes/qoderwork.md`.

**`claude-replay-present/`** — presentation SUPPORT, frontend-agnostic: `cache/` the session
residency cache (`SessionCache` over a client-built `Entries` provider (#167) — `PerSession` /
`SingleWriter` / `Transient` (`--no-cache`) — registry + TTL reaping, `SharedSession` + the
cursor-pull protocol, tier-b spill wiring) · `present.rs` the plain-text summary formatters (spawn
chips, tool display names, edit summaries; re-exports core's `summary` phrasing) · `highlight.rs`
the syntect highlighter (returns ratatui `Span`s — the shared span vocabulary; ratatui is a
types-only dep here, no terminal backend) · `sys.rs` (`deduce_stem`, `reveal_in_file_manager`, and
where a RUN puts its own directories — `run_dir`/`reclaim`, client-side on purpose: the cache owns
only the SHARED root) ·
`args.rs` the shared `Args` options type (plain data; the `cli` feature adds the clap derive —
library consumers stay clap-free).

**`claude-replay-tui/`** — the terminal frontend: `view.rs` state machine + draw
(TestBackend-testable) · `app.rs` terminal + input · `render.rs` blocks → styled ratatui lines ·
`markdown.rs` md → ratatui lines · `wrap.rs` wrapping · `theme.rs` styles · `picker.rs` fuzzy
session picker · `clipboard.rs`. Only `app`/`view` are public.

**`claude-replay-html/`** — the HTML frontend, no terminal deps: `html_export/` (`mod.rs`
render core · `bundle.rs` the `--dump-html`/`--dump-all-html` offline writers · `serve.rs` the
`--html` live server, which always tails; it serves over a loopback HTTP server since a
`file://` page can't `fetch`) → one self-contained `.html` (fixed shell + `html/export.{css,js}` embedded; Rust
emits a JSON block stream, the JS renders it). Every page reaches the browser's stores only through `crPageStore`
(`html/page-store.js`, emitted ahead of `export.js`); `--no-storage` swaps in `page-store-memory.js`
for a frame sandboxed without its origin, where every store throws and a host's lint flags the names,
and `a_no_storage_page_names_no_browser_store` holds every other page source to naming none (#s124).
How the stream changes, and how the page loads a session's records, is in
`docs/notes/loading-records.md`.

**`claude-replay`** (root) — the thin assembly crate: clap CLI (`run_viewer`), `jdi/` the
**`agent-jdi`** binary (unattended-run supervisor; see `src/jdi/DESIGN.md`), and compat
re-exports so `claude_replay::model`, `claude_replay::tui::app`, … keep their old paths.

The viewer's phased plan (P0–P8) is **built** — see `DESIGN.md` for the design
notes and the open backlog. Borrowed ideas are credited in `ATTRIBUTION.md`.
