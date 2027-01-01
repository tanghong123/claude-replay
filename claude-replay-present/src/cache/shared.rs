//! `SharedSession` — the present-layer state the pull protocol (`super::stream`) serves against.
//!
//! It owns the follower over a source and maintains the two zones the cursor addresses — the
//! append-only `committed` prefix and the current-turn `provisional` — plus the two protocol
//! counters (`epoch`, `provisional_gen`). [`advance`](SharedSession::advance) borrows the caller's
//! thread to tail the source (fold appended lines), then updates the zones and bumps the counters
//! per design §9a:
//!
//! - **`epoch`** bumps on a **reset** (truncation/rewrite) — outstanding cursors then resync. It
//!   names one settled part to whoever kept the number, and a page keeps it past the session: a
//!   resume goes on under the entry's, and a cold start takes one no session had, unless it draws
//!   the settled part it replaces again ([`after`](SharedSession::after), #s1444).
//! - **`provisional_gen`** bumps whenever the **finalized** provisional the client received is
//!   no longer a prefix of the current one: a **commit** (the committed prefix grew), an
//!   **in-place back-patch** (the follower's `patch_floor` signal), a turn's **length** (it lands
//!   on a prompt already drawn and touches no block, #s1442), or a **finalization
//!   reshape** (activity grouping / thinking absorption rewriting the prefix on what was a
//!   raw-level pure append — detected by diffing against the previous tick's finalized view,
//!   #54). A pure append that leaves the finalized prefix intact never bumps it. It starts at the
//!   open turn's own fingerprint ([`open_turn_gen`], #s1442), never at a small number: a session let
//!   go and taken up again is another `SharedSession`, and whoever kept a number of the one before
//!   it must not find it on another open turn.
//!
//! [`pull`](SharedSession::pull) then answers any client [`Cursor`] against the current zones.
//!
//! Concurrency (§9a): the state is interior-mutable behind one `Mutex`, so a `SharedSession` wraps
//! in an `Arc` and any number of client threads call [`pull`](SharedSession::pull) / [`advance`](SharedSession::advance)
//! (SharedSession::advance) on `&self`. Advancing is **borrow-to-tail**: the thread that folds new
//! source lines is a client's own (the HTTP `/pull` handler calls `advance` then `pull`) — the
//! cache owns no background thread. A pull is O(delta): fold (idle-cheap when nothing new) + a
//! zone-slice copy, all under the brief lock.
//!
//! On the single `Mutex` vs the design's "lock-free committed": every pull reads the *provisional*
//! zone (to serve it), which lives with the tail, so a pull always touches the tail regardless —
//! lock-free committed reads would help only a *tail-bypassing historical range-read* API, which
//! does not exist yet. So one `Mutex` is the honest fit for the current pull-only access; a
//! lock-free committed volume is a later optimization gated on that future API.

use std::path::Path;
use std::sync::Mutex;

use super::stream::window_at;
use crate::engine::session::{BlockRead, BlockStore, InMemoryStore};
use crate::engine::SessionMeta;
use crate::follow::FollowParser;
use crate::metrics::Metrics;
use crate::model::{Block, EpochSeconds};
use crate::pull::{pull_indices, Cursor, PullReply};
use crate::Agent;

/// A consistent, delta-sized read of everything one `/pull` render needs, taken under a single
/// lock so the counters match the blocks — **without** the whole-session block clone the retired
/// `render_snapshot` paid per poll. `committed_delta` is only `committed[from..]` (the blocks past
/// what the caller already rendered — `from` comes from the caller's render-cache state, see
/// [`pull_delta`](SharedSession::pull_delta)); `provisional` is the open turn (O(turn)); `meta` is
/// the accumulator-**maintained** live header (never rescanned). So the returned object's size is
/// O(tail delta), not O(session).
#[non_exhaustive] // #167: the anchors extension (taskq #7) must land additively
pub struct PullDelta {
    pub epoch: u64,
    pub provisional_gen: u64,
    /// Whether the session epoch moved past the caller's (`prev_epoch`): its render cache is stale
    /// — discard it; `committed_delta` then restarts from 0.
    pub reset: bool,
    /// Current committed count (`committed_delta` ends here).
    pub n_committed: usize,
    /// `committed[from..]` — `from` = 0 on `reset`, else the caller's already-rendered count.
    pub committed_delta: Vec<Block>,
    /// The finalized open turn — O(turn).
    pub provisional: Vec<Block>,
    /// The WHOLE session's per-turn timestamps (the renderer indexes into them by turn).
    pub user_times: Vec<Option<EpochSeconds>>,
    /// Its #257 companion: how long each turn took, same length, same cursor.
    pub turn_durations: Vec<Option<u64>>,
    pub answer_readings: crate::engine::session::StreamingAnswerReadings,
    pub meta_gen: u64,
    pub metrics: Metrics,
    /// The maintained live header (turns / tools / children) — matches `committed ++ provisional`.
    pub meta: SessionMeta,
    /// The task op-log state (#15) — from the live fold, or the hibernated sidecar.
    pub tasks: crate::engine::TaskList,
}

/// One in-process tick's payload (#85): the splice-shaped delta an interactive view
/// applies, plus the chrome state (times, metrics, tasks) — everything a frontend's tick
/// needs from ONE call. Committed blocks are `Arc` clones of the cache-owned copy.
#[non_exhaustive] // #167: the anchors extension (taskq #7) must land additively
pub struct ViewDelta {
    pub reset: bool,
    /// `committed[prev..]` as `Arc` clones — shared content, cheap to hand over.
    pub committed_delta: Vec<std::sync::Arc<Block>>,
    /// Total committed after this delta; the consumer splices at
    /// `committed_len - committed_delta.len()`.
    pub committed_len: usize,
    /// The finalized open turn, freshly wrapped (O(turn) small allocations per tick).
    pub provisional: Vec<std::sync::Arc<Block>>,
    /// First index (in the joined `committed ++ open` view) the consumer must re-derive.
    pub changed_from: usize,
    pub user_times: Vec<Option<EpochSeconds>>,
    pub metrics: Metrics,
    /// The session's task op-log state (#15) — refreshed with the same tick.
    pub tasks: crate::engine::TaskList,
}

impl ViewDelta {
    /// Assemble a delta by parts — the cross-crate constructor `#[non_exhaustive]` requires
    /// (a struct literal no longer compiles outside this crate). Production deltas come from
    /// [`SharedSession::poll_view`]; this exists for consumers building synthetic ticks
    /// (splice-equivalence tests).
    #[allow(clippy::too_many_arguments)]
    pub fn assemble(
        reset: bool,
        committed_delta: Vec<std::sync::Arc<Block>>,
        committed_len: usize,
        provisional: Vec<std::sync::Arc<Block>>,
        changed_from: usize,
        user_times: Vec<Option<EpochSeconds>>,
        metrics: Metrics,
        tasks: crate::engine::TaskList,
    ) -> Self {
        ViewDelta {
            reset,
            committed_delta,
            committed_len,
            provisional,
            changed_from,
            user_times,
            metrics,
            tasks,
        }
    }
}

