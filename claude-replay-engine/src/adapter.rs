//! **The per-agent contract** — the one trait an agent implements (#87 step 3).
//!
//! Everything that varies by agent lives behind [`TranscriptAdapter`]: the Layer-1
//! tokenizer + its `Shaping` hooks, the metrics accumulator, transcript detection, and
//! discovery. This crate is agent-FREE: the implementations live in
//! `claude-replay-agents` (built on [`crate::seam`]), and the registry that wires them
//! to the machinery lives in the facade crate (`claude-replay-core`). Adding an agent is
//! one `impl TranscriptAdapter` + one registry row there — no `match agent` anywhere.
//! (This mirrors `jdi::agent::adapter` on the supervisor side.)

use crate::discover::Candidate;
use crate::engine::elide::Elision;
use crate::engine::message::Message;
use crate::engine::replay::Shaping;
use crate::metrics::Metrics;
use crate::model::{Attachment, Block};
use crate::Agent;
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};

/// What an agent-specific transcript preprocessor decided about one raw line.
///
/// Most agents pass every line through unchanged. Formats that physically embed another
/// transcript (for example a Codex child rollout's fork snapshot) can suppress those records,
/// or replace a transport-only record with canonical messages before the ordinary decoder sees
/// it. The same decision gates metrics, keeping content and usage on one session boundary.
#[derive(Debug)]
#[non_exhaustive]
pub enum PreprocessedLine {
    /// Run the adapter's ordinary [`TranscriptAdapter::decode_line`] and fold metrics.
    Include,
    /// The record belongs to embedded/bootstrap data, not this session.
    Ignore,
    /// Use these already-normalized messages instead of the ordinary decoder, while still
    /// folding this line's timestamp/usage into metrics.
    Messages(Vec<Message>),
}

/// Per-session raw-line state owned by the shared accumulator.
pub trait LinePreprocessor: Send {
    /// Classify or normalize one complete raw transcript line before decoding and metrics folding.
    fn process(&mut self, line: &str) -> PreprocessedLine;

    /// This preprocessor's fold state as an **opaque, serializable** value (#14) — whatever
    /// `process` reads that was learned from earlier lines. A stateless preprocessor returns
    /// `Null`, the default. Consumers store it inside a
    /// [`MetricsCursor`](crate::metrics_fold::MetricsCursor) and hand it back through
    /// [`restore`](Self::restore); they never interpret it.
    fn state(&self) -> Value {
        Value::Null
    }

    /// Restore what [`state`](Self::state) captured. A value this implementation does not
    /// recognize (foreign, stale format, `Null`) must be ignored — a cursor is a cache, and an
    /// unreadable cache is a cold start, never an error.
    fn restore(&mut self, _state: &Value) {}
}

struct PassThrough;

impl LinePreprocessor for PassThrough {
    fn process(&mut self, _line: &str) -> PreprocessedLine {
        PreprocessedLine::Include
    }
}

/// A per-agent token/cost accumulator, folded one transcript line at a time. Object-safe
/// (`Box<dyn>`) so the live follower can hold one without knowing the agent; `Send` so the
/// follower can move between threads (the HTML live server tails on a background thread).
pub trait MetricsAccumulator: Send {
    /// Fold one raw transcript line's usage into the running total.
    ///
    /// This is also the seam for **agent-specific** metrics the shared [`Metrics`] shouldn't
    /// grow a typed field for: an accumulator folds such a counter into the accumulating
    /// [`Metrics::extra`] bag here (each impl has a `bump(key, n)` helper), and `finish` emits
    /// it. Codex uses the bag for skipped-record diagnostics.
    fn push(&mut self, v: &Value);
    /// One raw JSONL record could not be parsed. Default no-op for adapters that deliberately
    /// expose no schema diagnostics; adapters with an observability counter record it here.
    fn malformed_line(&mut self) {}
    /// Billing context for the most recent push, only when its token delta is one request.
    /// The adapter must clear it on every push; consumers must not reuse a previous request.
    fn request_pricing(&self) -> Option<crate::metrics::RequestPricing> {
        None
    }

    /// The STABLE identity of the usage unit the most recent push belonged to: one API call,
    /// or one reading of an agent's running counter. The same unit carries the same id in any
    /// copy or rewrite of the transcript, and two units of one transcript never share one — so
    /// a consumer that reads a transcript more than once (a rewrite epoch, a copied or diverged
    /// file) can merge the readings by id. HOW depends on what the id names, which
    /// [`usage_kind`](Self::usage_kind) declares: an API call merges exactly (within one reading
    /// sum each id's deltas — one call may be credited over several lines — then across readings
    /// take each id's per-field maximum, since the same call seen twice is one call; a per-bucket
    /// maximum instead undercounts a bucket holding both a rewrite's retained calls and new ones),
    /// while a counter reading's delta can change when a rewrite drops the readings before it,
    /// so there only a per-bucket maximum is safe. See [`UsageKind`](crate::metrics::UsageKind).
    ///
    /// `None` when the push credited no usage, or the format names no unit. Valid only after a
    /// push: the adapter clears it on every push (as [`request_pricing`](Self::request_pricing)),
    /// and a line that could not be parsed is not a push. Never part of [`state`](Self::state).
    fn usage_id(&self) -> Option<String> {
        None
    }

    /// What kind of unit [`usage_id`](Self::usage_id) names (#316) — constant for an adapter, so a
    /// consumer merging readings of one transcript never infers it from an agent's name. `None`,
    /// the default, is unknown: a consumer treats it as a counter reading, the merge that is safe
    /// for either kind.
    fn usage_kind(&self) -> Option<crate::metrics::UsageKind> {
        None
    }

