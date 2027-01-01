//! Layer 2 output — the [`Session`]: a fully-parsed transcript as one value.
//!
//! This is the public, agent-neutral shape a library consumer builds on (design
//! `parser-engine.md` §3.3), without pulling in the TUI / HTML / syntect / clap layers.
//!
//! `parse_session` produces the whole `Session` — blocks + per-turn times + folded metrics
//! (M10, one file read) + the derived `SessionIndex` (M4) — from one streaming pass. Per-turn
//! timestamps still ride `user_times` directly (mirrored onto `index.turns`) until consumers
//! migrate off the field.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::engine::SessionIndex;
use crate::metrics::Metrics;
use crate::model::{AgentId, AgentStatus, Block, BlockIndex, EpochSeconds, SubAgentMeta};
use crate::Agent;

/// Integer counters for valid model answers, kept by the raw model name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AnswerTotals {
    pub tok: u64,
    pub ms: u64,
    pub n: u32,
}

impl AnswerTotals {
    pub fn add(&mut self, other: Self) {
        self.tok = self.tok.saturating_add(other.tok);
        self.ms = self.ms.saturating_add(other.ms);
        self.n = self.n.saturating_add(other.n);
    }

    pub fn delta(self, previous: Self) -> Self {
        Self {
            tok: self.tok.saturating_sub(previous.tok),
            ms: self.ms.saturating_sub(previous.ms),
            n: self.n.saturating_sub(previous.n),
        }
    }
}

/// A valid answer, with its timestamp retained for choosing the most recent one.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LastAnswer {
    pub model: String,
    pub tok: u64,
    pub ms: u64,
    pub last: f64,
}

impl LastAnswer {
    pub fn from_timing(answer: &crate::metrics::AnswerTiming) -> Option<Self> {
        let (sent, last) = (answer.sent?, answer.last?);
        let tok = answer.output_tokens?;
        if !sent.is_finite() || !last.is_finite() || last <= sent || tok == 0 {
            return None;
        }
        let ms = ((last - sent) * 1000.0).round().max(1.0) as u64;
        Some(Self {
            model: answer.model.clone(),
            tok,
            ms,
            last,
        })
    }

    pub fn totals(&self) -> AnswerTotals {
        AnswerTotals {
            tok: self.tok,
            ms: self.ms,
            n: 1,
        }
    }
}

/// One display-model reading, also used on a turn-opening record.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AnswerSpeed {
    pub tok: u64,
    pub ms: u64,
    pub n: u32,
    pub model: String,
}

/// The point-in-time answer readings exposed to presentation, never part of `Metrics`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnswerReadings {
    pub turns: Vec<Option<AnswerSpeed>>,
    pub committed_turns: usize,
    pub totals: BTreeMap<String, AnswerTotals>,
    pub last: Option<LastAnswer>,
}

impl AnswerReadings {
    /// Merge raw names that share a display name before rendering model rows.
    pub fn speeds(&self) -> Vec<AnswerSpeed> {
        answer_speeds(&self.totals)
    }
}

/// The readings needed by a streaming consumer: only turns at or beyond the committed frontier.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamingAnswerReadings {
    /// Absolute turn index of the first element of `turns`.
    pub committed_turns: usize,
    pub turns: Vec<Option<AnswerSpeed>>,
    pub totals: BTreeMap<String, AnswerTotals>,
    pub last: Option<LastAnswer>,
}

impl StreamingAnswerReadings {
    /// Merge raw names that share a display name before rendering model rows.
    pub fn speeds(&self) -> Vec<AnswerSpeed> {
        answer_speeds(&self.totals)
    }
}

fn answer_speeds(totals: &BTreeMap<String, AnswerTotals>) -> Vec<AnswerSpeed> {
    let mut merged = BTreeMap::<String, AnswerTotals>::new();
    for (model, total) in totals {
        if total.n > 0 && total.tok > 0 && total.ms > 0 {
            merged
                .entry(crate::metrics::short_model(model))
                .or_default()
                .add(*total);
        }
    }
    merged
        .into_iter()
        .map(|(model, t)| AnswerSpeed {
            model,
            tok: t.tok,
            ms: t.ms,
            n: t.n,
        })
        .collect()
}