/// The mutable state of one followed session, guarded as a unit by [`SharedSession`]'s `Mutex`.
/// The block state lives in the follower's accumulator and is never cloned whole; this adds only
/// the two protocol counters and a cached zone length.
///
/// There is exactly **one** shape here. A session used to be either live or *hibernated* — a
/// frozen materialization that served reads but could never fold again, so a source that grew
/// forced a full re-fold. #96 replaces it: a restored session is an ordinary live follower whose
/// reader starts above the resume point, so it keeps folding where it left off.
struct Inner<S: BlockStore> {
    // Boxed: a follower (reader buffers + accumulator) dwarfs the rest of this struct.
    follower: Box<FollowParser<S>>,
    /// Session validity token. A client cursor with a stale `epoch` resyncs. Starts at 1 so a
    /// default (`epoch == 0`) cursor from a fresh client mismatches and resyncs on its first pull;
    /// a [`SessionCache`](super::SessionCache) gives its sessions their own.
    epoch: u64,
    /// On a cold start, the settled part this one replaces, until the first fold tells whether it
    /// is drawn again.
    replaces: Option<Replaced<S>>,
    /// The current open-turn generation — see the module docs / `super::stream`. 0 until the first
    /// tick that folds anything, which gives it the open turn's fingerprint.
    provisional_gen: u64,
    /// Opaque, JavaScript-safe fingerprint of the currently exposed answer readings.
    meta_gen: u64,
    /// The finalized open-turn length, refreshed on each advancing tick — so [`counters`](SharedSession::counters)
    /// (SharedSession::counters), the per-poll idle check, stays O(1) instead of re-finalizing
    /// the open window on every quiet poll.
    n_provisional: usize,
    /// The previous tick's FINALIZED provisional — the reference for the reshape check in
    /// [`advance`](SharedSession::advance). The raw `patch_floor` signal alone is not enough:
    /// finalization (activity grouping, thinking absorption, run coalescing) can change the
    /// served provisional's PREFIX on a raw-level pure append, and the protocol's "append-only
    /// within a generation" promise is about what the client actually received — the finalized
    /// view. O(turn), same class as the follower's own `poll_delta` state.
    prev_provisional: Vec<Block>,
    /// The turns' lengths as of that tick, for the same comparison.
    prev_durations: Vec<Option<u64>>,
    /// The durable record writer, when this session is a durable cache's (#96). It lives HERE,
    /// under the same lock as the fold, so records are appended in the same critical section
    /// that produced them: content reaches disk before the meta describing it (I1's ordering),
    /// and there is no "remember to record after advancing" for a caller to get wrong.
    meta: Option<super::fs::EntryWriter>,
    /// Set while this session is RESIDENT but no longer OWNED — [`quiesce`](SharedSession::quiesce)d
    /// so its blocks survive a release (#109). A frozen session must not fold, and the reason is
    /// not only the detached `meta`: `put` appends to the frontend's content backing too, so a
    /// fold here would write to an entry another process may now own — the two-writers outcome
    /// the lock exists to prevent. Reads are unaffected; the state is still fully servable.
    ///
    /// It is deliberately NOT `meta.is_none()`: a cache-less session has no writer either and
    /// must keep folding.
    frozen: bool,
}

/// A log a cold start cleared, as its length and digest, and the epoch it was served under.
struct Replaced<S> {
    epoch: u64,
    len: u64,
    digest: u64,
    read: fn(&S, u64) -> Option<u64>,
}

const MAX_SAFE_META_GEN: u64 = (1u64 << 53) - 1;

/// A stable FNV-1a encoding, with field tags and byte lengths to frame every value.
/// This deliberately avoids Rust's randomized hashers and platform-dependent encoding.
struct Fingerprint(u64);

impl Fingerprint {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }

    fn field(&mut self, tag: u8, bytes: &[u8]) {
        for byte in std::iter::once(tag)
            .chain((bytes.len() as u64).to_le_bytes())
            .chain(bytes.iter().copied())
        {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }

    /// A value by its JSON, which ends itself; no JSON starts with a tag's byte.
    fn json(&mut self, tag: u8, value: &impl serde::Serialize) {
        self.0 = (self.0 ^ u64::from(tag)).wrapping_mul(0x100000001b3);
        let _ = serde_json::to_writer(self, value); // the writer below takes everything
    }

    fn finish(self) -> u64 {
        (self.0 & MAX_SAFE_META_GEN).max(1)
    }
}

impl std::io::Write for &mut Fingerprint {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The generation a session's open turn has when the session is taken up (#s1442): made from what
/// the turn is drawn from, and how much is settled before it.
///
/// A generation names one open turn to whoever kept the number: a page's cursor, and the open turn
/// as last drawn, which the live server keeps beside the session. Both outlive a session let go
/// after half a minute without a reader, and a page outlives the server too. Counted from 0 each
/// time, the numbers came to name an older open turn, so the newest one was never sent. By its
/// content, a turn that changed meanwhile has another number, and one that didn't has the same, so
/// a page that comes back to a quiet session is sent nothing. Half of [`Fingerprint::finish`]'s
/// range, so that the bumps after it stay within what JavaScript holds exactly.
fn open_turn_gen(turn: &crate::engine::StreamRead) -> u64 {
    let mut hash = Fingerprint::new();
    hash.field(0x00, b"open-turn-v1");
    hash.field(0x01, &(turn.n_committed as u64).to_le_bytes());
    hash.json(0x02, &turn.provisional);
    hash.json(0x03, &turn.user_times);
    hash.json(0x04, &turn.turn_durations);
    (hash.finish() >> 1).max(1)
}

/// Hash exactly the answer-speed fields served in `meta`, in their canonical order.
/// Empty readings have revision zero; all other revisions are safe JSON integers.
fn answer_meta_gen(readings: &crate::engine::session::StreamingAnswerReadings) -> u64 {
    let turns = readings
        .turns
        .iter()
        .enumerate()
        .filter_map(|(turn, speed)| {
            speed
                .as_ref()
                .map(|speed| (readings.committed_turns + turn, speed))
        });
    let turn_count = turns.clone().count();
    let speeds = readings.speeds(); // merged and sorted by displayed model name
    if turn_count == 0 && speeds.is_empty() && readings.last.is_none() {
        return 0;
    }

    let mut hash = Fingerprint::new();
    hash.field(0x00, b"answer-speed-v1");
    hash.field(0x01, &(turn_count as u64).to_le_bytes());
    for (turn, speed) in turns {
        hash.field(0x02, &[]);
        hash.field(0x03, &(turn as u64).to_le_bytes());
        hash.field(0x04, &speed.tok.to_le_bytes());
        hash.field(0x05, &speed.ms.to_le_bytes());
        hash.field(0x06, &speed.n.to_le_bytes());
        hash.field(0x07, speed.model.as_bytes());
    }
    hash.field(0x10, &(speeds.len() as u64).to_le_bytes());
    for speed in &speeds {
        hash.field(0x11, &[]);
        hash.field(0x12, speed.model.as_bytes());
        hash.field(0x13, &speed.tok.to_le_bytes());
        hash.field(0x14, &speed.ms.to_le_bytes());
        hash.field(0x15, &speed.n.to_le_bytes());
    }
    hash.field(0x20, &[u8::from(readings.last.is_some())]);
    if let Some(last) = &readings.last {
        hash.field(0x21, crate::metrics::short_model(&last.model).as_bytes());
        hash.field(0x22, &last.tok.to_le_bytes());
        hash.field(0x23, &last.ms.to_le_bytes());
    }
    hash.finish()
}

impl<S: BlockStore> Inner<S> {
    fn update_answer_meta(&mut self, readings: &crate::engine::session::StreamingAnswerReadings) {
        self.meta_gen = answer_meta_gen(readings);
    }

