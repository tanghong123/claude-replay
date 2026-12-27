# Where things are in the engine and the adapters

The module map of the shared engine, the per-agent families and core's helpers. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

- **Shared engine** (agent-neutral): `model.rs` the `Block` data-model vocabulary + block
classification (`block_kind`/`fold_key`) · `engine/` `replay` (the L2 `Replayer`/`Shaping`
fold + `parse_stream` driver that *builds* blocks) · `message` (L1↔L2 log) ·
`session`/`index` (`Session<BV>`/`BlockStore`/`BlockAccess`/`SessionIndex`) · `tier_b`
(off-heap/on-disk block backing) · `tasks` · `builder` (`SessionAccumulator`) · `path`/`time` ·
`metrics.rs` the `Metrics` value + pricing · `discover.rs` the `Candidate` type +
`detect_agent`/`session_cwd`/`session_id`/`subagent_source`/`resolve_any` ·
`follow.rs` incremental `FollowParser` (drives `engine/elide.rs` + `LineSource` — the bounded eliding reader, #193) · `tail.rs` byte-offset tail · `agent.rs` the `Agent` enum ·
`source.rs` a transcript's BYTES whatever form its store keeps (#s383: Codex compresses a rollout
untouched for seven days to `rollout-….jsonl.zst` and decompresses it on resume) — every content
read goes through `open`/`stream`/`len`, in the JSONL's offsets, and a session's id through `stem`;
only a "did it change" check may read the file's own metadata. The monitor keeps each one's decoded
ends under `<cache root>/decoded-tails` (#s386): `keep_tails_in` names the folder before the first
list reads one, and `check_kept_tails` clears it of what is of no more use on a thread of its own,
once the page is up (#s1319: 5,993 records beside a busy disk had kept the page away for 11 minutes) ·
`adapter.rs` the `TranscriptAdapter` trait + `adapter()`/`adapters()` registry (the one per-agent seam)
- **Per-agent adapter families** (`agents/<agent>/`, symmetric, each feeds the shared engine):
`agents/{claude,codex}/model.rs` (tokenizer + `Shaping`) · `agents/{claude,codex}/metrics.rs`
(token/cost folding) · `agents/{claude,codex,qoderwork}/discover.rs` (that agent's transcript
store). A new agent = a `model`/`metrics`/`discover` family under `agents/<agent>/` + one
`impl TranscriptAdapter` row in `adapter.rs`; the shared engine is never touched. Agent code
may reach the rest of the crate ONLY through `engine/seam.rs` — the audited adapter contract
(`agents_import_only_the_seam`); anything an adapter newly needs is added to the seam
deliberately (#87). Each adapter owns its test suite (the byte-identical equivalence gates
live in the `model` families); `model`'s tests are the agent-neutral ones only
(`block_kind`/`fold_key`, `relativize`).

Also in core (beside the vocabulary they index): `fold.rs` the `FoldPolicy` (clap-free
`from_flags`; the CLI bridge is `Args::fold_policy`) and the agent-neutral diff-row model
`diff` (`DiffKind`/`DiffRow`/`DiffGroup`/`diff_row_groups`/`line_diff` + `base64_decode`).
