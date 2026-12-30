//! **The adapter seam** (#87) — the complete, curated surface a per-agent adapter
//! (`claude-replay-agents`) may use, in one auditable place. What A.1 of
//! `design/core-layout.md` found scattered as ad-hoc imports is now the written
//! contract: an adapter that needs something new gets it added HERE, deliberately —
//! `agents_import_only_the_seam` (in `agents/mod.rs`) fails any other `crate::` path.
//! When the engine/agents crate split lands (step 3), this module's contents are
//! exactly what `claude-replay-engine` must export to adapter crates.
//!
//! Grouped by what the adapter is doing:
//!
//! - **Speaking the vocabulary** — the public data model, re-exported flat so agent
//!   files need one import root: everything in [`crate::model`], plus [`Agent`],
//!   [`Metrics`], [`Candidate`].
//! - **Feeding the fold** — [`Message`]/[`QueueOpKind`] (the L1 output), [`Shaping`]
//!   (the L2 hook table), [`SessionAccumulator`], and [`TranscriptAdapter`] itself, for code
//!   that folds through the adapter doing the work (#s668), with [`adopt_spawn_ids`] for the
//!   spawns a child names only out of band (#s669); doc-hidden, the frozen-reference
//!   vocabulary the equivalence gates drive (`QueueItem`, `stamp_user_turns`,
//!   `replay`, `parse_path_timed_for`, `build_sub_agents`).
//! - **Folding usage** — [`estimate_cost`], `parse_reader_for`, [`parse_ts`],
//!   [`TimeSpan`].
//! - **Discovering transcripts** — [`ancestors_below`], [`home_dir`], and the task
//!   sidecar vocabulary [`TaskList`]/[`TaskOp`]/[`task_from_json`], plus
//!   [`taskq_create_ops`]/[`taskq_ops`] — the agent-neutral `taskq` decode, here rather
//!   than in a family because it reads that queue's contract and no agent's.
//! - **Small shared utilities** — [`relativize`], [`epoch_secs`].
//! - **Derived-agent reuse** (a Claude-format store rooted anywhere) now lives WITH
//!   the families in `claude-replay-agents` — an intra-crate import there, no longer
//!   a seam concern (#87 step 3).

/// The batch half of spawn adoption, for a walk that folds a sub-agent's child itself (#s669: a
/// family child's own spawns still running are named only by sidecars).
pub use crate::adapter::adopt_spawn_ids;
/// The adapter trait itself, for a family whose code folds a transcript through the adapter that
/// is doing the work rather than one it names (#s668: a derived family's sub-agent tree, parsed
/// by Claude's walk, must be folded by the family's own decoder).
pub use crate::adapter::TranscriptAdapter;
pub use crate::adapter::{
    BackgroundWork, Continuation, LinePreprocessor, PreprocessedLine, SessionWriter, SpawnLink,
    SpawnRoster, StatusLineHook,
};
pub use crate::discover::{
    ancestors_below, cache_home, home_dir, Candidate, CardMemo, CardOutcome, SessionCard,
    SNIPPET_CHARS,
};
/// A command's output without its terminal styling (#270), for an adapter that reads one from
/// somewhere other than a tool result, which the fold strips itself (#s1221).
pub use crate::engine::ansi::strip_ansi;
pub use crate::engine::builder::SessionAccumulator;
// #193: the bounded eliding line reader — the one scanner every consumer shares (adapters
// hand out an `Elision` policy the way they hand out `Shaping`; third parties drive
// `LineSource` instead of growing their own scanner that drifts).
pub use crate::engine::elide::{
    parse_marker, read_line_elided, Elision, LineOutcome, MarkerSpan, ELIDE_CEILING,
    ELIDE_STRING_BYTES, POSTFIX_KEEP, PREFIX_KEEP, SCAN_THRESHOLD,
};
pub use crate::engine::message::{InboxPeer, Message, NoteKind, QueueOpKind};
pub use crate::engine::path::relativize;
pub use crate::engine::reader::{bounded_lines, ElisionCounts, LineSource, TornTail};
pub use crate::engine::replay::{CreatedBy, FileCall, Shaping};
// The frozen whole-file reference vocabulary the adapter crates' equivalence gates
// drive. `#[doc(hidden)]` rather than cfg(test): a cfg(test) item is invisible to a
// DOWNSTREAM crate's tests, and these must cross the engine/agents boundary (#87).
/// What an adapter dropped because it did not KNOW about it (#264) — the one channel every
/// family reports through, so a third-party adapter inherits it with the rest of the seam.
// What an adapter declares for the field fill-rate check (#363).
pub use crate::coverage::CoverageField;
#[doc(hidden)]
pub use crate::engine::build_sub_agents;
#[doc(hidden)]
pub use crate::engine::replay::{
    parse_path_timed_for, replay, stamp_user_turns, QueueItem, Replayer,
};
// #s500: the one rule for which retry note withdraws a reply, shared by both parse paths.
pub use crate::engine::replay::{withdrawable, withdrawn_run};
// #s594: what a call refused before it ran shows, shared by both parse paths (and #s600's
// blocked call, #s949's stopped one).
pub use crate::engine::replay::{decline, mark_blocked, mark_stopped};
// #s993: a call's time from its record's timestamp to its result's, shared by both parse paths.
pub use crate::engine::replay::call_duration;
// #s1107: a call's wait from its call record to its `call-started`, shared by both parse paths.
pub use crate::engine::replay::record_wait;
// #s1398: a call a hook allowed at its permission prompt, shared by both parse paths.
pub use crate::engine::replay::mark_allowed_by_hook;
// #s383: a transcript's bytes whatever form its store keeps them in — Codex compresses a
// rollout untouched for seven days to `.jsonl.zst` — so a family lists, names and reads one
// as the JSONL it stands for.
pub use crate::engine::taskq::{queue_tasks, taskq_create_ops, taskq_ops, TASKQ_SENTINEL};
pub use crate::engine::tasks::{task_from_json, TaskList, TaskOp, Todo};
pub use crate::engine::time::epoch_secs;
#[doc(hidden)]
pub use crate::metrics::human_tokens;
pub use crate::metrics::{
    credits_cost, estimate_cost, long_prompt_over, parse_reader_with, parse_ts, prices_fast,
    stated_cost, total_cost, AgentAccount, AnswerClock, AnswerLine, AnswerTiming, LongPrompt,
    Metrics, MetricsTotals, RateLimitWindow, RateLimits, ReportedCost, RequestPricing, RuntimeInfo,
    ServiceTier, TimeSpan, TokenCounts, UsInference, UsageKind,
};
#[doc(hidden)]
pub use crate::model::attach_skill_body;
pub use crate::model::*;
pub use crate::source;
// What a client says it waits on, outside its transcript (#s76).
pub use crate::state::ClientWait;
// `watch_keys` too (#361): an adapter's tests turn the per-record key census on, as the sweep does.
pub use crate::unknown::{
    note as note_unknown, snapshot as unknown_shapes, watch_keys as unknown_watch_keys,
    watching_keys as unknown_watching_keys, Where as UnknownAt,
};
pub use crate::Agent;