/// The per-block storage policy — the seam between the fold and where a block's content lives.
/// **The presentation layer decides what `Bv` is**: the `Block` itself, auxiliary in-memory
/// per-block state the presentation needs, an explicit pointer into a file the presentation
/// maintains (the HTML wire-record log), a deferred `Block` locator (tier-b), or any
/// combination — the `Session` then captures the whole session in the form its consumer uses
/// most efficiently.
/// `put` receives a finalized [`Block`] at its flat [`BlockIndex`] and returns the value the
/// session actually stores (`Self::Bv`). The default [`InMemoryStore`] is identity (holds the
/// `Block` in RAM ⇒ today's behavior); a later on-disk store returns a locator instead. The
/// [`SessionIndex`]/metrics stay `Bv`-free, so only `Session::blocks`' element type varies.
pub trait BlockStore {
    /// The stored block value — `Block` for the in-memory default. `Clone` so the accumulator can
    /// hand out the committed `Vec<Bv>` in a snapshot (identity `Block` clone in RAM; a cheap
    /// `Copy` for an on-disk locator).
    type Bv: Clone;
    /// Store `b` (finalized, at flat index `at`) and return its `Bv` representation. Called **once**
    /// per committed block as the accumulator drains it from the replayer. `user_times` is the
    /// session's per-turn timestamps so far (one per user turn, committed turns final) — a
    /// PROJECTION store rendering its presentation form at put time (#74) indexes into it; the
    /// lossless stores ignore it. `turn_durations` is its #257 companion, aligned one-for-one,
    /// and is indexed by the same cursor.
    fn put(
        &mut self,
        b: Block,
        at: BlockIndex,
        user_times: &[Option<crate::model::EpochSeconds>],
        turn_durations: &[Option<u64>],
    ) -> Self::Bv;
    /// [`put`](Self::put), told the blocks committed right after `b` in the same drain: a
    /// PROJECTION store whose rendering of a block reads what follows it uses them (the html store
    /// names a prompt of pictures alone by the pictures after it, #s617). A drain ends at a turn
    /// boundary, so a turn's blocks are always in one. Default: `put`, the lossless stores'.
    fn put_with_next(
        &mut self,
        b: Block,
        at: BlockIndex,
        user_times: &[Option<crate::model::EpochSeconds>],
        turn_durations: &[Option<u64>],
        _next: &[Block],
    ) -> Self::Bv {
        self.put(b, at, user_times, turn_durations)
    }
    /// Store a block with per-turn answer readings. Lossless stores need no extra data.
    fn put_with_answers(
        &mut self,
        b: Block,
        at: BlockIndex,
        user_times: &[Option<crate::model::EpochSeconds>],
        turn_durations: &[Option<u64>],
        _turn_answers: &[Option<AnswerSpeed>],
        next: &[Block],
    ) -> Self::Bv {
        self.put_with_next(b, at, user_times, turn_durations, next)
    }
    /// Discard everything stored — called when the accumulator rebuilds from scratch (a source
    /// truncation/rewrite), so an append-only backing doesn't accrete dead content across resets.
    /// Default no-op (the in-memory identity store has nothing of its own to discard).
    fn reset(&mut self) {}
}

/// Read a stored value back to its [`Block`] — the capability split out of [`BlockStore`] (#74):
/// LOSSLESS stores implement it (identity for the in-memory default, a serde decode for tier-b);
/// a one-way projection store (e.g. the HTML wire-record store, whose `Bv` locates rendered JSON)
/// deliberately cannot, and the methods that reconstruct `Block`s bound on this instead.
pub trait BlockRead: BlockStore {
    /// Materialize `bv` back to its [`Block`] — a borrow for RAM, a positional read + decode for
    /// an on-disk backing.
    fn get<'a>(&'a self, bv: &'a Self::Bv) -> std::borrow::Cow<'a, Block>;
}

/// The default, zero-footprint [`BlockStore`]: hold the [`Block`] in RAM. `put`/`get` are identity,
/// so `Session<Block>` keeps exactly today's `Vec<Block>` residency and byte-for-byte output.
#[derive(Default)]
pub struct InMemoryStore;

impl BlockStore for InMemoryStore {
    type Bv = Block;
    fn put(
        &mut self,
        b: Block,
        _at: BlockIndex,
        _user_times: &[Option<crate::model::EpochSeconds>],
        _turn_durations: &[Option<u64>],
    ) -> Block {
        b
    }
}

impl BlockRead for InMemoryStore {
    fn get<'a>(&'a self, bv: &'a Block) -> std::borrow::Cow<'a, Block> {
        std::borrow::Cow::Borrowed(bv)
    }
}

