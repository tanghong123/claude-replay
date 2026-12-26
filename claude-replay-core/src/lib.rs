//! **claude-replay-core** — the FACADE: the agent-free machinery
//! (`claude-replay-engine`) wired to the built-in adapters (`claude-replay-agents`),
//! presenting the same API this crate always had (#87 step 3). Consumers keep
//! importing from here; a third party composing its own agent set builds on the
//! engine crate directly and brings its own registry.
//!
//! What lives HERE (everything that consults the wired registry): the
//! [`adapter()`](adapter())/[`adapters`] lookup, registry-driven [`discover`]y
//! (`detect_agent`/`resolve_any`/`candidates_all`), the [`Transcript`] source handle,
//! and the `parse_session*` dispatchers. Everything else re-exports from the engine.
//!
//! No TUI / HTML / CLI dependencies — the crate boundary still enforces
//! "core is presentation-agnostic". It also answers which sessions a live process runs now
//! ([`session_processes`], #s889), through bounded probes the monitor's scan shares ([`probe`]).

mod adapter;
pub mod block_json; // #34: the structured block stream (`--dump --json`)
#[cfg(unix)]
pub mod claude_registry; // a Claude process's own record of its session (moved from the monitor, #s889)
pub mod discover;
pub mod liveness; // transcript-tree liveness signals (moved from jdi, #98 §10)
pub mod probe; // bounded probes of this computer's processes (moved from the monitor, #s889)
mod session_entry;
#[cfg(unix)]
pub mod session_processes; // which sessions a live process runs now (#s889)
pub mod taskq_journal; // the taskq journals, read for the records a transcript lost (#s1051)
pub mod transcript; // the canonical `Transcript` source handle (parse/follow/attachment)

pub use adapter::{
    adapter, adapters, expand_spawn_rosters, metrics_fold, BackgroundWork, Continuation,
    CursorReject, FoldStart, LinePreprocessor, MetricsAccumulator, MetricsCursor, MetricsEvent,
    MetricsFold, PreprocessedLine, SessionWriter, SniffClaim, SpawnRoster, StatusLineHook,
    TranscriptAdapter,
};
pub use claude_replay_agents::{
    claude_discover, claude_inbox, claude_notice, claude_relay, codex_discover, qoderwork_discover,
};
pub use claude_replay_engine::{
    coverage, diff, engine, fold, follow, metrics, model, seam, source, state, summary, unknown,
};
pub use session_entry::{
    parse_session, parse_session_as, parse_session_enriched, parse_session_enriched_as,
};

// ── Public API ────────────────────────────────────────────────────────────────────────
// The intended surface for a library consumer. [`parse_session`] is THE entry point: it
// returns a [`Session`] (blocks + index + metrics + cwd) for a transcript path. For a live
// tail, [`FollowParser`] folds only appended bytes each poll. Everything a `Session` exposes
// is re-exported here so a consumer never has to reach through module paths.
pub use claude_replay_engine::{
    Agent, AgentId, AgentStatus, Attachment, AttachmentContent, AttachmentEntry, Block,
    BlockAccess, BlockStore, ChildMeta, FollowParser, Hunk, InMemoryStore, LoadedAttachment,
    Metrics, Session, SessionAccumulator, SessionIndex, SessionMeta, SubAgent, SubAgentMeta,
    ToolCount, ToolEntry, TurnEntry,
};
pub use transcript::Transcript;