    /// Credits the most recent push added to `extra["credits_micro"]`, as
    /// `(resolved_model, micro_credits)` — for credit-billed agents (Qoder / QoderWork) whose
    /// cost comes from per-call `credits` rather than token counts, including turns with zero or
    /// omitted token counts and compactions' `compactUsage`.
    ///
    /// Single-model-per-push rule: if a single record carries credits in more than one usage
    /// block, their micro-credits accumulate under the first attributed model so
    /// `push_credits().1` always equals `Δextra["credits_micro"]` for that push.
    ///
    /// `resolved_model` is the model name the fold attributed the call to (`""` when no model
    /// was named):
    /// - on an assistant line it is `named_model(recorded.unwrap_or(&self.model))`, keeping
    ///   `<synthetic>` verbatim if recorded; an assistant line omitting `message.model` after a
    ///   `<synthetic>` record likewise inherits `<synthetic>` via `self.model` (matching token
    ///   attribution);
    /// - on a compaction (`compactUsage`), model resolution uses `last_real_model`, else
    ///   `runtime.model` filtered by `names_a_model` (excluding `""` and `<synthetic>`), else
    ///   `""`.
    ///
    /// `None` when the push credited no micro-credits (non-billable, zero, sub-micro rounding to
    /// 0, or a non-credit agent). Valid only after a push: the adapter clears it on every push
    /// (as [`usage_id`](Self::usage_id) and [`request_pricing`](Self::request_pricing)), and a
    /// line that could not be parsed is not a push. Transient — never part of
    /// [`state`](Self::state).
    fn push_credits(&self) -> Option<(&str, u64)> {
        None
    }

    /// The answer the most recent push ENDED (#s341): one request to a model, timed — see
    /// [`AnswerTiming`](crate::metrics::AnswerTiming). An agent that writes an answer over several
    /// lines ends it at the first line of the next answer, so the session's last answer is still
    /// [`open_answer`](Self::open_answer) when the reading stops. `None` for an adapter that times
    /// nothing. Valid only after a push and cleared on every push, as
    /// [`usage_id`](Self::usage_id); what it depends on is part of [`state`](Self::state), so a
    /// resumed fold ends answers as a whole-file fold does.
    fn answer(&self) -> Option<crate::metrics::AnswerTiming> {
        None
    }

    /// The answer whose lines may still be arriving, as far as it has been read (#s341). A
    /// consumer that stops reading (the end of the file, a byte budget) and wants it now takes it
    /// from here; the same answer comes back from [`answer`](Self::answer) once it ends, with the
    /// same id and a `last` at least as late.
    fn open_answer(&self) -> Option<crate::metrics::AnswerTiming> {
        None
    }

    /// Fold a machinery-side counter into the accumulating [`Metrics::extra`] bag (#193:
    /// the elision gauges — `elided_lines` / `elided_bytes` / `skipped_lines` — banked by
    /// the read layer, which owns the counts the accumulator cannot see). Default no-op so
    /// an adapter without a bag simply drops them.
    fn bump_extra(&mut self, _key: &str, _n: u64) {}
    /// The metrics so far, without consuming the accumulator (for a live snapshot).
    fn finish(&self) -> Metrics;

    /// This accumulator's fold state as an **opaque, serializable** value (#14). The default
    /// captures exactly what [`reseed`](Self::reseed) can restore — the shared totals — which is
    /// the fidelity the durable cache already trusts for a resume. An adapter whose `push` reads
    /// **private** fold state must override BOTH this and [`restore`](Self::restore) to carry it:
    /// Codex banks cumulative usage against `last_total`/`model`, and a resume that lost those
    /// double-counted the first usage record after the checkpoint.
    fn state(&self) -> Value {
        serde_json::to_value(self.totals()).unwrap_or(Value::Null)
    }

    /// Restore what [`state`](Self::state) captured. Unrecognized input must be ignored — a
    /// cursor is a cache, and an unreadable one is a cold start, never an error.
    fn restore(&mut self, state: &Value) {
        if let Ok((tokens, extra, span)) =
            serde_json::from_value::<crate::metrics::MetricsTotals>(state.clone())
        {
            self.reseed(tokens, extra, span);
        }
    }

    /// Running totals as of the last [`push`](Self::push) — per model, plus the agent-specific
    /// counter bag and the observed span (#96 §7).
    ///
    /// The builder captures these at a turn-opening line and persists **differences**; the
    /// adapter converts whatever its agent reports (Claude per-message increments, Codex running
    /// totals) into these totals, so agent specificity ends at the decoder as it does everywhere
    /// else. Defaulted, because an accumulator that reports nothing resumes correctly from
    /// nothing.
    fn totals(&self) -> crate::metrics::MetricsTotals {
        Default::default()
    }

    /// Re-seed a resumed accumulator from folded totals and the observed span (#96 §7).
    fn reseed(
        &mut self,
        _tokens: std::collections::BTreeMap<String, crate::metrics::TokenCounts>,
        _extra: std::collections::BTreeMap<String, u64>,
        _span: Option<(crate::model::EpochSeconds, crate::model::EpochSeconds)>,
    ) {
    }
}

/// A spawn's identity, recorded BESIDE the transcript rather than in it.
///
/// An agent that names a child only when the child FINISHES leaves every running spawn
/// anonymous: no id, so nothing for a viewer to link to — precisely when watching the child
/// is most useful. Where the id is nonetheless on disk from the start (QoderWork writes it to
/// a sidecar next to the session), the adapter surfaces it here and the machinery adopts it.
///
/// The adopted id must be the one the eventual result will carry, so a child keeps ONE
/// identity for its whole life and the link never churns from under a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnLink {
    /// The parent's `tool_use` id — in-band from the spawn's first line, so it is the join key.
    pub tool_use_id: String,
    /// The child's agent id.
    pub agent_id: String,
}