/// The shared-ownership store (#84): committed blocks live behind `Arc` — the accumulator
/// RETAINS the authoritative copy (the cache-owned source of truth every consumer reads),
/// and handing a block to a reader is a refcount bump, never a content copy. Readers get
/// `&Block` through the `Arc` (immutable by construction); "mutation" is building a new
/// block and swapping the slot — though committed blocks never mutate (put-once) and the
/// open turn is replaced per finalize, so that stays theoretical. This is the store behind
/// the principles: ONE full in-memory presentation copy per client instance (it exists to
/// make search fast), owned by the cache, with views keeping only rendered windows and
/// small derived indexes.
#[derive(Default)]
pub struct ArcStore;

impl BlockStore for ArcStore {
    type Bv = std::sync::Arc<Block>;
    fn put(
        &mut self,
        b: Block,
        _at: BlockIndex,
        _user_times: &[Option<crate::model::EpochSeconds>],
        _turn_durations: &[Option<u64>],
    ) -> std::sync::Arc<Block> {
        std::sync::Arc::new(b)
    }
}

impl BlockRead for ArcStore {
    fn get<'a>(&'a self, bv: &'a std::sync::Arc<Block>) -> std::borrow::Cow<'a, Block> {
        std::borrow::Cow::Borrowed(bv)
    }
}

/// Content access gated behind a trait, so most code works on the `Bv`-free [`SessionIndex`] and
/// never names `BV`. Trivial (a borrow) for the in-memory `Session<Block>`; a disk read for a
/// future on-disk store.
pub trait BlockAccess {
    /// The block at flat index `i` — borrowed when it's already resident.
    fn block(&self, i: BlockIndex) -> std::borrow::Cow<'_, Block>;
}

impl BlockAccess for Session<Block> {
    fn block(&self, i: BlockIndex) -> std::borrow::Cow<'_, Block> {
        let c = self.committed.len();
        std::borrow::Cow::Borrowed(if i < c {
            &self.committed[i]
        } else {
            &self.provisional[i - c]
        })
    }
}

/// A fully-parsed session — everything a consumer needs to render or analyze a transcript
/// without touching the presentation layers. Produced by one streaming parse.
///
/// **Opinionated about the durability frontier:** the block stream is split into `committed` (past
/// the frontier — grouped, immutable, `put` through the [`BlockStore`] policy `BV`) and
/// `provisional` (the still-open turn — finalized for display but not yet committed, so never
/// stored; always raw [`Block`]s, O(turn)). The full display stream is `committed ++ provisional`
/// (see [`blocks`](Session::blocks) for `Session<Block>`). Parameterized over `BV` (default `Block`):
/// `committed`'s element type varies (RAM `Block`, or an on-disk locator); `provisional`, the index,
/// metrics, and sub-agent map are `BV`-free.
#[derive(Debug, Clone)]
pub struct Session<BV = Block> {
    /// Which agent produced the transcript.
    pub agent: Agent,
    /// The session working directory, when the transcript recorded it.
    pub cwd: Option<PathBuf>,
    /// Durable blocks past the commit frontier — grouped, immutable, `put` through the store `BV`.
    pub committed: Vec<BV>,
    /// The open turn: finalized for display but **not committed** (may still change), so never
    /// stored — always raw [`Block`]s, O(turn). The display stream is `committed ++ provisional`.
    pub provisional: Vec<Block>,
    /// One timestamp per user turn, in order. Mirrored onto `index.turns[*].time`; kept as
    /// a field until consumers migrate off it.
    pub user_times: Vec<Option<EpochSeconds>>,
    /// How long each turn took, aligned with `user_times` (#257). `None` where the transcript
    /// recorded nothing — measured at 19% of turns, so a reader of this must degrade to showing
    /// nothing rather than a zero.
    pub turn_durations: Vec<Option<u64>>,
    /// Answer speeds for the turn openers and the session, independent of public metrics.
    pub answer_readings: AnswerReadings,
    /// Token / cost tally for the session.
    pub metrics: Metrics,
    /// Derived within-session indices — turns / tools / attachments (§7).
    pub index: SessionIndex,
    /// The per-session sub-agent entity map, keyed by [`AgentId`]: the single lookup-owner of
    /// each spawned sub-agent's attributes + pointers to its two lifecycle blocks (`spawn_at` /
    /// `done_at`) and its on-disk artifacts (`transcript` / `output_file`). Built as a post-pass
    /// over the finished blocks; `transcript` is filled by the path-aware parse. Empty for an
    /// agent with no sub-agents (Codex). Replaces the retired `SessionIndex.agents`.
    pub sub_agents: BTreeMap<AgentId, SubAgentMeta>,
    /// The session's task/todo state reconstructed from the transcript's op-log
    /// (`TaskCreate`/`TaskUpdate` calls, #15) — point-in-time as of the fold's end.
    /// Empty for agents with no task tools (Codex). The LIVE on-disk state (richer,
    /// possibly newer) comes from the adapter facade `discover::session_tasks`; merge
    /// with [`tasks::merged`](crate::engine::tasks::merged).
    pub tasks: crate::engine::tasks::TaskList,
}