    /// Move the counters for a tick that folded something: the one rule for both ways of reading.
    /// `moved`: the finalized open turn a reader holds is no longer a prefix of the current one.
    /// Nor is it once a turn already drawn has another length.
    fn count(&mut self, reset: bool, moved: bool, durations: Vec<Option<u64>>) {
        let moved = moved || !durations.starts_with(&self.prev_durations);
        self.prev_durations = durations;
        // The first fold after a cold start has read the whole file. Where the settled part begins
        // with the one before, byte for byte, a page may keep what it has. A turn has to be open:
        // to a page whose own is gone, an empty one under the same number reads as no news.
        if let Some(old) = self.replaces.take() {
            let again = (old.read)(self.follower.store(), old.len) == Some(old.digest);
            if again && self.follower.provisional_len() > 0 {
                self.epoch = old.epoch;
                if let Some(w) = &mut self.meta {
                    w.reset_pending = true;
                }
            }
        }
        if reset {
            self.epoch += 1;
        }
        if self.provisional_gen == 0 {
            self.provisional_gen = open_turn_gen(&self.follower.open_read());
        } else if reset || moved {
            self.provisional_gen += 1;
        }
    }

    /// Append whatever the fold just authored. Errors are swallowed: a stream that cannot be
    /// written costs a longer resume next time, never a wrong session.
    fn record(&mut self, reset: bool) {
        let Some(w) = self.meta.as_mut() else { return };
        w.reset_pending |= reset;
        if w.reset_pending {
            if w.meta
                .reset(self.follower.path(), w.versions.clone(), self.epoch)
                .is_err()
            {
                return;
            }
            w.reset_pending = false;
        }
        let mut records = self.follower.drain_meta();
        // What a resume compares the file with (#s1461): one read for each write, not one a record.
        if let Some(resume) = records.iter_mut().rev().find_map(|r| r.resume.as_mut()) {
            resume.window = window_at(self.follower.path(), resume.replay_from).ok();
        }
        for r in &records {
            let _ = w.meta.append(r);
        }
        let _ = w.meta.flush();
    }
}

/// The live, pull-servable state of one followed session (see the module docs). `Arc`-shareable;
/// all methods take `&self`. Generic over the follower's [`BlockStore`] `S` (default
/// [`InMemoryStore`]): a live server opens its residents with a tier-b store so committed block
/// content lives on disk — every method here rides the follower's light streaming surface, which
/// is store-agnostic.
pub struct SharedSession<S: BlockStore = InMemoryStore> {
    inner: Mutex<Inner<S>>,
}

impl SharedSession<InMemoryStore> {
    /// Open a shared session following `path` for `agent`. The first [`advance`](Self::advance)
    /// folds the current file; later ones fold only appends.
    pub fn open(agent: Agent, path: &Path) -> Self {
        Self::with_store(agent, path, InMemoryStore)
    }
}

impl<S: BlockStore> SharedSession<S> {
    /// [`open`](SharedSession::open) with an explicit [`BlockStore`] — e.g.
    /// [`TierBStore::file`](crate::engine::tier_b::TierBStore::file) so the committed content of a
    /// followed session never sits in RAM.
    pub fn with_store(agent: Agent, path: &Path, store: S) -> Self {
        Self::from_follower(FollowParser::with_store(
            claude_replay_core::adapter(agent),
            path,
            store,
        ))
    }

    /// Initialize from the follower's current state, including a restored durable prefix.
    fn from_follower(follower: FollowParser<S>) -> Self {
        let meta_gen = answer_meta_gen(&follower.streaming_answer_readings());
        Self {
            inner: Mutex::new(Inner {
                follower: Box::new(follower),
                epoch: 1,
                replaces: None,
                provisional_gen: 0,
                meta_gen,
                n_provisional: 0,
                prev_provisional: Vec::new(),
                prev_durations: Vec::new(),
                meta: None,
                frozen: false,
            }),
        }
    }

    /// This session under the epoch its entry was served under.
    pub(crate) fn under(mut self, epoch: u64) -> Self {
        let inner = self.inner.get_mut();
        inner.unwrap_or_else(|e| e.into_inner()).epoch = epoch;
        self
    }

    /// What pages may hold of this session.
    pub(crate) fn served(&self) -> super::Served {
        let g = super::lock_recover(&self.inner);
        super::Served {
            epoch: g.epoch,
            committed: g.follower.committed_len(),
        }
    }

    /// Borrow the caller's thread to tail the source: fold any newly-appended lines and advance
    /// `epoch` / `provisional_gen` per §9a (see the module docs). Returns `true` when content
    /// advanced, `false` on an idle tick. Uses the follower's **light** streaming advance — no
    /// `Session` assembly (no O(N) index/sub-agent build, no whole-committed clone); the zones
    /// stay owned by the accumulator and are read delta-sized at pull time.
    pub fn advance(&self) -> std::io::Result<bool> {
        let mut g = super::lock_recover(&self.inner);
        if g.frozen {
            return Ok(false); // released: resident and readable, but no longer writing
        }
        let follower = &mut g.follower;
        // A commit is visible as growth of the append-only committed prefix (compare BEFORE the
        // fold). Reset takes priority (it also invalidates committed).
        let prev_committed = follower.committed_len();
        let Some((reset, patch_floor)) = follower.advance_stream()? else {
            return Ok(false);
        };
        let committed_grew = follower.committed_len() > prev_committed;
        // The reshape check (#54): the gen's append-only promise is about the FINALIZED
        // provisional the client received. Finalization can rewrite the prefix on a raw-level
        // pure append (a new tool joins an activity group and absorbs earlier blocks), which
        // `patch_floor` — a raw-buffer signal — never sees. So diff the finalized view against
        // last tick's: any changed/shrunk prefix forces a gen bump (whole-provisional resend).
        let (provisional, _times) = follower.open_finalized();
        let durations = follower.turn_durations();
        let readings = follower.streaming_answer_readings();
        g.update_answer_meta(&readings);
        let prefix_intact = g.prev_provisional.len() <= provisional.len()
            && g.prev_provisional
                .iter()
                .zip(&provisional)
                .all(|(a, b)| a == b);
        g.count(
            reset,
            committed_grew || patch_floor.is_some() || !prefix_intact,
            durations,
        );
        g.n_provisional = provisional.len();
        g.prev_provisional = provisional;
        g.record(reset);
        Ok(true)
    }

    /// The in-process consumer's ONE tick call (#85): borrow-to-tail advance plus the
    /// splice-shaped delta plus everything the frontend's chrome needs (times, metrics,
    /// tasks) — under a single lock, with the change boundary and the wire protocol's
    /// epoch/gen updates derived from the SAME reshape comparison (one implementation of
    /// "what changed since last tick" for both consumption styles). `Ok(None)` on idle.
    /// Committed blocks arrive as `Arc` clones of the RETAINED authoritative vector: one
    /// content copy in the process, shared by reference.
    pub fn poll_view(&self) -> std::io::Result<Option<ViewDelta>>
    where
        S: BlockStore<Bv = std::sync::Arc<Block>>,
    {
        let mut g = super::lock_recover(&self.inner);
        if g.frozen {
            return Ok(None); // see `advance`
        }
        let follower = &mut g.follower;
        let prev_committed = follower.committed_len();
        let Some((reset, patch_floor)) = follower.advance_stream()? else {
            return Ok(None);
        };
        let committed_len = follower.committed_len();
        let committed_grew = committed_len > prev_committed;
        let r = follower.open_read();
        let committed_delta: Vec<std::sync::Arc<Block>> =
            follower.committed()[prev_committed.min(committed_len)..].to_vec();
        g.update_answer_meta(&r.answer_readings);
        // Same reshape/gen accounting as [`advance`](Self::advance) — see its comments.
        let prefix_intact = g.prev_provisional.len() <= r.provisional.len()
            && g.prev_provisional
                .iter()
                .zip(&r.provisional)
                .all(|(a, b)| a == b);
        g.count(
            reset,
            committed_grew || patch_floor.is_some() || !prefix_intact,
            r.turn_durations.clone(),
        );
        let changed_from = if reset {
            0 // truncation/rewrite ⇒ everything changed
        } else {
            // Blocks below the prior committed length are unchanged (append-only); one
            // O(turn) comparison of the previous open region against the new tail finds
            // the exact boundary.
            let stable = g
                .prev_provisional
                .iter()
                .zip(
                    committed_delta
                        .iter()
                        .map(|a| a.as_ref())
                        .chain(r.provisional.iter()),
                )
                .take_while(|(a, b)| a == b)
                .count();
            prev_committed + stable
        };
        g.n_provisional = r.provisional.len();
        g.prev_provisional = r.provisional.clone();
        g.record(reset);
        Ok(Some(ViewDelta {
            reset,
            committed_delta,
            committed_len,
            provisional: r.provisional.into_iter().map(std::sync::Arc::new).collect(),
            changed_from,
            user_times: r.user_times,
            metrics: r.metrics,
            tasks: r.tasks,
        }))
    }