/// Adopt `links` into `blocks`, and report whether anything changed.
///
/// Only ANONYMOUS spawns are touched, and only their `agent_id`: an id already folded from the
/// transcript is the source's own word and always wins, so adoption can never contradict it.
/// Identity is ALL this fills in — a spawn renders exactly as it did, now with a child behind
/// it. Adopting the sidecar's agent TYPE as well would read better while a child ran and then
/// flip back the moment its result folded, which is worse than a plain label.
pub fn apply_spawn_links(blocks: &mut [Block], links: &[SpawnLink]) -> bool {
    if links.is_empty() {
        return false;
    }
    let mut changed = false;
    for b in blocks.iter_mut() {
        let Block::SubAgent(sa) = b else { continue };
        if !sa.agent_id.is_empty() {
            continue;
        }
        let Some(link) = links.iter().find(|l| l.tool_use_id == sa.tool_use_id) else {
            continue;
        };
        sa.agent_id.clone_from(&link.agent_id);
        changed = true;
    }
    changed
}

/// Is any spawn in `blocks` still anonymous? The gate on asking an adapter for
/// [`SpawnLink`]s at all — nothing to adopt means nothing to read.
pub fn has_anonymous_spawn(blocks: &[Block]) -> bool {
    blocks
        .iter()
        .any(|b| matches!(b, Block::SubAgent(sa) if sa.agent_id.is_empty()))
}

/// The batch half of spawn adoption: ask `adapter` for the session's [`SpawnLink`]s only if
/// some spawn is anonymous, then apply them. The live half caches the links across polls
/// instead (see `FollowParser`), so this stays a single read per parse.
pub fn adopt_spawn_ids(adapter: &dyn TranscriptAdapter, path: &Path, blocks: &mut [Block]) -> bool {
    has_anonymous_spawn(blocks) && apply_spawn_links(blocks, &adapter.spawn_links(path))
}

/// The agents ONE tool call spawned, when the call names none of them (#38).
///
/// [`SpawnLink`] is the 1:1 case: a spawn block exists and only wants its id. A **workflow** is
/// 1:N — a single call launches a fleet whose roster lives out of band and GROWS while the run
/// does. There is nothing to adopt an id into, so the machinery inserts the members instead:
/// ordinary [`Block::SubAgent`]s, indistinguishable downstream from any other spawn, which is
/// what makes the whole existing apparatus (the maintained header, child links, drill-down,
/// cost rollup) work for them without knowing what a workflow is.
///
/// `run` is the key the launching block carries in its own recorded output — for Claude the
/// run's transcript directory, which its result prints verbatim. Keying on something the block
/// already says is what lets the roster be read by directory, once per poll, and matched back
/// to its call without a second in-band field.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnRoster {
    /// The run this roster belongs to — see [`TranscriptAdapter::spawn_run`].
    pub run: String,
    /// Its member agents, in launch order.
    pub members: Vec<crate::model::SubAgent>,
}

/// The files a session's background work writes to (#s1269): paths alone, whatever is in them. What
/// [`TranscriptAdapter::background_work`] answers, for a reader that asks whether a session waiting
/// on that work ([`TranscriptAdapter::tool_waits_on_background`]) still moves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackgroundWork {
    /// Its helpers' transcripts, whose dated records say when each last did something.
    pub transcripts: Vec<std::path::PathBuf>,
    /// What its background commands print into. Undated, so only their growth says something.
    pub outputs: Vec<std::path::PathBuf>,
}

/// Which client wrote a session into a store that more than one writes into (#s1282): what
/// [`TranscriptAdapter::written_by`] answers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionWriter {
    /// The agent's [desktop app](TranscriptAdapter::desktop_app).
    DesktopApp,
    /// The agent's CLI, which has a process of its own for each session.
    Cli,
    /// The transcript doesn't say.
    #[default]
    NotSaid,
}

/// Insert each roster's members after the block that launched it.
///
/// The launching block stays: a workflow call is a real tool call and reads as one. Its members
/// follow it, so the stream reads top-down as "this fleet was launched, and here it is".
///
/// Members already present are NOT duplicated — the pass is idempotent, because the open window
/// is re-finalized on every read and a growing roster must converge rather than accumulate.
pub fn expand_spawn_rosters(
    adapter: &dyn TranscriptAdapter,
    blocks: Vec<Block>,
    rosters: &[SpawnRoster],
) -> Vec<Block> {
    if rosters.is_empty() {
        return blocks;
    }
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        let roster = adapter
            .spawn_run(&b)
            .and_then(|run| rosters.iter().find(|r| r.run == run));
        out.push(b);
        let Some(roster) = roster else { continue };
        for m in &roster.members {
            if !out
                .iter()
                .any(|b| matches!(b, Block::SubAgent(sa) if sa.agent_id == m.agent_id))
            {
                out.push(Block::SubAgent(m.clone()));
            }
        }
    }
    out
}

/// The single agent-specific interface. A new agent implements this once; the engine calls
/// it via the facade's `adapter()`. The three per-agent hooks (`sniff`/`decode_line`/`metrics_acc` + the
/// `shaping` const) drive the shared [`SessionAccumulator`](crate::engine::builder::SessionAccumulator),
/// which both the whole-file batch parse and the live follower feed, so batch and live share
/// one seam. Discovery (`candidates_scoped`/`resolve_id`) and the optional
/// `enrich`/`subagent_source`/`subagent_sources` round it out.
/// An adapter's claim strength on a sniffed transcript head (#59). Ordering matters
/// to the facade's `detect_agent`: `Owns` beats `CanParse` beats `No`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SniffClaim {
    /// A distinctive marker proves the transcript belongs to this agent.
    Owns,
    /// The format is compatible (parseable), but nothing proves ownership.
    CanParse,
    /// Not this agent's format.
    No,
}