impl<BV> Session<BV> {
    /// Total block count (`committed + provisional`) — the length of the display stream.
    pub fn block_count(&self) -> usize {
        self.committed.len() + self.provisional.len()
    }
}

impl Session<Block> {
    /// The full display stream `committed ++ provisional` as one owned `Vec<Block>` — the
    /// compatibility view for consumers that want the flat block list (the in-memory `Block` case).
    pub fn blocks(&self) -> Vec<Block> {
        let mut v = Vec::with_capacity(self.block_count());
        v.extend(self.committed.iter().cloned());
        v.extend(self.provisional.iter().cloned());
        v
    }
}

/// Build the sub-agent entity map as a **post-pass over the finished top-level blocks** (the
/// fold is untouched): one [`SubAgentMeta`] per spawn [`Block::SubAgent`] with a non-empty
/// `agent_id`, with `done_at` back-filled from the matching completion [`Block::AgentDone`].
/// `transcript` is left `None` here — the path-aware parse fills it (see
/// `populate_sub_agent_transcripts`). An unmatched `AgentDone` (no spawn) is ignored, mirroring
/// the retired `SessionIndex.agents`.
/// Build the per-session sub-agent index from a block list: one entry per spawn, keyed by
/// agent id, with status derived from the durable events (spawn → running/async; a later
/// `AgentDone` → terminal; a call that put a finished agent back to work → async again until its
/// next `AgentDone`, #s912). The authoritative status source for renderers (they compute this
/// from their own blocks) — the step off reading a mutated spawn block.
pub fn build_sub_agents<B: std::borrow::Borrow<Block>>(
    blocks: &[B],
) -> BTreeMap<AgentId, SubAgentMeta> {
    let mut map: BTreeMap<AgentId, SubAgentMeta> = BTreeMap::new();
    for (at, b) in blocks.iter().enumerate() {
        push_sub_agent(&mut map, at, b.borrow());
    }
    map
}

/// Fold ONE block (at its flat [`BlockIndex`] `at`) into a sub-agent map — the incremental unit
/// [`build_sub_agents`] loops over. A spawn `SubAgent` (non-empty id) inserts an entry; a later
/// `AgentDone` back-fills `done_at` and supersedes the status with the terminal one (two durable
/// events); a call that resumed a finished agent ([`Block::resumed_agents`], #s912) makes it
/// `AsyncLaunched` with no `done_at` until the next. Lets the emit-and-drop / tier-b accumulator
/// maintain the map as durable blocks emit,
/// so the full `Vec<Block>` need never be resident. Proven equal to `build_sub_agents`.
pub(crate) fn push_sub_agent(map: &mut BTreeMap<AgentId, SubAgentMeta>, at: BlockIndex, b: &Block) {
    match b {
        Block::SubAgent(sa) if !sa.agent_id.is_empty() => {
            map.insert(
                sa.agent_id.clone(),
                SubAgentMeta {
                    agent_type: sa.agent_type.clone(),
                    status: sa.status,
                    subtree_cost: sa.subtree_cost,
                    transcript: None,
                    output_file: sa.output_file.clone(),
                    spawn_at: at,
                    done_at: None,
                },
            );
        }
        Block::AgentDone {
            agent_id, status, ..
        } => {
            if let Some(m) = map.get_mut(agent_id) {
                m.done_at = Some(at);
                // Two-durable-events status derivation: the finish event supersedes the spawn's
                // launch status with the terminal one. Same value the fold's spawn-block back-patch
                // produced (both from the one completion notification), so byte-identical — but it
                // makes the map the authoritative status source, derived from the events rather than
                // a mutated block (immutable spawn/finish blocks).
                m.status = *status;
            }
        }
        // #s912: a finished agent put back to work runs again, in the background, until its next
        // report, which ends it once more. An agent still running is left as it is.
        b => {
            for id in b.resumed_agents() {
                if let Some(m) = map.get_mut(id).filter(|m| m.status.is_terminal()) {
                    m.status = AgentStatus::AsyncLaunched;
                    m.done_at = None;
                }
            }
        }
    }
}