    /// Every committed block, as `Arc` clones.
    ///
    /// This is what a **fresh** consumer needs after a resume: [`poll_view`](Self::poll_view)'s
    /// delta covers only what was folded since the restore, which on a cold start is everything
    /// and on a resume is almost nothing — correct in both cases for a consumer that already
    /// holds the prefix, and useless to a process that just started. O(N) refcount bumps, paid
    /// once at open.
    pub fn committed_arcs(&self) -> Vec<std::sync::Arc<Block>>
    where
        S: BlockStore<Bv = std::sync::Arc<Block>>,
    {
        super::lock_recover(&self.inner)
            .follower
            .committed()
            .to_vec()
    }

    /// Serve a client's [`Cursor`] against the current state — the same reply the free
    /// [`pull`](crate::pull::pull) computes, built from the accumulator's zones without cloning
    /// the whole committed prefix (only `committed[committed_from..]` is copied). Does **not**
    /// advance; a client that wants the freshest tail calls [`advance`](Self::advance) first (the
    /// `/pull` handler does).
    pub fn pull(&self, cursor: Cursor) -> PullReply
    where
        S: BlockRead,
    {
        let g = super::lock_recover(&self.inner);
        let (provisional, _times) = g.follower.open_finalized();
        let (committed_from, provisional_from) = pull_indices(
            g.epoch,
            g.follower.committed_len(),
            provisional.len(),
            g.provisional_gen,
            cursor,
        );
        PullReply {
            epoch: g.epoch,
            committed_from,
            committed: g.follower.committed_tail(committed_from),
            provisional_gen: g.provisional_gen,
            meta_gen: g.meta_gen,
            provisional_from,
            provisional: provisional[provisional_from..].to_vec(),
        }
    }

    /// A consistent, delta-sized [`PullDelta`] for one `/pull` render, under one lock so the
    /// counters match the blocks. `prev_epoch` / `rendered_committed` are the **caller's**
    /// render-cache state (its recorded epoch and how many committed blocks it has already
    /// rendered), so the method decides the committed slice and the reset flag together with the
    /// counters — no torn state. Lock order: a caller holding its own render lock may call this
    /// (render ⊃ shared); nothing takes them in the reverse order.
    pub fn pull_delta(&self, prev_epoch: u64, rendered_committed: usize) -> PullDelta
    where
        S: BlockRead,
    {
        let g = super::lock_recover(&self.inner);
        let reset = prev_epoch != g.epoch;
        let from = if reset {
            0 // stale render cache: every committed block re-renders
        } else {
            rendered_committed.min(g.follower.committed_len())
        };
        let r = g.follower.stream_read(from);
        PullDelta {
            epoch: g.epoch,
            provisional_gen: g.provisional_gen,
            reset,
            n_committed: r.n_committed,
            committed_delta: r.committed_delta,
            provisional: r.provisional,
            user_times: r.user_times,
            turn_durations: r.turn_durations,
            answer_readings: r.answer_readings,
            meta_gen: g.meta_gen,
            metrics: r.metrics,
            meta: r.meta,
            tasks: r.tasks,
        }
    }

    /// [`pull_delta`](Self::pull_delta) for a PROJECTION store (#74): everything a wire-serving
    /// poll needs EXCEPT committed content (`committed_delta` stays empty — the store already
    /// holds the committed zone in its own presentation form), plus one consistent look at the
    /// store and the committed `Bv` table under the SAME lock — so the derived facts (a
    /// wire-record byte range, a render-state snapshot) can't tear against the counters.
    /// Store-agnostic: no [`BlockRead`] bound.
    pub fn open_delta_with<R>(
        &self,
        f: impl FnOnce(&S, &[S::Bv], &PullDelta) -> R,
    ) -> (PullDelta, R) {
        let g = super::lock_recover(&self.inner);
        let r = g.follower.open_read();
        let d = PullDelta {
            epoch: g.epoch,
            provisional_gen: g.provisional_gen,
            reset: false,
            n_committed: r.n_committed,
            committed_delta: Vec::new(),
            provisional: r.provisional,
            user_times: r.user_times,
            turn_durations: r.turn_durations,
            answer_readings: r.answer_readings,
            meta_gen: g.meta_gen,
            metrics: r.metrics,
            meta: r.meta,
            tasks: r.tasks,
        };
        let derived = f(g.follower.store(), g.follower.committed(), &d);
        (d, derived)
    }

    /// The protocol counters only — `(epoch, provisional_gen, n_committed, n_provisional)` — an
    /// O(1) read (no block clone, no open-window finalize) so the `/pull` handler can decide
    /// idleness via [`pull_indices`] before paying
    /// [`pull_delta`](Self::pull_delta)'s delta read + render.
    pub fn counters(&self) -> (u64, u64, usize, usize) {
        let g = super::lock_recover(&self.inner);
        (
            g.epoch,
            g.provisional_gen,
            g.follower.committed_len(),
            g.n_provisional,
        )
    }

    /// Block counters and the independent answer-reading revision from one snapshot.
    pub fn counters_with_meta(&self) -> (u64, u64, usize, usize, u64) {
        let g = super::lock_recover(&self.inner);
        (
            g.epoch,
            g.provisional_gen,
            g.follower.committed_len(),
            g.n_provisional,
            g.meta_gen,
        )
    }

    /// Opaque, JS-safe answer-reading revision; it never changes the four-part block cursor.
    pub fn meta_gen(&self) -> u64 {
        super::lock_recover(&self.inner).meta_gen
    }

    /// The maintained live header (turns / tools / children) for the current tail — O(turn) to
    /// read (committed side maintained, open turn folded on top), no block scan. This is what a
    /// *child* session's first resolve reads off its **parent** to derive its title/breadcrumb
    /// once (the child-nav inversion) — no per-pull cross-session writes.
    pub fn session_meta(&self) -> SessionMeta {
        super::lock_recover(&self.inner).follower.session_meta()
    }

    /// The cursor a fully caught-up client of this session would hold — the current epoch/gen
    /// with both zone lengths as the positions. By definition `pull(end_cursor())` is idle; a
    /// same-process consumer bootstrapping a [`PullClient`](crate::pull::PullClient) tail
    /// (skipping the initial snapshot it obtained elsewhere) starts here.
    pub fn end_cursor(&self) -> crate::pull::Cursor {
        let (epoch, provisional_gen, committed_id, provisional_index) = self.counters();
        crate::pull::Cursor {
            epoch,
            committed_id,
            provisional_gen,
            provisional_index,
        }
    }