/// Where an agent registers a status-line command (#375), for an agent whose status line is
/// handed its usage limits ([`TranscriptAdapter::status_line_limits`]). The consumer does the
/// JSON edit itself; this says where, and what the entry looks like.
#[derive(Debug, Clone)]
pub struct StatusLineHook {
    /// The settings file (JSON) that holds the entry. It may not exist yet.
    pub settings: PathBuf,
    /// The entry's JSON pointer within that file, e.g. `/statusLine`.
    pub pointer: &'static str,
    /// The entry's value for a command line.
    pub entry: fn(command: &str) -> Value,
}

/// A session the client CONTINUED in another one (#s294): the conversation goes on under the
/// new id, and the old transcript is finished. Read from the old transcript's tail by
/// [`TranscriptAdapter::continued_in`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Continuation {
    /// The session the conversation continues in.
    pub session: String,
    /// When the client recorded the move, in epoch seconds. A process started after it cannot
    /// be the one that moved, which is how a consumer tells the two apart.
    pub at: u64,
}

pub trait TranscriptAdapter: Sync {
    /// Which agent this adapter handles.
    fn agent(&self) -> Agent;

    /// How strongly this adapter claims a transcript whose head parses to `head`
    /// (#59). [`SniffClaim::Owns`] means a DISTINCTIVE marker proves the transcript
    /// is this agent's (Codex's `session_meta`, QoderWork's `runtime-config`);
    /// [`SniffClaim::CanParse`] means only "the format is compatible" (Claude's
    /// adapter can parse any Claude-format lines, including derived agents').
    /// `detect_agent` picks an OWNER over a mere parser, so a new Claude-format
    /// agent never needs a carve-out in Claude's sniff to be detected correctly.
    fn sniff(&self, head: &Value) -> SniffClaim;

    /// Project directory from store metadata held outside the transcript. An adapter that has one
    /// says so in [`folder_beside_transcript`](Self::folder_beside_transcript) too.
    fn project_dir(&self, _path: &Path) -> Option<PathBuf> {
        None
    }

    /// Whether this agent keeps a session's folder beside the transcript, never in it: true for an
    /// adapter with a [`project_dir`](Self::project_dir) of its own. It asks nothing of a file, so
    /// it also answers for a session whose transcript is gone, or on another machine (#s1241).
    fn folder_beside_transcript(&self) -> bool {
        false
    }

    /// Whether a transcript can replace or delete earlier records. The live follower verifies
    /// the folded prefix; standalone metrics folds always start at the beginning.
    fn rewrites_transcript(&self) -> bool {
        false
    }