/// Live-header facts maintained by the accumulator as the tail advances: turn / tool counts +
/// the spawned children (in launch order, each flagged running). The map-free complement to
/// [`SessionIndex`] / [`build_sub_agents`] — a cheap, always-current header a live consumer
/// reads without rescanning the session. Counts match `count_turns` / `count_tools` over the
/// display stream; `children` matches a block walk (order + duplicates), with `running` derived
/// from the same lifecycle events the sub-agent map uses (spawn, report, and a resume, #s912).
#[derive(Clone, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SessionMeta {
    /// User turns — `#(UserText | Command)`.
    pub turns: usize,
    /// Tool invocations — `#ToolUse + Σ Thinking.tools.len()` (a spawn's `tool_use` is a child,
    /// **not** a tool). Invariant under activity coalescing.
    pub tools: usize,
    /// Spawned sub-agents in launch (block) order, each flagged `running`.
    pub children: Vec<ChildMeta>,
}

/// A session's children: the fold's own, plus the live members of any fleet it launched (#38).
///
/// The runtime reconcile. A workflow's roster is not transcript content — it is state that keeps
/// changing after the lines that started it are settled — so it is merged HERE, where the header
/// is served, instead of being folded into the block stream. Recomputed per poll from the run's
/// journal, exactly as live task files are overlaid on the fold's task op-log.
///
/// The fold's own children win on id: a member the transcript itself named is the source's word.
pub fn merged_children(
    meta: &SessionMeta,
    rosters: &[crate::adapter::SpawnRoster],
) -> Vec<ChildMeta> {
    if rosters.is_empty() {
        return meta.children.clone();
    }
    let mut out = meta.children.clone();
    for m in rosters.iter().flat_map(|r| &r.members) {
        if out.iter().any(|c| c.id == m.agent_id) {
            continue;
        }
        out.push(ChildMeta {
            id: m.agent_id.clone(),
            description: m.description.clone(),
            agent_type: m.agent_type.clone(),
            phase: m.phase.clone(),
            running: !m.status.is_terminal(),
            waiting: m.status == AgentStatus::Waiting,
        });
    }
    out
}

/// One spawned sub-agent in a [`SessionMeta`] — the header/menu view of a child.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChildMeta {
    pub id: AgentId,
    pub description: String,
    pub agent_type: String,
    /// The workflow phase this member ran under (#241), when its run recorded one — carried so
    /// a fleet can be GROUPED by the phases the script declared instead of listed flat. `None`
    /// for every ordinary spawn, which is almost all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// `!spawn_status.is_terminal()`, cleared when a matching [`Block::AgentDone`] folds and set
    /// again by a call that resumed it ([`Block::resumed_agents`], #s912).
    pub running: bool,
    /// Its latest report said it is waiting on its own background work ([`AgentStatus::Waiting`],
    /// #s917), and nothing has put it back to work since (#s929, Hong's choice on #s919: waiting
    /// until its next report). Never set with `running`, so every count of active agents stays
    /// as it was; a report that it ended, or a resume, clears it. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
}