    /// One consistent look at the current epoch + the store, under the session lock — the
    /// wire-record range-read path (#74): the epoch check and the byte read can't tear against
    /// a concurrent reset.
    pub fn store_read<R>(&self, f: impl FnOnce(u64, &S) -> R) -> R {
        let g = super::lock_recover(&self.inner);
        f(g.epoch, g.follower.store())
    }

    /// The session's task op-log state (#15) — live from the fold, or the hibernated
    /// sidecar. Cheap (a clone of the maintained list, no session assembly).
    pub fn tasks(&self) -> crate::engine::TaskList {
        super::lock_recover(&self.inner).follower.tasks()
    }

    /// Make this session durable: every later advance appends its records through `w`. Thaws a
    /// [`quiesce`](Self::quiesce)d session, so it is also the re-arm half of a re-admission.
    ///
    /// Records authored BEFORE this call are drained and written straight away, which matters on
    /// a cold start — the load itself folds the whole transcript, and those commits would
    /// otherwise never be recorded.
    pub fn attach_writer(&self, w: super::fs::EntryWriter) {
        let mut g = super::lock_recover(&self.inner);
        g.meta = Some(w);
        g.frozen = false;
        g.record(false);
    }

    /// **Freeze this session**: flush what the fold has authored, detach the writer, and stop
    /// folding — all in ONE critical section, so the final record and the detach cannot be
    /// interleaved with a concurrent advance that would author records with nowhere to go.
    ///
    /// This is what a durable [`release`](super::SessionCache::release) does, and it is what lets
    /// residency outlive ownership (#109): a frozen session touches neither stream, so the entry
    /// is genuinely free for a peer while its blocks stay in memory for us. Flushing without
    /// detaching — which is what release did before — leaves a writer armed on an entry this
    /// process no longer owns.
    pub fn quiesce(&self) {
        let mut g = super::lock_recover(&self.inner);
        g.record(false);
        g.meta = None;
        g.frozen = true;
    }

    /// Whether this session is frozen (see [`quiesce`](Self::quiesce)).
    pub fn frozen(&self) -> bool {
        super::lock_recover(&self.inner).frozen
    }

    /// Resume folding with **no** writer — the undurable half of a re-admission, when the lock
    /// came back but the record stream could not be opened. Without it a retained session would
    /// stay frozen and silently stop following its transcript, which is a worse failure than
    /// serving it uncached.
    pub fn thaw(&self) {
        super::lock_recover(&self.inner).frozen = false;
    }

    /// The committed `Bv` table as the caller's own vector — the already-decoded prefix a
    /// re-admission hands back to a rebuilt session instead of reading it off disk again (#109).
    /// O(N) clones of a locator or an `Arc`, never of block content.
    pub fn committed_bvs(&self) -> Vec<S::Bv> {
        super::lock_recover(&self.inner)
            .follower
            .committed()
            .to_vec()
    }

    /// The current session epoch (bumped on reset).
    pub fn epoch(&self) -> u64 {
        super::lock_recover(&self.inner).epoch
    }

    /// The current provisional generation (bumped on commit or back-patch).
    pub fn provisional_gen(&self) -> u64 {
        super::lock_recover(&self.inner).provisional_gen
    }

    /// Whether a panic has poisoned this session's inner lock — its state may be torn mid-
    /// update, so the owner should DROP it and materialize a fresh session (a client keeps its
    /// settled part where that is the same, #s1444). Every accessor here already
    /// recovers the guard (no PoisonError cascade); this signal is how the state itself gets
    /// replaced rather than served torn.
    pub fn poisoned(&self) -> bool {
        self.inner.is_poisoned()
    }
}

/// A [`BlockStore`] whose backing survives the process (#96 §8.3) — what a durable cache needs
/// from a frontend's store that a construction closure cannot express, because both calls happen
/// *during* a load.
///
/// It replaces the retired `PersistentStore`. `hibernate_state`/`restore_state` are gone rather
/// than ported: they parked a render continuation across hibernation, and #96 §4.3 settles that
/// no presentation state is persisted at all — a continuation is **derived** from the restored
/// prefix instead, which cannot go stale against it.
pub trait DurableStore: BlockStore + Sized {
    /// Reload the committed `Bv`s **from byte `at` onward** — the ONE frontend-specific step in
    /// the load (§6.2). HTML scans its record log for locators; the TUI decodes serialized blocks.
    ///
    /// `at` is what makes a re-admission cheap (#109): a caller that already holds the blocks
    /// occupying the first `at` bytes — a resident session's own
    /// [`backing_len`](Self::backing_len) — gets back only what follows, and pays nothing per
    /// block it already has. Decoding is the expensive half of a resume (23 MB of records for a
    /// 107 MB transcript), so **reading from the middle is the difference between a resume that
    /// costs O(session) and one that costs O(what a peer appended)**.
    ///
    /// `at` must be a record boundary; an `at` past the end of the backing yields nothing rather
    /// than extending the file. Neither is a licence to skip the caller's own check that the
    /// prefix is still ITS prefix — only the caller knows that (see
    /// [`Backing::Retained`](super::admit::Backing::Retained)).
    fn load_from(&mut self, at: u64) -> std::io::Result<Vec<Self::Bv>>;

    /// The whole backing, from byte 0.
    fn load(&mut self) -> std::io::Result<Vec<Self::Bv>> {
        self.load_from(0)
    }

    /// Bytes this store has written — the **witness** a re-admission compares against the file on
    /// disk (#109). A [`quiesce`](SharedSession::quiesce)d session cannot change it, so "the
    /// backing is still exactly this long" is the whole test for "nobody has written this entry
    /// since we let go", and it costs one `stat`.
    fn backing_len(&self) -> u64;

    /// A number for the first `len` bytes of the backing, to compare within this process: the same
    /// for the same bytes. `None` where there are fewer, or for a store whose blocks no page holds.
    fn digest(&self, _len: u64) -> Option<u64> {
        None
    }

    /// Adopt a restored prefix of exactly `n` committed blocks whose header is `meta`.
    ///
    /// Two things happen together because they are one event. The backing is cut to `n` (I6) —
    /// not optional, since HTML serves committed bytes as one range to EOF and orphaned bytes
    /// are read as garbage — and any render continuation the store derives from the prefix is
    /// seeded from it. Splitting them would let a continuation count blocks the truncation
    /// just removed.
    fn adopt(&mut self, n: usize, meta: &SessionMeta) -> std::io::Result<()>;
}

impl<S: DurableStore> SharedSession<S> {
    /// This session, not folded yet, in the place of one last `served` so, whose log was as
    /// `before` says (#s1444). It gets an epoch no session had, so that a page drops what it holds;
    /// but the old one again where its first fold draws all of that log again. A new one each
    /// time would have a page draw a whole session again at every look, once a minute from a
    /// hidden tab, where each start is a cold one: with `--no-cache`, and in a session's first turn.
    pub(crate) fn after(self, served: Option<super::Served>, before: &super::Before) -> Self {
        let Some(served) = served else {
            let first = super::admit::first_epoch(super::lock_recover(&self.inner).follower.path());
            return self.under(first);
        };
        let mut new = self.under(super::admit::new_epoch());
        // A log with fewer blocks than were served was cut or lost, and so tells nothing; nor does
        // one begun by a process that ended before it knew its number (0).
        let known = served.epoch > 0 && before.committed >= served.committed;
        let log = before.log.filter(|_| known);
        let inner = new.inner.get_mut().unwrap_or_else(|e| e.into_inner());
        inner.replaces = log.map(|(len, digest)| Replaced {
            epoch: served.epoch,
            len,
            digest,
            read: S::digest,
        });
        new
    }