    /// Session identity encoded in an agent's transcript path, if its stem is not the identity.
    fn session_id_from_path<'p>(&self, _path: &'p Path) -> Option<&'p str> {
        None
    }

    /// Top-level timestamp field shared by the agent's transcript records.
    fn timestamp_field(&self) -> &'static str {
        "timestamp"
    }

    // ── whole-file parse ──
    /// Load sub-agent child transcripts into their `SubAgent.blocks`. Default no-op for
    /// adapters whose source has no resolvable sub-agent tree. Backs the facade's
    /// `parse_session_enriched`.
    fn enrich(&self, _path: &Path, _blocks: &mut [Block]) {}
    /// Out-of-band spawn identity for the session at `path` — see [`SpawnLink`]. The default
    /// is none, and it reads nothing: an agent that names its children in-band (Claude,
    /// Codex) has already given the fold every id it needs.
    fn spawn_links(&self, _path: &Path) -> Vec<SpawnLink> {
        Vec::new()
    }
    /// Does `b` launch a fleet of agents this transcript does not name, and under what key?
    /// See [`SpawnRoster`]. The default is "no agent does" — this costs a discriminant check.
    fn spawn_run(&self, _b: &Block) -> Option<String> {
        None
    }
    /// The rosters for every run launched from the session at `path` — see [`SpawnRoster`].
    /// Read by directory, so it needs no prior knowledge of which runs the blocks mention, which
    /// is what keeps it a once-per-poll read rather than a per-block one. Default: none, no I/O.
    fn spawn_rosters(&self, _path: &Path) -> Vec<SpawnRoster> {
        Vec::new()
    }
    /// What the client says the live session at `path` is waiting on, from a status it keeps
    /// OUTSIDE the transcript (#s76) — see [`crate::state::ClientWait`]. Asked only for a session
    /// with a live process. Default: nothing, no I/O.
    fn client_wait(&self, _path: &Path) -> Option<crate::state::ClientWait> {
        None
    }
    /// The files the background work of the session at `path` writes to (#s1269) — see
    /// [`BackgroundWork`]. Asked on every tick of a list while the session waits on that work, or has
    /// a call open and a process that can't be known (#s1282), so it lists folders and opens no file.
    /// Default: nothing, no I/O.
    fn background_work(&self, _path: &Path) -> BackgroundWork {
        BackgroundWork::default()
    }
    /// The session the conversation at `path` was moved to, when the transcript ENDS by saying
    /// so (#s294) — see [`Continuation`]. A conversation record after the move means the old
    /// session was taken up again, and the answer is `None`. Default: nothing, no I/O.
    fn continued_in(&self, _path: &Path) -> Option<Continuation> {
        None
    }
    /// Metrics only, from a reader. A provided method: fold every line through a fresh
    /// [`MetricsAccumulator`] — identical for every agent, so no adapter overrides it.
    fn parse_reader(&self, reader: &mut dyn io::BufRead) -> Metrics {
        let mut acc = self.metrics_acc();
        let mut preprocessor = self.line_preprocessor();
        // #193: the one bounded line source, aggressive elision — provably metric-neutral
        // (every metric-bearing field is a small scalar, far under the threshold). `Yield`
        // because a torn final line that PARSES is a complete record awaiting its newline
        // and has always been counted; one that does not parse is a write in progress —
        // excused below, not schema drift.
        let mut src = crate::engine::LineSource::new(
            reader,
            0,
            crate::engine::TornTail::Yield,
            Elision::Aggressive,
        );
        loop {
            let body = match src.next() {
                Ok(Some((_, body))) => body,
                Ok(None) => break,
                Err(_) => {
                    acc.malformed_line();
                    break;
                }
            };
            let parsed = if matches!(preprocessor.process(body), PreprocessedLine::Ignore) {
                continue;
            } else {
                serde_json::from_str::<Value>(body)
            };
            match parsed {
                Ok(v) => acc.push(&v),
                Err(_) if !src.last_was_torn() => acc.malformed_line(),
                Err(_) => {}
            }
        }
        let c = src.elided;
        for (key, n) in [
            ("elided_lines", c.elided_lines),
            ("elided_bytes", c.elided_bytes),
            ("skipped_lines", c.skipped_lines),
        ] {
            if n > 0 {
                acc.bump_extra(key, n);
            }
        }
        acc.finish()
    }

    // ── incremental-follower primitives ──
    /// This agent's L2 shaping hooks (`&'static`, a per-agent const).
    fn shaping(&self) -> &'static Shaping;

    /// Which values the BLOCK fold may elide (#193, design α-lite): the agent's
    /// attachment-body nodes, named by key suffix — values the fold already defers and
    /// never renders, so `fold(elide(line)) ≡ fold(line)` holds. The default elides
    /// nothing: an adapter that has not audited its nodes stays correct (bounded by the
    /// ceiling alone). The metrics folds do NOT consult this — they use the aggressive
    /// size rule, provably metric-neutral.
    fn elision(&self) -> Elision {
        Elision::None
    }
    /// Decode one raw line into 0+ canonical messages (`cwd` threads across lines).
    fn decode_line(&self, line: &str, cwd: &mut String, out: &mut Vec<Message>);

    /// The fields this adapter's rendering and cost DEPEND on (#363), for `--field-coverage`: a
    /// short declared list, not every key a record has. Empty: nothing declared.
    fn coverage_fields(&self) -> &'static [crate::coverage::CoverageField] {
        &[]
    }

    /// A model id this agent records that no price catalog can know, by design (#s671): a routing
    /// key its service resolves to a model it never names, or an alias whose target moves that the
    /// agent bills in its own credits (#s1095). `--unknown` does not report it as unpriced; the
    /// session's cost still reads as unpriced, or as a lower bound. Default: none.
    fn deliberately_unpriced(&self, _model: &str) -> bool {
        false
    }

    /// Which comparison LINE this transcript's records belong to, for `--field-coverage` (#s855).
    /// `None` is the default and means one line, so every adapter that does not answer behaves
    /// exactly as it did before.
    ///
    /// `--field-coverage` flags a field whose newest version carries it clearly less often than
    /// the best version before it, which reads a version as one client's past. That holds while
    /// one agent means one client, and stops holding for a family that pools ENGINES: Qwenwork
    /// picks an engine per chat, so a chat on its bundled opencode engine is mirrored by this
    /// crate under the ENGINE's version while a native chat carries the CLIENT's, two version
    /// lines of one agent with very different field rates. Compared across lines, each reads as
    /// the other's past and the flag fires with nothing changed in either client.
    ///
    /// An adapter answers per TRANSCRIPT, because a whole file belongs to one engine and because
    /// provenance is what actually knows: the mirror writes no marker of its own (it writes the
    /// family's ordinary shapes precisely so every reader takes a mirror as any other transcript),
    /// so the alternative was guessing from the SHAPE of a version string. A line is only ever
    /// judged against its own past; the name is the adapter's to choose and is not reported.
    ///
    /// An adapter that pools engines WITHOUT naming them keeps the default, and keeps the defect
    /// this answers: the report cannot tell lines apart that the adapter does not distinguish.
    fn coverage_line(&self, _path: &Path) -> Option<String> {
        None
    }

    /// The client version a record says it was written by, for `--field-coverage`. The scan keeps
    /// the last one a file stated, so an agent that writes it once (in a session head) answers
    /// only there.
    fn record_version(&self, v: &serde_json::Value) -> Option<String> {
        v.get("version")
            .and_then(|x| x.as_str())
            .map(str::to_string)
    }
    /// A fresh per-session raw-line preprocessor. The default is a stateless pass-through;
    /// adapters only override this when their physical transcript contains records outside the
    /// logical session or transport records that need session context to decode.
    fn line_preprocessor(&self) -> Box<dyn LinePreprocessor> {
        Box::new(PassThrough)
    }
    /// Whether a tool of this `name` blocks on a **human** answer rather than on the agent
    /// doing work (#21) — Claude Code's `AskUserQuestion`/`ExitPlanMode` class. The
    /// distinction belongs to the adapter because the tool vocabulary does: a consumer
    /// computing "how long was the agent actually working" treats a gap ended by such a
    /// tool's result as user latency, not agent work, and hardcoding the names downstream
    /// makes an agent-agnostic consumer quietly agent-specific. Default `false`; adapters
    /// opt in as they gain equivalents.
    fn tool_is_interactive(&self, _name: &str) -> bool {
        false
    }
    /// The question a call of this tool puts to the person (#s1231): its first question's text, so a
    /// row that waits on an answer can say to what. `None` for a call that asks none, and for an
    /// agent whose question call hasn't been read: the row then says only that it waits.
    fn tool_question(&self, _name: &str, _input: &Value) -> Option<String> {
        None
    }
    /// Whether a tool of this `name` only waits for the session's OWN background work to
    /// report (#s1222): Claude Code's `Yield`. Nobody has to act on such a call, and it starts
    /// no process of its own, so while it is open the session is busy however quiet it is
    /// ([`derive_state`](crate::state::derive_state)). Default `false`, the #21 mold: the
    /// vocabulary belongs to the adapter, never to a name list downstream.
    fn tool_waits_on_background(&self, _name: &str) -> bool {
        false
    }
    /// Whether a [`Message::ToolUse`] of this `name`, as
    /// [`decode_line`](Self::decode_line) and the [`line_preprocessor`](Self::line_preprocessor)
    /// emit it, is an ACTION the agent took — something a consumer counting tool calls should
    /// count. An adapter may carry private plumbing through the ordinary ToolUse/ToolResult
    /// join that its own block pass folds into a neighbouring action and never shows (Codex's
    /// exploration-detail carrier: one per command, beside the read/search/list actions that
    /// ARE the calls). The per-line stream is the consumer's view, so without this a
    /// collector counts the carrier as a call — +1 per explored command. Default `true`, the
    /// #21 mold: the vocabulary belongs to the adapter, never to a name list downstream.
    fn tool_is_call(&self, _name: &str) -> bool {
        true
    }
    /// Whether this raw transcript line says the assistant's TURN is over (#194) —
    /// `Some(true)` for an end-of-turn marker (Claude's `stop_reason: end_turn`, Codex's
    /// `task_complete`), `Some(false)` for a line that proves the turn is still open (a
    /// user/tool-result record feeding back, a mid-stream assistant chunk), `None` when
    /// the line says nothing either way. [`tail_pulse`](crate::state::tail_pulse) walks
    /// the tail backwards and takes the first opinion. Default `None`: an adapter
    /// without the vocabulary degrades the idle/busy split to the growth and in-flight
    /// signals, never to a wrong answer.
    fn turn_ended(&self, _raw_line: &str) -> Option<bool> {
        None
    }
    /// Whether this raw transcript line is the person STOPPING the turn (#s1282): the line the
    /// client writes when they interrupt the agent. Asked of a line [`turn_ended`](Self::turn_ended)
    /// has an opinion on. It ends the turn of a session whose process can't be known
    /// ([`SessionProcess::Unknown`](crate::state::SessionProcess::Unknown)), and says nothing about
    /// any other. Default: no line is.
    fn turn_stopped(&self, _raw_line: &str) -> bool {
        false
    }
    /// The desktop app that runs sessions of this agent in processes they all share (#s1282): how the
    /// path of its program ends. While it runs, no process can be matched to a session it wrote
    /// ([`written_by`](Self::written_by)). Default: none.
    fn desktop_app(&self) -> Option<&'static str> {
        None
    }
    /// Which client wrote the session at `path` (#s1282), when this agent's
    /// [`desktop_app`](Self::desktop_app) and a client with a process for each session write into the
    /// same store. Asked only while that app runs, or another process of this agent is in the
    /// session's folder (#s1296). Default: not said, no I/O.
    fn written_by(&self, _path: &Path) -> SessionWriter {
        SessionWriter::NotSaid
    }
    /// Whether the open-call scan reads this agent's calls whatever form their ids have (#s1282):
    /// they are in Claude's format, but the id is the model provider's. Default: no, and a call in that
    /// format is known by Anthropic's `toolu_` alone.
    fn calls_have_any_id(&self) -> bool {
        false
    }
    /// Which of a tail window's raw lines were written BESIDE the conversation (#s68, #s70) —
    /// a command the client ran itself and what it printed, which neither open a turn nor
    /// answer one. One flag per line; [`tail_pulse`](crate::state::tail_pulse) reads past
    /// every flagged line, so the turn is what the lines around them say. Decided over the
    /// WINDOW, not line by line: a command the client ran itself can look exactly like one
    /// that opens a turn, and only what follows it tells them apart. Default: none.
    fn turn_aside(&self, raw_lines: &[&str]) -> Vec<bool> {
        vec![false; raw_lines.len()]
    }
    /// Whether a turn-ending assistant text reads as a QUESTION to the user (#194,
    /// owner-resolved: an adapter hook from day one, in the #21 mold). Only refines
    /// idle's context — never flips busy/wait. The default is the engine's generic
    /// heuristic; agents with distinctive turn-closing formats override.
    fn ends_with_question(&self, final_text: &str) -> bool {
        crate::state::generic_ends_with_question(final_text)
    }
    /// A fresh metrics accumulator for this agent.
    fn metrics_acc(&self) -> Box<dyn MetricsAccumulator>;

    /// Extract the `index`-th content-bearing attachment's bytes from one raw transcript
    /// `line` (the line a [`Deferred`](crate::model::AttachmentContent::Deferred) locator points
    /// at), for the facade's `Transcript::load_attachment`. Default
    /// `None` — an agent whose transcripts embed no attachments never produces a `Deferred`
    /// locator, so this is never called for it.
    fn load_attachment(
        &self,
        _line: &str,
        _index: usize,
    ) -> Option<crate::model::LoadedAttachment> {
        None
    }

    // ── discovery ──
    /// Sessions for `cwd` (or its nearest ancestor with sessions), as picker candidates.
    fn candidates_scoped(&self, cwd: &Path) -> Vec<Candidate>;
    /// Resolve a bare session id to its transcript path in this agent's store.
    fn resolve_id(&self, id: &str) -> Option<PathBuf>;
    /// The source transcript of sub-agent `child_id` spawned under the session at `root`,
    /// if it exists. Default `None` for adapters whose source has no resolvable child
    /// transcript. Backs the presentation layer's descend-into-child and per-child HTML
    /// streams.
    fn subagent_source(&self, _root: &Path, _child_id: &str) -> Option<PathBuf> {
        None
    }
    /// Resolve MANY children's transcript paths in one operation-scoped call — returned in
    /// `ids` order. The default delegates to [`TranscriptAdapter::subagent_source`] once per
    /// child; adapters backed by a relationship store override this to scan that store once.
    /// Path-only, so every batch consumer shares it: the enriched parse's sub-agent meta AND
    /// a presentation layer registering a parent's children (the live server's child
    /// registry) resolve through the same single scan.
    fn subagent_sources(&self, root: &Path, ids: &[&str]) -> Vec<Option<PathBuf>> {
        ids.iter()
            .map(|id| self.subagent_source(root, id))
            .collect()
    }
    /// Is `path` inside this agent's OWN transcript store (#66)? Store provenance
    /// proves ownership even without an in-band marker — a file in
    /// `~/.claude/projects` is Claude's, no sniff needed. Default `false`.
    fn store_contains(&self, _path: &Path) -> bool {
        false
    }
    /// Where the AGENT keeps scratch files for the session at `path` (#283): the drafts, the
    /// background tasks' output and the pasted images its own transcript names. A served page
    /// may render a file under one of these when the render policy allows it, exactly as it
    /// renders one under the session's cwd — containment asks whether a hosted session explains a
    /// path, and a session explains its own scratch — including where the client SAVED what was
    /// pasted into it (#324: Claude's `<home>/uploads/<session id>/`). Default: none.
    fn scratch_dirs(&self, _path: &Path) -> Vec<std::path::PathBuf> {
        Vec::new()
    }
    /// The session whose scratch the working directory `cwd` lies in, if any (#373) — the reverse
    /// of [`scratch_dirs`](Self::scratch_dirs): a session STARTED in another session's scratch (a
    /// git worktree an agent made under its scratchpad, a background job's tmp) was started by
    /// that session, and a session list shows it under that session's project instead of as a
    /// project of its own. An id, which the caller must find among the sessions it knows; `None`
    /// when the directory is nobody's scratch. Default: none.
    fn scratch_owner(&self, _cwd: &Path) -> Option<String> {
        None
    }
    /// Whether the USER handed this attachment to the session (#374): a file they attached to a
    /// prompt, as opposed to one the agent's context merely points at. A page lets the reader
    /// download a handed file wherever it lives, since attaching it is the intent its render
    /// allowlist and containment stand in for. The same kind means different things per agent
    /// (a Codex `Ref` is a file declared with the prompt, a Claude one a compaction's pointer),
    /// which is why the adapter answers. Default: none.
    fn hands_over(&self, _attachment: &Attachment) -> bool {
        false
    }

    /// The usage limits in one STATUS-LINE payload (#375): what an agent hands the command it
    /// runs for its status line, for an agent that reports subscription limits there rather than
    /// in its transcripts. Windows map as Codex's do: the shorter (session) window is `primary`,
    /// the longer (weekly) one `secondary`, each with its length in `window_minutes`. Default
    /// `None`: no status line, or one that carries no limits.
    fn status_line_limits(&self, _payload: &Value) -> Option<crate::metrics::RateLimits> {
        None
    }

    /// The account this agent is signed in as on this machine, read from its own configuration
    /// (#375), so a consumer can say WHOSE limits a reading is. Identity only, never a
    /// credential. Default `None`.
    fn signed_in_account(&self) -> Option<crate::metrics::AgentAccount> {
        None
    }

    /// The account one STATUS-LINE payload names (#s43), for an agent whose payload says who is
    /// signed in and whose configuration does not (Antigravity names the email and plan in every
    /// payload). A consumer recording a payload's limits asks this first and falls back to
    /// [`signed_in_account`](Self::signed_in_account). Identity only, never a credential.
    /// Default `None`.
    fn status_line_account(&self, _payload: &Value) -> Option<crate::metrics::AgentAccount> {
        None
    }

    /// Where this agent takes a status-line command (#375). Default `None`.
    fn status_line_hook(&self) -> Option<StatusLineHook> {
        None
    }

    /// The session this one was FORKED from, if the agent records forks (#142).
    ///
    /// Forking copies the conversation up to the fork point, so a fork's transcript is
    /// largely a replay of its origin's — measured on QoderWork, 82–99% of every fork.
    /// Returning the origin's id lets a consumer group a fork FAMILY instead of showing a
    /// dozen near-identical sessions. Default `None`: an agent without forks says nothing
    /// and every session is its own family.
    ///
    /// Ids only — resolving them to paths is [`resolve_id`](Self::resolve_id)'s job, and
    /// keeping this id-shaped means a consumer can build the whole family map from one pass.
    fn fork_origin(&self, _path: &Path) -> Option<String> {
        None
    }

    /// The session that STARTED this one from its own tools (#s653), if the agent records it:
    /// Claude Code writes it into a session an agent's Bash launched, from the starter's id that
    /// session inherits. Default `None`: an agent that does not record it says nothing.
    ///
    /// The fact only: what a starter means is the consumer's (the monitor files a ONE-SHOT under
    /// its starter, and never an interactive session someone started from an agent's Bash).
    fn launched_by(&self, _path: &Path) -> Option<String> {
        None
    }

    /// The LIVE on-disk task list for the session at `path` (#15). Default `None` —
    /// an agent with no task store (Codex) has none; Claude reads
    /// `~/.claude/tasks/<session-id>/*.json`. Backs `discover::session_tasks`.
    fn load_tasks(&self, _path: &Path) -> Option<crate::engine::tasks::TaskList> {
        None
    }

    /// Every MAIN session transcript in this agent's store, MACHINE-WIDE (#98 R1) — the
    /// monitor's scan surface, deliberately unscoped where
    /// [`candidates_scoped`](Self::candidates_scoped) is cwd-scoped. Sub-agent transcripts
    /// are excluded by the family that knows how they are stored. Defaulted empty: an
    /// adapter without a machine-wide answer simply contributes no rows.
    fn store_transcripts(&self) -> Vec<std::path::PathBuf> {
        Vec::new()
    }

    /// The same enumeration as [`store_transcripts`](Self::store_transcripts), rooted at an
    /// explicit store directory instead of this process's own.
    ///
    /// For consumers that must read an agent store the process was not launched against — a
    /// container or sandbox launcher that bound a separate agent home, and whose transcripts are
    /// otherwise simply invisible. Without this the only way in is to overwrite the environment
    /// variable the adapter reads, which is process-global, `unsafe` in a multithreaded program,
    /// and forces the caller to hard-code a map from agent to variable name — closing a space
    /// this crate deliberately leaves open ([`Agent`] is an interned id, not
    /// an enum).
    ///
    /// What a root may be is the adapter's to say, and so is how its answer may differ from the
    /// default store's. Antigravity takes a `brain` folder, a home holding one, or a folder
    /// holding several homes up to three levels down. It differs in two ways: a root can hold
    /// several copies of one session, and it lists each copy it finds, one id once per home,
    /// where the default store keeps the newest (a caller that counts sessions dedupes by id);
    /// and it follows a link to a home or a `brain` only when that link is the root itself,
    /// where the default store reads a home's linked `brain`.
    ///
    /// `None` means this adapter has no rooted enumeration, which a caller can report as "that
    /// agent does not support extra roots". It deliberately does NOT fall back to the default
    /// store: answering with the process's own transcripts would look like success while quietly
    /// ignoring the root that was asked for.
    fn store_transcripts_in(&self, _root: &std::path::Path) -> Option<Vec<std::path::PathBuf>> {
        None
    }

    /// Every SUB-AGENT transcript in this agent's store, MACHINE-WIDE, with its lineage:
    /// `(path, own session id, parent thread id)`. The scan surface
    /// ([`store_transcripts`](Self::store_transcripts)) deliberately excludes sub-agents
    /// from rows — but their usage is real spend, and a cost consumer that only folds main
    /// transcripts under-reports by whatever the sub-agents burned (measured on one Codex
    /// project: 95% of the total). The parent id is what lets the consumer bank each
    /// sub-agent's cost onto the ROOT session's account, chasing parent ids for nested
    /// spawns. Defaulted empty for an agent with nothing separate to report; Codex reports
    /// its sub-agent rollouts, and Claude-format stores (Claude Code, Qoder, QoderWork and
    /// Qwenwork, #s373) report the `<project>/<sid>/subagents/agent-<id>.jsonl` files a modern
    /// store writes per spawn — a consumer folding only main transcripts missed everything
    /// those burned.
    fn store_subagent_transcripts(&self) -> Vec<(std::path::PathBuf, String, String)> {
        Vec::new()
    }

    /// The same sub-agent enumeration as
    /// [`store_subagent_transcripts`](Self::store_subagent_transcripts), rooted at an explicit
    /// store directory instead of this process's own — the sub-agent complement of
    /// [`store_transcripts_in`](Self::store_transcripts_in). It takes the same roots, and like it
    /// may list one id once per copy found; call it right after `store_transcripts_in` on the
    /// same root, with no other rooted call on that store between them, and the two partition
    /// every transcript there exactly once between them.
    ///
    /// `None` means this adapter has no rooted sub-agent enumeration. As with
    /// [`store_transcripts_in`](Self::store_transcripts_in), this never falls back to the
    /// process's default store.
    fn store_subagent_transcripts_in(
        &self,
        _root: &std::path::Path,
    ) -> Option<Vec<(std::path::PathBuf, String, String)>> {
        None
    }

    /// Whether this agent's sessions are ANCHORED to a workspace — a repo or working
    /// directory that identifies them (#98 §4.2). A monitor groups anchored agents'
    /// sessions by project; a desktop-collaboration agent (QoderWork) whose cwd is noise
    /// groups under the agent itself. Defaulted `true`: coding agents are the common case,
    /// and a new adapter that forgets this gets the harmless grouping, not a junk one.
    fn workspace_anchored(&self) -> bool {
        true
    }

    /// What this agent calls the session at `path` — see [`SessionCard`](crate::discover::SessionCard).
    ///
    /// Same class as [`load_tasks`](Self::load_tasks): it takes a path, it may do I/O, and the
    /// **fold never calls it**. That is not a convention to be careful about but the reason the
    /// hook can exist at all — an agent may keep its titles in its own database rather than the
    /// transcript, and the accumulator is sans-io by design.
    ///
    /// `memo` is whatever this adapter returned for this same path last time, or `None` on a
    /// first call, after a cache eviction, or when the stored memo could not be read. It is the
    /// adapter's own state — see [`CardMemo`](crate::discover::CardMemo) for the rules, of which
    /// the hardest is that a memo must never be required and never be trusted unverified.
    ///
    /// Default [`Absent`](crate::discover::CardOutcome::Absent): an agent that names nothing
    /// costs its adapter no code, and consumers already have a fallback that always exists.
    fn session_card(
        &self,
        _path: &Path,
        _memo: Option<&crate::discover::CardMemo>,
    ) -> crate::discover::CardOutcome {
        crate::discover::CardOutcome::Absent
    }

    /// [`session_card`](Self::session_card) for MANY sessions in one operation-scoped call, for
    /// adapters whose per-call setup dominates — opening a database, scanning a store. Provided:
    /// the obvious loop, which is right for an adapter that reads one file per session.
    ///
    /// Same shape and same reason as [`subagent_sources`](Self::subagent_sources): a memo makes
    /// the repeat cheap, but only a batch makes the *setup* cheap.
    fn session_cards(
        &self,
        items: &[(&Path, Option<&crate::discover::CardMemo>)],
    ) -> Vec<crate::discover::CardOutcome> {
        items
            .iter()
            .map(|(p, m)| self.session_card(p, *m))
            .collect()
    }
}