impl SessionMeta {
    /// Fold ONE finalized block into the running meta — the incremental unit the accumulator
    /// applies as each committed block drains and as the open turn is re-folded. Counting
    /// **finalized blocks** (not raw messages) is what makes it exact and byte-identical to the
    /// block-scan presenters: a spawn's `tool_use` is a [`Block::SubAgent`] (a child, scored 0 by
    /// `count_tools`), an activity-grouped run is one `Thinking{tools}` (its nested count), and a
    /// `tool_result`-bearing user message is a back-patch, not a turn. Proven equal to
    /// `count_turns` / `count_tools` / `collect_child_refs` over the same blocks (see the tests).
    pub fn push(&mut self, b: &Block) {
        match b {
            b if b.opens_turn() => self.turns += 1,
            Block::ToolUse { .. } => self.tools += 1,
            Block::Thinking { tools, .. } => self.tools += crate::model::run_calls(tools),
            Block::SubAgent(sa) if !sa.agent_id.is_empty() => self.children.push(ChildMeta {
                id: sa.agent_id.clone(),
                description: sa.description.clone(),
                agent_type: sa.agent_type.clone(),
                phase: sa.phase.clone(),
                running: !sa.status.is_terminal(),
                waiting: sa.status == AgentStatus::Waiting,
            }),
            Block::AgentDone {
                agent_id, status, ..
            } if !agent_id.is_empty() => {
                // Linear scan (children are few) so a duplicate id keeps today's block-walk
                // behavior; a map lookup would collapse duplicates.
                for c in self.children.iter_mut().filter(|c| &c.id == agent_id) {
                    c.running = false;
                    // #s929: a report that it waits on its own work, until its next one.
                    c.waiting = *status == AgentStatus::Waiting;
                }
            }
            _ => {}
        }
        // #s912: a finished agent put back to work runs until its next report. Read apart from
        // the match, since the call that resumes it is a tool the arms above count.
        for id in b.resumed_agents() {
            for c in self.children.iter_mut().filter(|c| c.id == id) {
                c.running = true;
                c.waiting = false;
            }
        }
    }

    /// Build over a whole block list — one [`push`](Self::push) per block. The batch/oracle path
    /// (the accumulator maintains it incrementally instead; this proves the two equal).
    pub fn build(blocks: &[Block]) -> Self {
        let mut m = SessionMeta::default();
        for b in blocks {
            m.push(b);
        }
        m
    }
}