    /// A session restored from a durable cache (#96 §6.3): an ordinary live follower whose
    /// accumulator is rebuilt from the record stream and whose reader starts at
    /// `resume.replay_from`, so the bytes below it are never re-read.
    ///
    /// A resumed session is not a new epoch: it is the same session continuing, under the epoch its
    /// entry names (`under`), and a client that kept its cursor across the restart stays caught
    /// up: with the settled part always, with the open turn where that is unchanged since it was
    /// taken up (`open_turn_gen`). Else it is sent the open turn once more.
    pub fn resume(
        agent: Agent,
        path: &Path,
        store: S,
        committed: Vec<S::Bv>,
        mm: crate::engine::meta_stream::MaterializedMeta,
        resume: &crate::engine::meta_stream::Resume,
    ) -> Self {
        Self::from_follower(FollowParser::resume(
            claude_replay_core::adapter(agent),
            path,
            store,
            committed,
            mm,
            resume,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Convert a full snapshot at the test boundary to check the streaming fingerprint against
    // the same exposed fields, including a nonzero committed prefix.
    fn answer_meta_gen_full(readings: &crate::engine::session::AnswerReadings) -> u64 {
        use crate::engine::session::StreamingAnswerReadings;
        answer_meta_gen(&StreamingAnswerReadings {
            committed_turns: readings.committed_turns,
            turns: readings
                .turns
                .iter()
                .skip(readings.committed_turns)
                .cloned()
                .collect(),
            totals: readings.totals.clone(),
            last: readings.last.clone(),
        })
    }

    #[test]
    fn answer_revision_covers_exposed_fields_and_is_js_safe() {
        use crate::engine::session::{AnswerReadings, AnswerSpeed, AnswerTotals, LastAnswer};
        let answer_meta_gen = answer_meta_gen_full;

        assert_eq!(answer_meta_gen(&AnswerReadings::default()), 0);
        let readings = AnswerReadings {
            turns: vec![
                None,
                Some(AnswerSpeed {
                    tok: 100,
                    ms: 2000,
                    n: 1,
                    model: "model-a".into(),
                }),
            ],
            committed_turns: 1,
            totals: [(
                "model-a".into(),
                AnswerTotals {
                    tok: 100,
                    ms: 2000,
                    n: 1,
                },
            )]
            .into(),
            last: Some(LastAnswer {
                model: "model-a".into(),
                tok: 100,
                ms: 2000,
                last: 10.0,
            }),
        };
        let baseline = answer_meta_gen(&readings);
        assert_eq!(
            baseline, 102_193_497_152_475,
            "the full-snapshot fingerprint is unchanged"
        );
        assert!((1..=MAX_SAFE_META_GEN).contains(&baseline));
        assert_eq!(baseline, answer_meta_gen(&readings.clone()));

        // One changed exposed field at a time, including the turn index and each list's model.
        for field in 0..12 {
            let mut changed = readings.clone();
            match field {
                0 => {
                    let speed = changed.turns[1].take();
                    changed.turns.push(speed);
                }
                1 => changed.turns[1].as_mut().unwrap().tok += 1,
                2 => changed.turns[1].as_mut().unwrap().ms += 1,
                3 => changed.turns[1].as_mut().unwrap().n += 1,
                4 => changed.turns[1].as_mut().unwrap().model.push('b'),
                5 => {
                    let value = changed.totals.remove("model-a").unwrap();
                    changed.totals.insert("model-b".into(), value);
                }
                6 => changed.totals.get_mut("model-a").unwrap().tok += 1,
                7 => changed.totals.get_mut("model-a").unwrap().ms += 1,
                8 => changed.totals.get_mut("model-a").unwrap().n += 1,
                9 => changed.last.as_mut().unwrap().model.push('b'),
                10 => changed.last.as_mut().unwrap().tok += 1,
                11 => changed.last.as_mut().unwrap().ms += 1,
                _ => unreachable!(),
            }
            let revision = answer_meta_gen(&changed);
            assert_ne!(revision, baseline, "field {field}");
            assert!((1..=MAX_SAFE_META_GEN).contains(&revision));
        }

        let mut unexposed = readings.clone();
        unexposed.turns[0] = readings.turns[1].clone(); // committed turns are not in meta
        unexposed.last.as_mut().unwrap().last = 11.0; // timestamp is not exposed
        unexposed
            .totals
            .insert("ignored".into(), AnswerTotals::default());
        assert_eq!(answer_meta_gen(&unexposed), baseline);

        // Adjacent variable-length strings cannot be confused with a different split.
        let mut a = AnswerReadings::default();
        let speed = |model: &str| {
            Some(AnswerSpeed {
                tok: 1,
                ms: 1,
                n: 1,
                model: model.into(),
            })
        };
        a.turns = vec![speed("ab"), speed("c")];
        let mut b = a.clone();
        b.turns = vec![speed("a"), speed("bc")];
        assert_ne!(answer_meta_gen(&a), answer_meta_gen(&b));
    }

    // This store's durable backing is unnecessary for testing a restored follower's initial state.
    impl DurableStore for InMemoryStore {
        fn load_from(&mut self, _at: u64) -> std::io::Result<Vec<Block>> {
            Ok(Vec::new())
        }
        fn backing_len(&self) -> u64 {
            0
        }
        fn adopt(&mut self, _n: usize, _meta: &SessionMeta) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn restored_session_starts_with_its_current_answer_revision() {
        use crate::engine::meta_stream::{MaterializedMeta, Resume};
        use crate::engine::session::{AnswerReadings, AnswerTotals, LastAnswer};

        let path = tmp();
        std::fs::write(&path, "").unwrap();
        let totals = [(
            "model-a".into(),
            AnswerTotals {
                tok: 100,
                ms: 2000,
                n: 1,
            },
        )]
        .into();
        let last = Some(LastAnswer {
            model: "model-a".into(),
            tok: 100,
            ms: 2000,
            last: 10.0,
        });
        let mm = MaterializedMeta {
            answer_totals: totals,
            last_answer: last,
            ..Default::default()
        };
        let expected = answer_meta_gen_full(&AnswerReadings {
            totals: mm.answer_totals.clone(),
            last: mm.last_answer.clone(),
            ..Default::default()
        });
        let resume = Resume {
            id: 0,
            replay_from: 0,
            prev_ts: None,
            pending_ts: None,
            pre: serde_json::Value::Null,
            metrics_state: serde_json::Value::Null,
            window: None,
        };
        let ss = SharedSession::resume(Agent::CODEX, &path, InMemoryStore, Vec::new(), mm, &resume);
        assert_ne!(expected, 0);
        assert_eq!(ss.counters_with_meta().4, expected, "before the first fold");
        assert!(!ss.advance().unwrap());
        assert_eq!(
            ss.meta_gen(),
            expected,
            "an idle advance retains the restored revision"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn answer_revision_tracks_poll_view_advance_and_reset() {
        use crate::engine::session::ArcStore;
        let path = tmp();
        append(&path, concat!(
            "{\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-example\"}}\n",
            "{\"timestamp\":\"2026-10-30T10:00:00Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"go\"}]}}\n",
            "{\"timestamp\":\"2026-10-30T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"done\"}]}}\n",
            "{\"timestamp\":\"2026-10-30T10:00:02Z\",\"type\":\"token_usage_record\",\"payload\":{\"response_id\":\"r\"}}\n",
            "{\"timestamp\":\"2026-10-30T10:00:03Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":10,\"output_tokens\":100},\"total_token_usage\":{\"input_tokens\":10,\"output_tokens\":100}}}}\n",
        ));
        let view = SharedSession::with_store(Agent::CODEX, &path, ArcStore);
        assert_eq!(view.meta_gen(), 0);
        assert!(view.poll_view().unwrap().is_some());
        let first = view.meta_gen();
        assert_ne!(first, 0);
        let cold = SharedSession::open(Agent::CODEX, &path);
        cold.advance().unwrap();
        assert_eq!(
            cold.meta_gen(),
            first,
            "poll_view and advance expose the same readings"
        );
        std::fs::write(&path, "").unwrap();
        assert!(view.poll_view().unwrap().is_some());
        assert_eq!(
            view.meta_gen(),
            0,
            "a reset to empty readings clears the revision"
        );
        let _ = std::fs::remove_file(path);
    }

    fn tmp() -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "cr-shared-{}-{}.jsonl",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn append(path: &PathBuf, s: &str) {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        f.write_all(s.as_bytes()).unwrap();
    }

    // A single open turn: user "go", then a tool_use, then its tool_result (back-patch), then
    // assistant text — then a *second* user turn that commits the first.
    const USER1: &str = "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"go\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n";
    const TOOL: &str = "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"b1\",\"name\":\"Bash\",\"input\":{\"command\":\"ls\"}}]},\"timestamp\":\"2026-07-26T10:00:01Z\"}\n";
    const RESULT: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"b1\",\"content\":\"out\"}]},\"timestamp\":\"2026-07-26T10:00:02Z\"}\n";
    const TEXT: &str = "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}]},\"timestamp\":\"2026-07-26T10:00:03Z\"}\n";
    const USER2: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"next\"}]},\"timestamp\":\"2026-07-26T10:00:04Z\"}\n";

    /// The gen/epoch transitions §9a prescribes: append leaves `gen` unchanged, an in-place
    /// back-patch bumps it, a commit bumps it, and a truncation bumps `epoch`.
    // Test-only view of the committed count (the state lives behind the Mutex now).
    fn committed_len(ss: &SharedSession) -> usize {
        crate::cache::lock_recover(&ss.inner)
            .follower
            .committed_len()
    }

    /// #s1442: whatever the open turn is drawn from moves the number it starts at, and so does what
    /// is settled before it. Nothing else does, or a page back on a quiet session is sent it again.
    #[test]
    fn an_open_turn_is_numbered_by_what_it_is_drawn_from() {
        let path = tmp();
        append(&path, USER1);
        append(&path, TOOL);
        let turn = |change: &dyn Fn(&mut crate::engine::StreamRead)| {
            let ss = SharedSession::open(Agent::CLAUDE, &path);
            assert!(ss.advance().unwrap());
            let mut turn = ss.inner.lock().unwrap().follower.open_read();
            change(&mut turn);
            open_turn_gen(&turn)
        };
        let same = turn(&|_| {});
        assert_eq!(same, turn(&|_| {}), "read again");
        assert_eq!(same, turn(&|t| t.meta = Default::default()), "its header");
        let others = [
            same,
            turn(&|t| t.n_committed += 1),
            turn(&|t| drop(t.provisional.pop())),
            turn(&|t| t.user_times.push(None)),
            turn(&|t| t.turn_durations[0] = Some(7)),
        ];
        let all: std::collections::HashSet<u64> = others.into();
        assert_eq!(all.len(), others.len(), "{others:?}");
    }

    #[test]
    fn gen_and_epoch_track_append_backpatch_commit_reset() {
        let path = tmp();
        let ss = SharedSession::open(Agent::CLAUDE, &path);
        assert_eq!((ss.epoch(), ss.provisional_gen()), (1, 0));

        // Open the turn (append only) — no gen bump.
        append(&path, USER1);
        assert!(ss.advance().unwrap());
        let g0 = ss.provisional_gen(); // the first tick's: the open turn's own fingerprint
        assert!(
            g0 > 0 && g0 < 1 << 52,
            "{g0}: a number JavaScript holds exactly"
        );
        append(&path, TOOL);
        assert!(ss.advance().unwrap());
        assert_eq!(ss.provisional_gen(), g0, "pure appends don't bump gen");
        assert_eq!(committed_len(&ss), 0, "turn still open");

        // tool_result back-patches the already-emitted ToolUse ⇒ gen bumps.
        append(&path, RESULT);
        assert!(ss.advance().unwrap());
        assert_eq!(ss.provisional_gen(), g0 + 1, "back-patch bumps gen");

        // More append ⇒ no bump.
        append(&path, TEXT);
        assert!(ss.advance().unwrap());
        assert_eq!(
            ss.provisional_gen(),
            g0 + 1,
            "append after back-patch: no bump"
        );

        // A second user turn commits the first ⇒ committed grows, gen bumps.
        append(&path, USER2);
        assert!(ss.advance().unwrap());
        assert_eq!(ss.provisional_gen(), g0 + 2, "commit bumps gen");
        assert!(committed_len(&ss) > 0, "turn 1 committed");
        assert_eq!(ss.epoch(), 1, "no reset yet");

        // Idle tick: nothing advances, counters unchanged.
        assert!(!ss.advance().unwrap());
        assert_eq!((ss.epoch(), ss.provisional_gen()), (1, g0 + 2));

        // Truncate/rewrite ⇒ reset ⇒ epoch bumps.
        std::fs::write(&path, USER1).unwrap();
        assert!(ss.advance().unwrap());
        assert_eq!(ss.epoch(), 2, "reset bumps epoch");

        let _ = std::fs::remove_file(&path);
    }

    /// `pull` semantics end-to-end: a fresh (epoch-0) cursor resyncs; a same-gen re-pull is idle;
    /// a stale-gen cursor after a back-patch gets the whole provisional (from 0); a commit advances
    /// `committed_from` and resets the provisional.
    #[test]
    fn pull_serves_resync_append_backpatch_and_commit() {
        let path = tmp();
        let ss = SharedSession::open(Agent::CLAUDE, &path);
        append(&path, USER1);
        append(&path, TOOL);
        ss.advance().unwrap();

        // Fresh client (default cursor, epoch 0) ⇒ full resync.
        let r = ss.pull(Cursor::default());
        assert_eq!(r.epoch, 1);
        assert_eq!(r.committed_from, 0);
        assert_eq!(r.provisional_from, 0);
        assert!(r.committed.is_empty(), "turn still open ⇒ no committed");
        let prov_len = r.provisional.len();
        assert!(prov_len >= 2, "user + tool_use resident");
        let c = r.next_cursor();

        // Re-pull with the up-to-date cursor, nothing changed ⇒ idle.
        assert!(ss.pull(c).is_idle());

        // Back-patch: the tool_result fills the ToolUse ⇒ gen bumps ⇒ the stale-gen cursor gets the
        // whole provisional resent from 0 (content-blind client just replaces its provisional zone).
        append(&path, RESULT);
        ss.advance().unwrap();
        let r = ss.pull(c);
        assert!(r.committed.is_empty());
        assert_eq!(
            r.provisional_from, 0,
            "gen changed ⇒ resend whole provisional"
        );
        assert_eq!(r.provisional.len(), prov_len, "same blocks, now patched");
        let c = r.next_cursor();

        // Commit: a second user turn ⇒ committed grows, provisional resets to the new open turn.
        append(&path, TEXT);
        append(&path, USER2);
        ss.advance().unwrap();
        let r = ss.pull(c);
        assert!(!r.committed.is_empty(), "turn 1 delivered as committed");
        assert_eq!(r.committed_from, 0, "client had no committed yet");
        assert_eq!(r.provisional_from, 0, "provisional reset on commit");

        let _ = std::fs::remove_file(&path);
    }

    /// `pull_delta` returns delta-sized render inputs: after a commit, `committed_delta` is
    /// exactly `committed[rendered..]` (not the whole prefix); `reset` fires iff the caller's
    /// epoch is stale; `user_times` stays whole-session; and the maintained `meta` matches the
    /// full tail (a provisional tool call counts immediately).
    #[test]
    fn pull_delta_returns_the_unrendered_tail_and_maintained_meta() {
        let path = tmp();
        let ss = SharedSession::open(Agent::CLAUDE, &path);
        append(&path, USER1);
        append(&path, TOOL);
        ss.advance().unwrap();

        // Open turn only: nothing committed, provisional carries the turn, meta counts the
        // in-flight tool call immediately (the header matches the tail, not just committed).
        let d = ss.pull_delta(ss.epoch(), 0);
        assert!(!d.reset, "same epoch");
        assert_eq!(d.n_committed, 0);
        assert!(d.committed_delta.is_empty());
        assert!(!d.provisional.is_empty());
        assert_eq!(d.meta.turns, 1);
        assert_eq!(d.meta.tools, 1, "provisional ToolUse counts in the header");

        // Commit turn 1 (a second user turn): the caller has rendered 0 committed blocks, so the
        // delta is the whole (small) committed prefix; a caller that already rendered k gets
        // committed[k..] only.
        append(&path, RESULT);
        append(&path, TEXT);
        append(&path, USER2);
        ss.advance().unwrap();
        let d = ss.pull_delta(ss.epoch(), 0);
        let n = d.n_committed;
        assert!(n > 0, "turn 1 committed");
        assert_eq!(d.committed_delta.len(), n);
        assert_eq!(d.meta.turns, 2);
        let d2 = ss.pull_delta(ss.epoch(), n);
        assert!(
            d2.committed_delta.is_empty(),
            "already-rendered prefix is not re-read"
        );
        assert_eq!(
            d2.user_times.len(),
            2,
            "user_times stays whole-session (the renderer indexes it by turn)"
        );

        // Stale epoch (e.g. after a truncation): reset + the full committed range.
        std::fs::write(&path, USER1).unwrap();
        ss.advance().unwrap();
        let d3 = ss.pull_delta(1, n);
        assert!(d3.reset, "epoch moved past the caller's");
        assert_eq!(
            d3.committed_delta.len(),
            d3.n_committed,
            "reset serves committed from 0"
        );
        assert_eq!(d3.meta.turns, 1, "meta rebuilt for the new file");

        let _ = std::fs::remove_file(&path);
    }

    /// A tier-b-backed `SharedSession` (committed content in the store's on-disk backing, never
    /// resident) must serve **byte-identical** pull output to the in-memory default — the wire
    /// reply, the delta blocks (decoded back off disk), and the maintained header — across the
    /// whole protocol: append, back-patch, commit, and a truncation reset (which also resets the
    /// backing).
    #[test]
    fn tier_b_backed_shared_session_serves_identical_pulls() {
        use crate::engine::tier_b::TierBStore;
        let path = tmp();
        let backing =
            std::env::temp_dir().join(format!("cr-shared-tb-{}.blocks", std::process::id()));
        let _ = std::fs::remove_file(&backing);
        let mem = SharedSession::open(Agent::CLAUDE, &path);
        let tb = SharedSession::with_store(
            Agent::CLAUDE,
            &path,
            TierBStore::file(&backing).expect("create backing"),
        );

        let (mut cm, mut ct) = (Cursor::default(), Cursor::default());
        for chunk in [USER1, TOOL, RESULT, TEXT, USER2] {
            append(&path, chunk);
            mem.advance().unwrap();
            tb.advance().unwrap();
            let (rm, rt) = (mem.pull(cm), tb.pull(ct));
            assert_eq!(rm, rt, "wire replies identical after {chunk:.20}");
            cm = rm.next_cursor();
            ct = rt.next_cursor();
            // A caught-up cursor equals the session's end_cursor, whose pull is idle.
            assert_eq!(cm, mem.end_cursor());
            assert!(mem.pull(mem.end_cursor()).is_idle());
            let (dm, dt) = (mem.pull_delta(mem.epoch(), 0), tb.pull_delta(tb.epoch(), 0));
            assert_eq!(
                format!("{:?}", dm.committed_delta),
                format!("{:?}", dt.committed_delta),
                "committed delta decodes off disk identically"
            );
            assert_eq!(dm.meta, dt.meta, "maintained header identical");
        }

        // Truncation: the accumulator resets and the tier-b backing resets with it.
        std::fs::write(&path, USER1).unwrap();
        mem.advance().unwrap();
        tb.advance().unwrap();
        assert_eq!(mem.pull(cm), tb.pull(ct), "post-reset resync identical");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&backing);
    }

    /// Poison resilience (#56): a panic on one request thread while holding the inner lock must
    /// not brick the session — every accessor recovers the guard (no PoisonError cascade), and
    /// `poisoned()` reports the state as suspect so the owner swaps in a fresh session (the
    /// server's stale/poison branch).
    #[test]
    fn poisoned_session_keeps_answering_and_reports_itself() {
        use std::sync::Arc;
        let path = tmp();
        append(&path, USER1);
        let ss = Arc::new(SharedSession::open(Agent::CLAUDE, &path));
        ss.advance().unwrap();
        assert!(!ss.poisoned());

        // Poison the inner lock: a scoped thread panics while holding it.
        let poisoner = {
            let ss = Arc::clone(&ss);
            std::thread::spawn(move || {
                let _g = crate::cache::lock_recover(&ss.inner);
                panic!("simulated fold panic");
            })
        };
        assert!(poisoner.join().is_err(), "the panic happened");
        assert!(ss.poisoned(), "lock reports poisoned");

        // Every accessor still answers instead of cascading PoisonError panics.
        let _ = ss.counters();
        let _ = ss.epoch();
        let r = ss.pull(Cursor::default());
        assert_eq!(r.epoch, 1, "still serving (state pre-panic was consistent)");
        let _ = ss.pull_delta(1, 0);
        let _ = std::fs::remove_file(&path);
    }

    /// The `Arc` sharing the concurrency wrapper exists for: many client threads hold the same
    /// `Arc<SharedSession>` and pull concurrently while another advances the tail — no data race,
    /// no deadlock, and every reply is internally consistent (a self-describing cursor round-trip).
    #[test]
    fn arc_shared_across_threads_concurrent_pull_and_advance() {
        use std::sync::Arc;
        let path = tmp();
        std::fs::write(&path, USER1).unwrap();
        let ss = Arc::new(SharedSession::open(Agent::CLAUDE, &path));
        ss.advance().unwrap();

        let writer = {
            let ss = Arc::clone(&ss);
            let path = path.clone();
            std::thread::spawn(move || {
                for chunk in [TOOL, RESULT, TEXT, USER2] {
                    append(&path, chunk);
                    ss.advance().unwrap();
                }
            })
        };
        let readers: Vec<_> = (0..4)
            .map(|_| {
                let ss = Arc::clone(&ss);
                std::thread::spawn(move || {
                    let mut c = Cursor::default();
                    for _ in 0..50 {
                        let r = ss.pull(c);
                        // The reply's own next_cursor must be a valid position to pull again.
                        c = r.next_cursor();
                    }
                    c
                })
            })
            .collect();
        writer.join().unwrap();
        for r in readers {
            let c = r.join().unwrap();
            // Every reader ended holding this session's current epoch (it resynced past the start).
            assert_eq!(c.epoch, ss.epoch());
        }
        let _ = std::fs::remove_file(&path);
    }
}
