# agent-replay — Developer Guide

> A standalone, visual render of this guide is published at
> [tanghong123.github.io/claude-replay/developer-guide.html](https://tanghong123.github.io/claude-replay/developer-guide.html);
> the architecture companion at
> […/architecture.html](https://tanghong123.github.io/claude-replay/architecture.html).

Practical guidance for working on — and building on — the `agent-replay` workspace (crate
names keep the historical `claude-replay-*` prefix; the binaries are `agent-replay`,
`agent-monitor`, `agent-monitor-fleet`, `agent-jdi`): how to build and test it, which crate
to depend on for which job, how to add an agent, and how to build a new presentation on the
shared layers. For the system design behind all of this, see
[Architecture](architecture.md).

---

## 1. Build & test

```sh
cargo build --workspace
cargo test  --workspace       # deterministic; every crate; no terminal needed
```

**Gate every change on** (CI enforces these):

```sh
cargo fmt --check
cargo clippy --all-targets    # no new warnings
cargo test                    # workspace default-members = every crate
scripts/gate/gate.sh          # byte-identical frozen-fixture diff → must print PASS
RUSTDOCFLAGS="--deny warnings" cargo doc --workspace --no-deps --document-private-items
```

Run that last one **verbatim** — both flags matter. `--document-private-items` makes rustdoc
resolve links into private modules, so a link that is fine in a public-only build errors here
(and vice versa). The API-docs job runs independently of Release, so a shortened local check
fails *after* the tag and the brew tap have already shipped.

The byte gate renders a frozen transcript set through `--dump`, `--dump-html`, and the
bundle writer and diffs against a baseline (fixture data in `$SC_GATE_DIR`, default
`~/.cache/claude-replay-gate` — a durable home, deliberately not `/tmp`). Engine refactors must be output-preserving; intentional output changes are
verified line-by-line and re-baselined — see [`scripts/gate/README.md`](../scripts/gate/README.md).
Underneath, the streaming parse is additionally pinned to frozen `parse_main`/`parse_lines`
oracles (`#[cfg(test)]` equivalence gates in `claude-replay-agents`'
`agents/{claude,codex}/model.rs` families).

For changes to an agent's event mapping, use the
[synthetic-transcript adapter validation playbook](adapter-rendering-validation.md): describe an
equivalent action in a small Claude-shaped reference, render reference and target through the same
binary/options, and normalize only in the target adapter.

## 2. Testing a TUI with no terminal

The viewer is **fully testable headless** — never skip or stub a feature "because it needs a
terminal". Three levels:

1. **Deterministic (preferred).** Drive `view::View` under ratatui's `TestBackend`: render to
   an in-memory buffer, call the view's methods, assert cells. All viewer state lives in
   `View` (separate from the terminal wiring in `app.rs`) precisely so this works. See the
   `#[cfg(test)]` tests in `claude-replay-tui/src/view.rs`. **Add a `TestBackend` test for
   any new interactive behavior.**
2. **End-to-end.** `tests/tmux_smoke.rs` runs the real binary inside a private `tmux -L`
   server with no controlling TTY, driving it via `send-keys`/`capture-pane`. It's
   `#[ignore]`d; run `cargo test --test tmux_smoke -- --ignored`.
3. **Quick plain check.** `agent-replay <path|--latest> --dump -` renders the transcript to
   stdout with no TUI — good for eyeballing parsing/markdown/diffs in a pipe. Add `--json`
   for the structured block stream instead (one JSON object per block — `kind`, per-turn
   timestamps, tool `status`/`exit`/`ms`), the shell-out form for non-Rust consumers.

## 3. The crates and their responsibilities

Pick your dependency by the job (details: [Architecture §2](architecture.md#2-the-pipeline--and-where-it-lives)):

| you want to… | depend on | you get |
|---|---|---|
| analyze transcripts (stats, ETL, CI checks) | `claude-replay-core` | parse/follow/discover, `Block`/`Session`/`Metrics` — deps: `serde_json` + `anyhow` |
| bring your own agent set | `claude-replay-engine` | the agent-free machinery + `TranscriptAdapter` + the `seam` — you supply the adapters and the registry slice (the built-ins live in `claude-replay-agents`) |
| build your own frontend | + `claude-replay-present` | `SessionCache` (live residency **and** the cross-run durable cache), the pull protocol (both halves), fold policy, summaries, highlighting, `Args` |
| embed the existing UIs | + `claude-replay-tui` / `claude-replay-html` | the terminal viewer / the HTML exporter + live server |

The sections below are one worked example of each level — and every example is how **our own
binaries actually consume the layers**, so they can't rot into pseudo-code.

## 4. Level 1 — core alone: transcript analysis

`claude-replay-core` is sans-io and presentation-free. The one-shot surface:

```rust
use claude_replay_core::{parse_session, Block};

let session = parse_session(std::path::Path::new("session.jsonl"))?;  // agent auto-detected
println!("{} blocks · {} turns · {}", session.blocks().len(),
         session.index.turns.len(), session.metrics.footer());
for t in &session.index.tools {           // derived rollups — turns · tools · attachments —
    tally(&t.name, &t.target);            //   are pre-built; no block scan needed
}
for (id, sa) in &session.sub_agents {     // the spawn tree: liveness + rolled-up cost
    println!("{id}: {:?} · {:?}", sa.status, sa.subtree_cost);
}
```

`parse_session_enriched` is the same call plus the path-aware wrapper: each spawn's child
transcript is parsed into its `SubAgent::blocks` and per-subtree costs roll up — that is
the only difference. `session.tasks` (the task-queue op-log behind the tasks panel) and
`session.index.attachments` come with every parse.

### Finding sessions — discovery as a library

A real application rarely starts with a path in hand. The facade's `discover` module is the
one implementation of "which sessions exist, whose are they, and how do they group" — the
store layouts, the repo-root walk, the session keying. Three worked shapes, each a real
production consumer of these APIs:

**A picker or launcher** — cwd-scoped, ranked, exactly the list behind the interactive
picker:

```rust
use claude_replay_core::discover::{candidates_all, resolve_any};

for c in candidates_all(None) {              // or Some(Agent::CODEX) to filter one store
    // c.path · c.agent · c.project (the session's repo, as its leaf dir name) ·
    // c.snippet (first real user prompt, one line) · c.mtime ·
    // c.cwd_affinity (true = a session of the directory you launched from)
}
let latest = resolve_any(None, None, true)?;  // what --latest does; or pass a target
```

**A usage-metrics dashboard** — machine-wide token/cost reporting across every agent.
`store_all` enumerates **every transcript on the machine** from each adapter's own store
(provenance comes free — the entry's `agent` is the store that held the file, so identical
in-band formats are still told apart); the metrics-only fold prices each one without
building blocks; sub-agent transcripts roll their spend onto the root session; and
`session_key` gives the stable per-repo grouping a report aggregates by:

```rust
use claude_replay_core::{adapter, discover, Agent};

let cutoff = now - 7 * 86_400.0;
for e in discover::store_all(None) {                  // every agent, newest first
    if e.mtime < cutoff { break; }                    // mtime is the cheap window key
    let mut r = std::io::BufReader::new(std::fs::File::open(&e.path)?);
    let metrics = adapter(e.agent).parse_reader(&mut r);   // tokens/cost only — no blocks
    let key = discover::session_key(e.agent, &e.path);     // "p:<repo>" or "a:<label>" —
    report.entry(key.key).or_default().add(metrics);       //   stable across sessions
}
// Sub-agent spend is NOT inside the parent transcript for modern stores — list the spawn
// files with their lineage and bank each onto its root session's account:
for a in claude_replay_core::adapters() {
    for (path, _own_id, parent_id) in a.store_subagent_transcripts() {
        /* price `path` the same way; credit `parent_id`'s root */
    }
}
```

(`SessionKey` also carries `hidden_by`, so a dashboard and the session monitor can honor
the same user hide-list; `discover::repo_root_for`/`project_path_for` are the shared
repo-root walk when you need the path facts individually, by agent, since not every agent's
transcript names its folder; `folder_beside_transcript` says which agents those are, by agent
alone, when you have no transcript to look at; `subagent_source(s)` resolves a spawn's child
transcript when you hold ids rather than sweeping.)

**A cross-repo progress collector that cannot link Rust** — the same two halves as CLI
JSON (the shell-out vocabulary). Discovery windows by mtime *before* any transcript is
opened; content is the structured block stream:

```sh
# which sessions were touched this day, across every agent's store:
agent-replay --paths --all --since 24h        # → JSON: path · agent · mtime · repo facts · session_key

# what happened in one of them — one JSON object per block:
agent-replay <path> --dump - --json |
  python3 -c 'import sys, json
for line in sys.stdin:
    b = json.loads(line)
    if b.get("status") == "failed":           # tool failures, structurally
        print(b["turn_ts"], b["name"], b["target"])'
```

Both read the transcripts directly — no cache, no locks, nothing written — so a collector
can sweep while live viewers hold their sessions.

### Tailing a live session

The follower a real viewer runs on: [`FollowParser`] bundles a byte-offset tail with the
incremental fold — the first poll folds the whole current file, every later poll folds only
appended bytes. `poll_delta` also hands you `changed_from`, the first block index that
differs, so you keep everything before it and re-render O(turn), not O(session):

```rust
use claude_replay_core::Transcript;

let mut f = Transcript::detect(&path).follow();  // or Transcript::open(agent, path)
loop {
    if let Some((blocks, times, metrics, changed_from)) = f.poll_delta()? {
        rerender_from(&blocks, changed_from);    // keep [0..changed_from) untouched
    }                                            // None = idle tick — nothing appended
    wait_for_next_tick();                        // your cadence; the TUI reuses its input tick
}
```

Truncation and compaction are absorbed for you: the tail detects the rewritten prefix, the
fold rebuilds, and the same `changed_from` tells you how much of your render survived (on a
rewrite: none — it comes back `0`). `f.tasks()` refreshes a task panel from the same poll,
no session assembly.

### Bring your own I/O — the sans-io accumulator

That follower is just `LineSource + SessionAccumulator` — the bounded eliding line reader
(oversized string values become exact-substitution markers; offsets always index raw bytes)
feeding the fold. When the lines come from somewhere
the library shouldn't dictate — a socket, an mmap, a test vector — drive the
**sans-io [`SessionAccumulator`]** yourself, and *read it while it runs*
([Architecture §5](architecture.md#5-the-sans-io-accumulator--one-fold-every-acquisition-mode)
is the deep dive):

```rust
use claude_replay_core::{adapter, engine::SessionAccumulator, Agent};

let mut acc = SessionAccumulator::new(adapter(Agent::CLAUDE));
let (mut offset, mut rendered) = (0u64, 0usize);
for line in my_source_of_lines() {           // a file, a socket, a decompressor, a test
    acc.advance_at(offset, &line);           // one line resident at a time
    offset += line.len() as u64 + 1;
    let sr = acc.stream_read(rendered);      // committed[rendered..] + the open turn —
    rendered += sr.committed_delta.len();    //   the delta read; never clones the session
    show(acc.session_meta());                // maintained O(turn) header, readable any time
}
let session = acc.into_session();            // batch ending — consumes; the live readers
                                             //   above never needed it
```

This is not a side door — it is the *only* fold in the workspace. The engine's constructors
take the adapter itself (`&'static dyn TranscriptAdapter`); the facade's `adapter(agent)`
curries the id. `parse_session`, the follower, and this loop all feed the same fold — only
the I/O around it differs. Two performance levers worth knowing:

- **Storage injection:** `SessionAccumulator::with_store(adapter, TierBStore::file(path)?)`
  spills committed block *content* to disk as it folds — RAM stays O(open turn) + a
  12-byte-per-block locator table. `into_session()` then yields a `Session<Deferred>`; read
  blocks back through the `BlockAccess` trait. This is one instance of the **`BlockStore`
  seam** — see [Choosing your `BV`](#choosing-your-bv-the-blockstore-seam) for the general
  mechanism (the live HTML server takes it further: its store *renders* at put time).
- **Random access:** `acc.committed_tail(from)` materializes *any* committed range back out
  of the store on demand (it bounds on `BlockRead`) — the scroll-back complement to the
  `stream_read` delta above, and the reason a spilled store costs no resident RAM to
  re-read.

### The bounded line read — `LineSource` and the elision policies

Real transcript lines run to megabytes (base64 attachment bodies), and every read path in
the workspace goes through one bounded primitive rather than `BufRead::read_line`. When
your I/O source is a file, use it too — it is what keeps the fold's resident memory flat
and what stamps the byte offsets everything downstream depends on:

```rust
use claude_replay_core::engine::{Elision, LineSource, TornTail};
use std::io::BufReader;

let file = std::fs::File::open(&path)?;
let mut src = LineSource::new(
    BufReader::new(file),
    0,                       // the absolute file offset of the reader's next byte
    TornTail::Yield,         // one-shot read: the last line is all there is
    adapter.elision(),       // the agent's policy — or pick your own from the menu below
);
while let Some((offset, line)) = src.next()? {
    acc.advance_at(offset, &line);       // offsets always index RAW file bytes,
}                                        //   elided or not — locators/cursors depend on it
println!("elided values on {} lines, {} bytes skipped", src.elided.elided_lines, src.elided.elided_bytes);
```

The pieces, and what each is for:

- **`Elision` — the policy.** `None` elides nothing (identity-sensitive reads — CRC,
  dedup — verbatim output, bounded only by the 64 MB ceiling). `Aggressive` elides *any*
  string value over the 64 KB threshold (provably metric-neutral — the metrics folds'
  policy). `Keys(&[&["file", "base64"], …])` elides only values whose enclosing
  object-key chain ends in one of the given suffixes — the block-building policy, so
  content that renders is never silently truncated; only known attachment-bearing paths
  elide. Unmatched shapes fail safe toward keeping bytes.
- **The marker.** An elided value reads `{prefix}<elided:{offset},{len}>{postfix}` — the
  first/last 64 bytes stay (the prefix keeps content sniffing working), and
  `offset`/`len` address the elided bytes in the raw file: splice them back over the
  marker and the original line returns byte for byte. The line stays valid JSON of the
  same shape, so `serde_json`, your decoder, and the fold all run unmodified. Elision is
  invisible to the fold (`fold ∘ elide ≡ fold`): an elided attachment decodes to the same
  locator, plus a span hint that `Transcript::load_attachment` uses to seek directly.
- **`TornTail` — the live-file question.** A file mid-append may end without a newline.
  `Stop` leaves the cursor on the last *complete* line (what a durable cursor — the
  follower's, the metrics fold's — requires; check `last_was_torn()` and come back).
  `Yield` hands the final unterminated line out as-is (the one-shot whole-file reads).
- **`src.elided: ElisionCounts`** — the gauges (values elided, bytes skipped),
  accumulated across the source's lifetime, for consumers that report coverage.

For a quick scan that doesn't need offsets, there is a one-liner:

```rust
for line in claude_replay_core::engine::bounded_lines(&path, Elision::Aggressive) {
    /* each String is already bounded */
}
```

(Adapter authors: the seam re-exports the same items — `claude_replay_engine::seam::{
LineSource, Elision, …}` — and your `TranscriptAdapter::elision()` is where your format's
`Keys` policy lives; see [Adding an agent](#7-adding-an-agent).)

### Attachments load lazily

Embedded files and images never balloon a resident `Session`: an `Attachment` block holds a
**locator**, never the bytes. The locator is `AttachmentContent::Deferred { at, index, span }`
— the raw line's byte offset, the ordinal among that line's loadable attachments, and (when
the bounded reader elided the value during the parse) an optional **span hint** pointing
straight at the bytes, so loading seeks directly instead of re-scanning the line.
`session.index.attachments` lists them (`kind · name · at`); load one on demand through the
source handle, use it, drop it:

```rust
use claude_replay_core::{Block, LoadedAttachment, Transcript, model::AttachmentContent};

let transcript = Transcript::detect(&path);      // the same handle that parsed it
let entry = &session.index.attachments[i];       // picked from the rollup
if let Block::Attachment(a) = &session.blocks()[entry.at] {
    if let AttachmentContent::Deferred { .. } = a.content {
        match transcript.load_attachment(&a.content)? { // seeks the span, or re-reads ONE line
            Some(LoadedAttachment::Text(body)) => save(&a.name, &body),
            Some(LoadedAttachment::Base64 { mime, b64 }) => embed(&mime, &b64),
            None => {}                              // stale locator — nothing loadable
        }
    }   // AttachmentContent::None = path-only: offer reveal-in-file-manager instead
}
```

A runnable example lives at
[`claude-replay-core/examples/parse.rs`](../claude-replay-core/examples/parse.rs):

```sh
cargo run -p claude-replay-core --example parse -- <transcript.jsonl> [--follow]
```

### The API reference (auto-generated, always in sync)

For the **exhaustive per-object reference** across all seven crates, use rustdoc — generated
from source + doc comments, so it never drifts:

```sh
cargo apidoc          # build the reference into target/doc/  (alias in .cargo/config.toml)
cargo apidoc --open
```

It documents internal items too (`TranscriptAdapter`, the `Replayer`, the tokenizers) — the
reference manual behind this guided overview.

## 5. Level 2 — build your own frontend on core + present

`claude-replay-present` is the layer that makes a *new* presentation cheap — say a native
macOS app (SwiftUI shell over a Rust core), an egui viewer, or a bot that posts session
summaries. What it hands you, and where our own frontends use exactly the same thing:

| entity | what it does for you | real consumer in this repo |
|---|---|---|
| [`SessionCache<P, A, E>`] | **the unified data layer** ([Architecture §7](architecture.md#the-unified-data-layer-sessioncachep-a-e)): keyed residency + your three choices — the live store `P` (ONE resident kind serves both the in-process view and the wire protocol), the sidecar type `A`, the durable entry provider `E`; 30 s TTL reaps idle residents | TUI: `SessionCache<ArcLog, ViewSidecar, TuiEntries>` · HTML server: `SessionCache<RecordStore, ServeAux, HtmlEntries>` — same type, both frontends |
| the entry providers ([`Entries`]: `PerSession` / `SingleWriter` / `Transient`) + [`DurableStore`] | **the cross-run cache** ([Architecture §7](architecture.md#across-runs-the-durable-session-cache)): a later process resumes the fold instead of re-reading the transcript — `admit` does the locking, validation, alignment and resume-or-rebuild decision behind one call; the provider (built by YOU, once, at startup) owns everything filesystem-shaped | both frontends; `--no-cache` selects `Transient` — still a real cache, nothing durable |
| `SharedSession` | a pull-servable live session: server-side patched committed/provisional zones + epoch/gen, and (when durable) the record writer that runs under the same lock as the fold | `serve.rs` builds one per followed session |
| `Cursor`/`pull`/[`PullClient`] | the incremental wire protocol, both halves in Rust | the `/pull` route serves it; the embedded JS mirrors `PullClient` transition-for-transition |
| `fold` (core) + `Args` | which block types start collapsed; the shared options type (clap only behind the `cli` feature) | both frontends call `args.fold_policy()` |
| `present` + core's `summary` | spawn chips, edit summaries, tool display names, activity/turn phrasing — the *voice* of the product | TUI `render.rs` and the HTML emitter, so wording can't drift |
| `highlight` | syntect highlighting returning toolkit-neutral `HlSpan`s (text + xterm-256 color index — no ratatui dep) | the TUI maps them to ratatui spans; the HTML exporter to `<span>`s |
| `sys` | `deduce_stem`, `reveal_in_file_manager` | the dump stem + the ⏎-on-a-path affordance in both UIs |
| `SessionCache` aux slot | per-session **presentation sidecar** — derived view state (put-once can't hold it; the consumer owns validity) | the TUI parks evicted frames' `ViewSidecar` (heights, search index, folds, scroll) and re-adopts on reload |
| `BlockStore`/`BlockRead` (core) | **your frontend decides what the `Session` stores per block** — see the walkthrough below | `InMemoryStore` (TUI/batch: `BV = Block`), `TierBStore` (`BV = Deferred`, serde bytes on disk), the html crate's `RecordStore` (`BV = RecordLocator`, rendered wire JSON) |

**The in-process shape** (what the TUI does — `app.rs`, simplified): borrow your UI's idle
tick, never spawn a follower thread — and with an `ArcStore` live store (#84/#85), the cache
retains the ONE authoritative copy of the blocks while your view holds `Arc` references
(a tick costs O(delta) refcount bumps; a resync-from-zero is served from memory):

```rust
type MyCache = SessionCache<ArcLog, MySidecar, Transient>;
let cache = MyCache::new(Transient::in_dir(run_dir));   // or a durable provider — see below
cache.register(&id, Transcript::open(agent, path));
// `admit` is the ONE way a resident comes into being — it takes ownership of the durable
// entry (under `Transient`, trivially) and builds the store via your closure, once.
let Admission::Owned { session, .. } = cache.admit(&id, |_| Ok(ArcLog::memory())) else {
    unreachable!("a transient admission cannot be denied");
};
loop {
    if no_input_for_250ms() {
        if let Some(Ok(d)) = cache.poll_view(&id) {
            // splice: keep [0..frontier), append Arc clones of d.committed_delta +
            // d.provisional, re-derive from d.changed_from — see View::apply_view
            view.splice(d);
        }
    }
    cache.reap(30_000);   // idle residents fall back to cheap registrations
}
```

(Prefer whole-`Session` values instead? Use the core's own follower —
`FollowParser::poll`/`poll_delta` — or batch `parse_session`; the cache's job is live
residency, and its two protocols share one resident. See the protocol table in
[Architecture §7](architecture.md#the-unified-data-layer-sessioncachep-a-e).)

**The decoupled shape** (a worker thread, a subprocess, or a network hop away): serve
`PullReply`s from a `SharedSession` on one side, hold a [`PullClient`] on the other. The
client owns the cursor; the server stays per-client stateless — N windows work for free.

```rust
// server side (any transport):            // client side:
let ss = SharedSession::open(agent, path); let mut pc = PullClient::new();
ss.advance()?;                             let applied = pc.apply(&reply);
let reply = ss.pull(request_cursor);       if let Some(d) = applied.first_changed {
/* send `reply` */                             rerender_from(pc.blocks(), d);
                                           } // next request carries pc.cursor()
```

For the macOS-app sketch specifically: the Rust side is those ~10 lines behind a small FFI
(or a local socket); SwiftUI renders `pc.blocks()` and re-draws from `first_changed`. Fold
defaults come from `FoldPolicy`, block styling classes from `model::block_kind`, summaries
from `core::summary` — your app speaks the same visual language as the TUI/HTML for free.
Keep the rendered-window discipline (only materialize views near the viewport;
[`design/dom-virtualization.md`](../design/dom-virtualization.md) is the transferable
technique doc).

### The shared voice — folds, summaries, diffs, highlighting

Everything that makes the product's *wording and default shape* sits behind a handful of
small calls; a new frontend inherits the voice instead of re-inventing it:

```rust
// which blocks start collapsed — the default the TUI and HTML both apply
let policy = FoldPolicy::from_flags(false, None, None);  // (--full, --fold, --unfold)
if policy.collapses(&block) { /* render folded, expand on demand */ }

// the phrasing — turn headlines, activity strips, chips, tool labels
summary::turn_summary(duration_secs, &tools);  // the turn's one-line headline
summary::activities(&tools);                   // "3 edits · 2 reads · 1 command…"
present::spawn_chip(&sub_agent);               // "12 tools · done" (sync + async aware)
present::edit_summary(adds, dels);             // "Added 12 lines, removed 3 lines"
present::display_name(name);                   // Edit/MultiEdit → "Update", MCP names kept

// diffs — agent-neutral rows from the transcript's own structuredPatch (never the
// working tree, which may have moved on since the session ran)
let groups = diff::diff_row_groups(&diffs, patch);  // Vec<DiffGroup{rows, max_line}>
for g in &groups {                                  // one group per hunk; max_line
    for row in &g.rows { /* row.kind (Ctx/Add/Del) · row.num · row.text */ }
}                                                   //   sizes your line-number gutter

// syntax highlighting — toolkit-neutral spans (text + xterm-256 color index)
let lines: Vec<Vec<HlSpan>> = highlight_spans(code, lang_token);
```

The TUI maps `HlSpan`s to ratatui spans, the HTML exporter to `<span class="hl-…">`s; both
phrase chips and headlines through these same functions — which is why the frontends can
never drift apart in wording, numbering, or fold defaults, and neither will yours.

### Choosing your `BV` (the `BlockStore` seam)

`Session<BV>` is generic over what it stores per block, and **the presentation layer decides
what `BV` is**: the `Block` itself, auxiliary per-block state your renderer needs, an
explicit pointer into a file you maintain, a deferred block locator, or any combination —
the one constraint is that a `BV` is written **once**, as its block commits, so it must not
depend on interactively-changing view parameters (the TUI's wrapped heights depend on width
and fold state, which is why they live in an invalidatable view cache instead).

Implement `BlockStore` and inject it (`SessionAccumulator::with_store`,
`SharedSession::with_store`, `SessionCache<YourStore>`):

```rust
impl BlockStore for MyStore {
    type Bv = MyPerBlockValue;                       // what Session.committed holds
    fn put(&mut self, b: Block, at: BlockIndex,
           user_times: &[Option<EpochSeconds>]) -> Self::Bv {
        // called exactly once per block as it crosses the durability frontier;
        // `user_times` is the session's per-turn clock (render-at-put stores index it)
    }
    fn reset(&mut self) { /* source truncated: discard, the session rebuilds */ }
}
```

Two optional capabilities refine what your store can feed:

- **`BlockRead`** — implement it iff your `Bv` can reconstruct its `Block` (lossless stores:
  identity, serde bytes). Everything that rebuilds block streams — `snapshot()`, `poll()`,
  `committed_tail`, `SharedSession::pull` — bounds on it, so the compiler tells you exactly
  which consumers a one-way projection store can't feed (and keeps them off it).
- **[`DurableStore`]** (present) — `load_from` + `backing_len` + `adopt`. It is what makes
  your cache survive the process; the next section is the whole of it. (What a lock-holder
  *publishes* about itself — a port, a pane — is not the store's concern: that note is typed
  on the entry provider, [`Entries::Note`].)

Three in-repo stores calibrate the design space: `InMemoryStore` (identity — `BV = Block`),
`ArcLog` (`BV = Arc<Block>` — the cache retains the one authoritative copy and readers hold
references, #84, with an append-only backing so the next run resumes, #96), and the richest one,
`claude-replay-html`'s `RecordStore`
(`html_export/record_store.rs`): `Bv = RecordLocator{offset, len}` into `<id>.records`;
`put` **renders the committed block to its wire-format JSON record** as the side effect and
returns the pointer — the `Session` itself captures the session in the exact form the
frontend serves, `/pull` answers committed zones as pointers clients range-read directly,
and no second representation exists. It implements `BlockStore` + `DurableStore` but
deliberately **not** `BlockRead` (a wire record is a one-way projection) — the type system
then keeps every committed consumer on the pointer path. See the
[architecture showcase](architecture.md#showcase-sessionbv-in-the-live-html-server) for the
serving-CPU consequence.

### Making your cache durable — the `DurableStore` seam and the entry providers

Three more methods on your store, and your frontend stops re-reading transcripts it has
already read. The design is in
[Architecture §7](architecture.md#across-runs-the-durable-session-cache); this is the API.
Two seams share the work: **`DurableStore`** (on your store) says how committed bytes load
and adopt; an **entry provider** (built by you, once, at startup) says how the on-disk entry
is guarded — locked per session, covered by one root claim, or not at all.

```rust
impl DurableStore for MyStore {
    /// Reload the committed `Bv`s from byte `at` onward — the ONE frontend-specific step in
    /// a load, and the only one that costs O(session). Drop a torn trailing record AND cut
    /// the file, or the next append splices onto half a record and every locator past it
    /// addresses garbage.
    ///
    /// `at` is what makes a RE-admission cheap: a caller holding the blocks that occupy the
    /// first `at` bytes gets back only what follows. `load()` is `load_from(0)`.
    fn load_from(&mut self, at: u64) -> io::Result<Vec<Self::Bv>>;

    /// Bytes you have written. The cache compares it against the file to decide whether a
    /// released-but-resident session still describes the entry (`Origin::Retained`), so it
    /// must count exactly the bytes your `put`s appended — no more, no less.
    fn backing_len(&self) -> u64;

    /// Adopt a restored prefix of exactly `n` blocks with header `meta`: cut the backing to
    /// `n`, and seed any render continuation you DERIVE from it. One call because it is one
    /// event — splitting them would let a continuation count blocks the cut just removed.
    fn adopt(&mut self, n: usize, meta: &SessionMeta) -> io::Result<()>;
}
```

Then build the **provider** and hand it to the cache. `PerSession` is the shared-root
discipline (one lock file per `<presentation, session>` entry — several processes may
legitimately share the root, each owning different sessions); its liveness rule and the
note it publishes for peers are configured **once**, here, not per call:

```rust
type MyCache = SessionCache<MyStore, MySidecar, PerSession<MyNote>>;

// `default_root()` is $XDG_CACHE_HOME/claude-replay/sessions — None when neither it nor
// $HOME resolves, which is a host with nowhere to be durable, not an error.
let cache = match (no_cache, cache::admit::default_root()) {
    (false, Some(root)) => {
        let entries = PerSession::<MyNote>::new(root, Presentation::Tui, Versions::current(None))
            .liveness(|h| lock::pid_alive(h.pid))   // a server ANDs in a port probe
            .note(MyNote::here());                  // known at startup? published on acquire
        entries.gc();                               // sweep stale entries — explicit, client-owned
        MyCache::new(entries)
    }
    // --no-cache (or nowhere durable): a REAL cache that serves every admission —
    // no locks, no metadata, no resume; a RAM store under it writes nothing at all.
    _ => SessionCache::new(Transient::in_dir(run_dir)),
};
cache.register(&id, Transcript::open(agent, path));

// `admit` does the locking, the version and identity checks, the alignment and the
// resume-or-rebuild decision — what you write is a `match` with TWO outcomes:
match cache.admit(&id, |dir| MyStore::open_append(&dir.join("blocks.jsonl"))) {
    Admission::Owned { session, origin } => run(session, origin),
    Admission::Denied(Denial::Held(h))   => refuse_or_redirect(h.note), // typed: YOUR note
    Admission::Denied(Denial::Unavailable(why)) => explain(why),        // machine problems
}
let _ = cache.publish(&id, MyNote { port });  // only for a fact that arrives LATE (a server
                                              //   has no port until it binds); a note known
                                              //   at startup went on the provider above
```

(`open_append` is a constructor you write — it must open **without truncating**.
`claude-replay-tui`'s `ArcLog` is a small worked example; the two other providers are
`SingleWriter` — for a host that claimed its whole root once at startup, so entries take no
locks at all — and `Transient` above.)

Rules the API enforces or expects, and the reasons they exist:

- **Your `make_store` must not truncate.** `admit` has to read what is there before it can
  decide whether to keep it; it resets the store itself when the answer is no. A truncating
  constructor destroys the evidence the decision rests on.
- **A denial opens nothing.** There is no third "shared" outcome, so a frontend cannot
  accidentally serve an entry another process owns. What a denial *carries* is the holder's
  typed note — enough to refuse with directions (the TUI names the holder's tmux pane) or to
  redirect (the HTML server sends the browser to the holder's port).
- **The writer is the ownership.** Inside an owned resident, the metadata stream handle and
  the entry lock lease are one object; dropping it releases the lock — on every path.
  `release(id)` quiesces the session (flush, drop the writer, stop folding) and leaves it
  resident and readable; re-admit it and it thaws, retaining its blocks when the entry is
  untouched. Call `release_all()` before any `process::exit(0)` — destructors don't run
  there; everything else is covered by `Drop`.
- **`Versions::current(flavor)` is what the fold is.** Bump `FOLD_VERSION` whenever block
  output changes — the byte gate re-baseline is the moment to do it — or a resume splices
  blocks built by two different folds with no visible seam. `flavor` is for a presentation
  whose *render* has parameters (the HTML server hashes its fold policy); `None` otherwise.
- **`admit` is the only lifecycle.** A resident only comes into being through it —
  `poll_view`/`touch` on a never-admitted id are idle, not silent tailers — so "who owns
  this entry" always has exactly one answer.

## 6. Level 3 — embed the finished presenters

Both frontends are libraries with small public surfaces:

```rust
// The terminal viewer (claude-replay-tui):
claude_replay_tui::app::run(&args, &path)?;          // one session, full TUI
claude_replay_tui::app::run_interactive(&args)?;     // picker ↔ viewer flow
// …or drive `view::View` directly under TestBackend/your own terminal loop.

// The HTML frontend (claude-replay-html):
claude_replay_html::dump_html(&args, &path)?;        // one self-contained .html
claude_replay_html::dump_all_html(&args, &path)?;    // offline bundle, full agent tree
claude_replay_html::serve(&args, &path)?;            // loopback live server (pull protocol)
```

`Args` is plain data (`Default` + struct literal) unless you enable the `cli` feature for
clap parsing — a headless service never links clap:

```rust
// e.g. a CI job exporting every session it just produced:
let args = Args { width: Some(100), full: true, ..Args::default() };
claude_replay_html::dump_all_html(&args, &transcript_path)?;  // dir bundle: index.html + assets/
```

The root crate is itself just this: a thin CLI dispatch over the two frontends (plus the
`--paths`/`--dump --json` shell-out emitters) behind the `agent-replay` binary.

## 7. Adding an agent

The payoff of the [pipeline design](architecture.md#2-the-pipeline--and-where-it-lives): a new agent is **an
`impl TranscriptAdapter` over `claude-replay-engine`'s `seam`** — either in your own crate
with your own registry slice, or (for a built-in) a `model` / `metrics` / `discover` family
under `claude-replay-agents/src/agents/<agent>/` + one `REGISTRY` row. The shared engine is
never touched. Calibrate the cost by the three existing adapters: Claude and Codex both
implement child-session trees (Claude via sibling subagent files, Codex via rollout relationship
metadata); QoderWork's format matches Claude's, so it reuses Claude's decoder wholesale and
mainly supplies discovery + identity. Say we're adding `Gemini` as a built-in.

### Step 1 — mint the agent id

`Agent` is an open interned id, not an enum — nothing to extend, nothing to fork:

```rust
const GEMINI: Agent = Agent::new("gemini");   // the id doubles as the display label
```

(The three built-ins are `Agent::CLAUDE`/`CODEX`/`QODERWORK`, associated constants on the
same type — `claude-replay-engine/src/agent.rs`.)

### Step 2 — Layer 1: the decoder (`agents/gemini/model.rs`)

The only place that knows Gemini's raw line format. Provide:

- **`decode_line(line, cwd, out)`** — map one raw JSONL line to 0+ canonical
  [`Message`](../claude-replay-engine/src/engine/message.rs)s. Thread `cwd` across lines if the
  format carries it in a header.
- **`GEMINI_SHAPING: Shaping`** — the four L2 hooks: `build_tool` (raw tool fields → a
  `Block`, including tool-name normalization onto the canonical vocabulary — this is what
  makes the shared summaries/folding classify your agent correctly), `join_result`,
  `keep_orphan`, `finish_turns` (`coalesce_spans` for Claude-style grouping, or identity),
  plus the optional `time_call` (`None` when your calls carry a time of their own, as Codex's
  do; Claude's records the interval between a call's timestamp and its result's, #s993).
  Model it on `agents/codex/model.rs` (the simpler one). Import only from
  `claude_replay_engine::seam` — the audited adapter contract, enforced by the
  `agents_import_only_the_seam` test (#87).

> Everything else about parsing — the fold, back-patching, turn grouping, the queue
> lifecycle, streaming, the bounded eliding reader, the live follower — is shared and
> already done. You are writing a *decoder*, not a parser.

If Gemini embeds large base64 values (files, images), also override `elision()` so those
values elide to markers during the read instead of occupying RAM — attachment locators
then carry span hints for free. The policy is a key-suffix allowlist: only string values
whose enclosing object-key chain ends in one of the listed suffixes elide, so rendered
content can never be silently truncated (see
[the bounded line read](#the-bounded-line-read--linesource-and-the-elision-policies)):

```rust
fn elision(&self) -> Elision {
    // the paths that carry attachment BODIES in Gemini's format, nothing else
    const GEMINI_ELISION: Elision = Elision::Keys(&[&["inline_data", "data"]]);
    GEMINI_ELISION
}
```

### Step 3 — metrics (`agents/gemini/metrics.rs`)

A small `MetricsAccumulator` impl (push a line's token usage, `finish()` into [`Metrics`]).
See `agents/codex/metrics.rs`.

### Step 4 — discovery (`agents/gemini/discover.rs`)

Where Gemini keeps its transcripts. Provide `candidates_scoped(cwd)` — scope with
`discover::ancestors_below(cwd, home)`: auto-discovery must stay strictly inside `$HOME`
(see [Architecture §3](architecture.md#discovery-precisely)) — and `resolve_id(id)`. If Gemini has
sub-agents, also `subagent_source`; if it records a task list, `load_tasks`.

### Step 5 — wire it up (`adapters.rs`)

Implement `TranscriptAdapter` for a `GeminiAdapter` unit struct delegating to the modules
above (`claude-replay-agents/src/adapters.rs`). Two hooks deserve thought:

```rust
fn sniff(&self, head: &Value) -> SniffClaim {
    // Owns     — an unmistakable format marker of YOURS (Codex's rollout head)
    // CanParse — the format is readable but not proof of origin (Claude's generic shape)
    // No       — not mine
}
fn store_contains(&self, path: &Path) -> bool {
    // provenance: paths inside ~/.gemini/… are yours even if the format is generic —
    // this + sniff drives ownership vs the picker's "compatible (gemini)" badge
}
```

Then add the adapter to the `REGISTRY` slice and declare the family in `agents/mod.rs`.
(A third-party agent skips this crate entirely: the same impl in your own crate, and your
own slice handed to the engine's entry points in place of the facade's
`adapters()`.) Discovery, detection, the picker, the follower, and both frontends pick the
agent up with no further changes.

### Step 6 — test it

- An equivalence gate in `agents/gemini/model.rs` (frozen fixture → expected block list), mirroring
  `replay_tokenize_matches_*`.
- A `FollowParser` round-trip: incremental output == full re-parse at each append.
- A same-renderer semantic comparison against a minimal Claude-shaped reference; see
  [Validating agent adapters with synthetic transcripts](adapter-rendering-validation.md).
- The full gate (§1), including `scripts/gate/gate.sh`.

## 8. Repo conventions

- **Layout & module map:** [Architecture §11](architecture.md#11-where-things-live).
- **Design notes** for specific subsystems live under `design/` — e.g. the CC span rules
  (`cc-activity-coalescing.md`), the fold/coalesce/summarize extensibility study, the DOM
  virtualization technique — and `src/jdi/DESIGN.md` for the supervisor.
- Keep the per-agent modules **symmetric** (same shape + naming across agents); reviews
  check for drift.
- One workspace version: bump `[workspace.package] version` in the root `Cargo.toml` only.

[`SessionAccumulator`]: ../claude-replay-engine/src/engine/builder.rs
[`FollowParser`]: ../claude-replay-engine/src/follow.rs
[`Metrics`]: ../claude-replay-engine/src/metrics.rs
[`SessionCache`]: ../claude-replay-present/src/cache/mod.rs
[`SessionCache<P, A, E>`]: ../claude-replay-present/src/cache/mod.rs
[`Entries`]: ../claude-replay-present/src/cache/fs.rs
[`Entries::Note`]: ../claude-replay-present/src/cache/fs.rs
[`PullClient`]: ../claude-replay-present/src/pull.rs
[`DurableStore`]: ../claude-replay-present/src/cache/shared.rs