/// Fill each entry's `transcript` with its child transcript file (`subagents/agent-<id>.jsonl`)
/// via the agent's discovery hook. A no-op for an agent without sub-agents, or where the file is
/// absent (leaves `None`). Called by the path-aware parse, which alone knows the transcript path.
pub fn populate_sub_agent_transcripts(
    adapter: &dyn crate::adapter::TranscriptAdapter,
    path: &Path,
    map: &mut BTreeMap<AgentId, SubAgentMeta>,
) {
    let ids: Vec<&str> = map.keys().map(String::as_str).collect();
    let sources = adapter.subagent_sources(path, &ids);
    for (meta, source) in map.values_mut().zip(sources) {
        meta.transcript = source;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `build_sub_agents` keys the map by agent id, its `spawn_at`/`done_at` point at the
    /// `SubAgent` spawn and the `AgentDone` completion, and a spawn without a completion has
    /// `done_at == None`. An empty-id spawn and an unmatched `AgentDone` produce no entry.
    #[test]
    fn sub_agents_map_points_at_lifecycle_blocks() {
        use crate::model::{AgentStatus, SubAgent};
        let spawn = |id: &str, status| {
            Block::SubAgent(SubAgent {
                agent_id: id.into(),
                tool_use_id: format!("t_{id}"),
                agent_type: "gp".into(),
                phase: None,
                description: format!("do {id}"),
                prompt: "go".into(),
                status,
                result: None,
                output_file: None,
                blocks: Vec::new(),
                subtree_cost: Some(2.5),
            })
        };
        let done = |id: &str| Block::AgentDone {
            agent_id: id.into(),
            agent_type: "gp".into(),
            description: format!("do {id}"),
            status: AgentStatus::Completed,
            result: None,
        };
        let blocks = vec![
            Block::UserText("hi".into()),        // 0
            spawn("a1", AgentStatus::Completed), // 1
            spawn("a2", AgentStatus::Running),   // 2 — never completes
            spawn("", AgentStatus::Running),     // 3 — empty id: skipped
            done("a1"),                          // 4 — completes a1
            done("ghost"),                       // 5 — no spawn: ignored
        ];
        let map = build_sub_agents(&blocks);

        assert_eq!(map.len(), 2, "a1 + a2 only (empty id + ghost dropped)");

        let a1 = &map["a1"];
        assert_eq!(a1.spawn_at, 1);
        assert!(matches!(blocks[a1.spawn_at], Block::SubAgent(_)));
        assert_eq!(a1.done_at, Some(4));
        assert!(matches!(
            blocks[a1.done_at.unwrap()],
            Block::AgentDone { .. }
        ));
        assert_eq!(a1.agent_type, "gp");
        assert_eq!(a1.subtree_cost, Some(2.5));

        let a2 = &map["a2"];
        assert_eq!(a2.spawn_at, 2);
        assert_eq!(a2.done_at, None, "a2 never completed");
        assert_eq!(a2.status, AgentStatus::Running);
        assert!(
            a2.transcript.is_none(),
            "no path-aware parse → no transcript"
        );
    }

    // The incremental `push_sub_agent` fold must reproduce the batch `build_sub_agents` exactly —
    // the property the emit-and-drop / tier-b accumulator relies on to maintain the sub-agent map
    // without the full blocks resident.
    #[test]
    fn incremental_push_sub_agent_equals_batch_build() {
        use crate::model::{AgentStatus, SubAgent};
        let spawn = |id: &str, status| {
            Block::SubAgent(SubAgent {
                agent_id: id.into(),
                tool_use_id: format!("t_{id}"),
                agent_type: "gp".into(),
                phase: None,
                description: format!("do {id}"),
                prompt: "go".into(),
                status,
                result: None,
                output_file: Some(format!("/t/{id}.out")),
                blocks: Vec::new(),
                subtree_cost: Some(2.5),
            })
        };
        let done = |id: &str, status| Block::AgentDone {
            agent_id: id.into(),
            agent_type: "gp".into(),
            description: format!("do {id}"),
            status,
            result: Some("r".into()),
        };
        let blocks = vec![
            Block::UserText("hi".into()),
            spawn("a1", AgentStatus::AsyncLaunched),
            spawn("a2", AgentStatus::Running),
            spawn("", AgentStatus::Running),
            done("a1", AgentStatus::Completed),
            done("ghost", AgentStatus::Failed),
            spawn("a3", AgentStatus::Running),
            done("a3", AgentStatus::Killed),
        ];

        let batch = build_sub_agents(&blocks);

        let mut incr: BTreeMap<AgentId, SubAgentMeta> = BTreeMap::new();
        for (at, b) in blocks.iter().enumerate() {
            push_sub_agent(&mut incr, at, b);
        }

        assert_eq!(batch, incr, "incremental push must equal batch build");
    }

    /// #s912: a call that put a finished sub-agent back to work makes it running again, in the
    /// index and in the live header, until its next report ends it once more and becomes its
    /// `done_at`. A resume read inside an activity run counts too; one naming an agent still
    /// running, or no agent of this session, changes nothing; and a synchronous spawn born
    /// finished is reopened like any other.
    #[test]
    fn a_resumed_agent_runs_until_its_next_report() {
        use crate::model::{AgentStatus, SubAgent};
        let spawn = |id: &str, status| {
            Block::SubAgent(SubAgent {
                agent_id: id.into(),
                tool_use_id: format!("t_{id}"),
                agent_type: "gp".into(),
                phase: None,
                description: format!("do {id}"),
                prompt: "go".into(),
                status,
                result: None,
                output_file: None,
                blocks: Vec::new(),
                subtree_cost: None,
            })
        };
        let done = |id: &str| Block::AgentDone {
            agent_id: id.into(),
            agent_type: "gp".into(),
            description: format!("do {id}"),
            status: AgentStatus::Completed,
            result: None,
        };
        let send = |to: &str, resumes: Option<&str>| Block::ToolUse {
            name: "SendMessage".into(),
            target: to.into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: Some("more".into()),
            sent_to: Some(to.into()),
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: resumes.map(String::from),
            own_file: None,
        };
        let blocks = vec![
            Block::UserText("hi".into()),            // 0
            spawn("a1", AgentStatus::AsyncLaunched), // 1
            spawn("a2", AgentStatus::Completed),     // 2: synchronous, born finished
            spawn("a3", AgentStatus::Running),       // 3: synchronous, never reports
            done("a1"),                              // 4
            send("a1", Some("a1")),                  // 5: a1 back to work
            Block::Thinking {
                text: String::new(),
                duration_secs: None,
                tools: vec![send("a2", Some("a2"))],
            }, // 6: a2 back to work, from inside a run
            send("a3", Some("a3")),                  // 7: a3 still running: nothing to reopen
            send("ghost", Some("ghost")),            // 8: no such agent
            send("a1", None),                        // 9: queued for a running a1
        ];
        let map = build_sub_agents(&blocks);
        assert_eq!(map["a1"].status, AgentStatus::AsyncLaunched);
        assert_eq!(map["a1"].done_at, None, "working again: no report yet");
        assert_eq!(map["a2"].status, AgentStatus::AsyncLaunched);
        assert_eq!(map["a3"].status, AgentStatus::Running, "left as it was");
        assert!(!map.contains_key("ghost"));
        let meta = SessionMeta::build(&blocks);
        let running: Vec<(&str, bool)> = meta
            .children
            .iter()
            .map(|c| (c.id.as_str(), c.running))
            .collect();
        assert_eq!(running, [("a1", true), ("a2", true), ("a3", true)]);

        // The next reports end them again.
        let mut ended = blocks.clone();
        ended.extend([done("a1"), done("a2")]); // 10, 11
        let map = build_sub_agents(&ended);
        assert_eq!(map["a1"].status, AgentStatus::Completed);
        assert_eq!(map["a1"].done_at, Some(10), "the latest report");
        assert_eq!(map["a2"].done_at, Some(11));
        let meta = SessionMeta::build(&ended);
        assert!(!meta.children[0].running && !meta.children[1].running);
        assert!(meta.children[2].running, "a3 never reported");
        assert_eq!(meta.tools, 5, "a resuming call is still one tool");

        // Incremental, block by block, equals the batch builds at every length.
        for n in 0..=ended.len() {
            let mut incr = BTreeMap::new();
            let mut m = SessionMeta::default();
            for (at, b) in ended[..n].iter().enumerate() {
                push_sub_agent(&mut incr, at, b);
                m.push(b);
            }
            assert_eq!(incr, build_sub_agents(&ended[..n]), "index at {n}");
            assert_eq!(m, SessionMeta::build(&ended[..n]), "header at {n}");
        }
    }

    /// `SessionMeta::build` counts exactly as the presenters' `count_turns` / `count_tools` /
    /// `collect_child_refs` do: a tool absorbed into a `Thinking` still counts, a spawn's
    /// `tool_use` is a child (not a tool), children keep block order, and `running` clears on a
    /// terminal spawn status or a matching `AgentDone`.
    #[test]
    fn session_meta_counts_turns_tools_children() {
        use crate::model::{AgentStatus, SubAgent};
        let spawn = |id: &str, status| {
            Block::SubAgent(SubAgent {
                agent_id: id.into(),
                tool_use_id: format!("t_{id}"),
                agent_type: "gp".into(),
                phase: None,
                description: format!("do {id}"),
                prompt: "go".into(),
                status,
                result: None,
                output_file: None,
                blocks: Vec::new(),
                subtree_cost: None,
            })
        };
        let tool = || Block::ToolUse {
            name: "Bash".into(),
            target: "ls".into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let blocks = vec![
            Block::UserText("hi".into()), // turn 1
            tool(),                       // tool 1
            Block::Thinking {
                text: String::new(),
                duration_secs: None,
                tools: vec![tool(), tool()],
            }, // +2 nested tools ⇒ 3
            spawn("a1", AgentStatus::Running), // child a1, running
            spawn("a2", AgentStatus::Completed), // child a2, terminal spawn ⇒ not running
            spawn("", AgentStatus::Running), // empty id ⇒ skipped
            Block::AgentDone {
                agent_id: "a1".into(),
                agent_type: "gp".into(),
                description: "do a1".into(),
                status: AgentStatus::Completed,
                result: None,
            }, // completes a1 ⇒ not running
            Block::Command {
                name: "/clear".into(),
                args: String::new(),
                output: vec![],
            }, // turn 2
            Block::Compaction {
                trigger: crate::model::CompactTrigger::Auto,
                pre_tokens: 100,
                post_tokens: 10,
                summary: "continued…".into(),
                cause: None,
                kept: None,
            }, // #108: a seam, not a third turn
        ];
        let m = SessionMeta::build(&blocks);
        assert_eq!(m.turns, 2);
        assert_eq!(m.tools, 3, "1 ToolUse + 2 Thinking-absorbed");
        assert_eq!(m.children.len(), 2, "a1 + a2 (empty id skipped)");
        assert_eq!(m.children[0].id, "a1");
        assert!(!m.children[0].running, "a1 completed via AgentDone");
        assert_eq!(m.children[1].id, "a2");
        assert!(!m.children[1].running, "a2 spawned terminal");

        // Incremental push, block by block, equals the batch build.
        let mut incr = SessionMeta::default();
        for b in &blocks {
            incr.push(b);
        }
        assert_eq!(incr, m, "incremental push == batch build");
    }
}
