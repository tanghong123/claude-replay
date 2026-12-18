//! **The cost ledger**: every session's equivalent-API cost, fold-free and machine-wide.
//!
//! The rail used to read cost from the durable entry's meta stream — which exists only for
//! sessions someone VISITED (§3: the entry is written by serving, never by a sweep). Cost
//! gated on visits under-reported brutally: on one audited project the rail showed $121 of
//! an actual $2,421 (5%), because 551 of 556 sessions had never been opened.
//!
//! This ledger prices transcripts DIRECTLY, through the engine's resumable metrics fold
//! (#14, `MetricsFold`): a bounded line scan that folds only `token_count`-class records —
//! no blocks, no shaping, no durable entry — and stops at a serializable cursor. That is
//! why this does not violate R7 ("no fold on the index path"): R7 bans the BLOCK fold,
//! whose cost is proportional to a transcript's full content; the metrics fold reads each
//! byte once ever, and a cursor makes every later cycle's cost proportional to what was
//! APPENDED. Measured cold: 837 files / 1.45 GB in ~3 s — and the per-cycle byte budget
//! below spreads even that over a few scan cycles rather than stalling the first paint.
//!
//! Pricing goes through the adapter's accumulator `finish()`, so the attribution rules
//! live in ONE place: usage a rollout reports before naming a model is claimed by the
//! first model named (#16) — the monitor no longer re-derives cost from raw per-model
//! maps with its own, subtly different rules (the blank-model bucket priced as $0).
//!
//! Cursors persist at the monitor's OWN root (`<cache_root>/costs/<stem>.json` — R5), so
//! a restart resumes instead of re-reading the store.

use claude_replay_core::{adapter, Agent, CursorReject, FoldStart, MetricsCursor, MetricsFold};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Fresh bytes one slice of the index's own pricing folds, across all sessions, with the
/// index's state locked (#s1111): a read that arrives meanwhile waits for that slice. A slice
/// may run longer only for a snapshot transcript larger than this, which it begins only as its
/// first fold ([`Snapshots::Whole`]).
///
/// A ledger prices a whole store again after each release that moves the price catalog or
/// `FOLD_VERSION` ([`ledger_version`]), and a new monitor prices it the first time. Until
/// #s1111 a READ did it, 256 MB at a time, and only reads moved it on: on diablo the first 21
/// reads of a cold ledger took 0.8-2.1 s each, against 22-45 ms warm. A read now folds
/// [`READ_COST_BYTES`] and the index prices on between reads, a slice at a time, until nothing is
/// left (docs/notes/cost.md).
pub(crate) const COST_BUDGET_BYTES: u64 = 32 * 1024 * 1024;

/// Fresh bytes one READ's cost pass folds (#s1111): what a growing session appended since the
/// last read, and a small store's whole first pricing, fit in it; the rest of a store waits for
/// the index's own slices ([`COST_BUDGET_BYTES`]).
pub(crate) const READ_COST_BYTES: u64 = 8 * 1024 * 1024;

/// Which snapshot transcripts (an agent's that rewrites its transcript whole, so a cut fold
/// cannot be resumed) a pass may begin to fold (#s1111). Either way a snapshot that is begun is
/// folded to its end, since a cut one prices nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Snapshots {
    /// Only one that fits in what is left of the allowance: a read's pass, which must stay short.
    Fitting,
    /// One that fits, or a larger one as the pass's first fold: the index's own slices, so a
    /// snapshot larger than any allowance is still priced, and a slice holds at most one.
    Whole,
}

/// The ledger's own JSON-shape version — bumped when the entry's fields change, and equally
/// when the same fold starts producing a DIFFERENT `cost` for the same bytes. v2 priced
/// credit-billed Qoder sessions from `usage.credits` (design/qoder-credits-usd.md). v3 invalidated
/// token-priced entries after the model catalog moved from approximate family rates to exact
/// four-tier rates. v4 stops treating a zero-token model bucket as a priced `$0.00` result. v5
/// records whether the persisted cursor reached EOF and uses nanosecond mtimes, so a restart can
/// distinguish an authoritative fully-unpriced prefix from an unfinished one and invalidate
/// same-size rewrites instead of serving stale prices. v6 retains that authoritative unpriced
/// prefix while a later append is only partly folded, including across another restart.
/// Without these bumps, the len/mtime fast path would serve stale costs forever for transcripts
/// already scanned — the v8 lesson spelled out in [`ledger_version`], one layer up.
const LEDGER_SHAPE: u32 = 6;

/// The persisted entry's full version: the shape crossed with the engine's
/// `FOLD_VERSION`, so a FOLD-BEHAVIOR bump invalidates priced state exactly like it
/// invalidates durable meta streams. The v8 lesson: v1.70.0 halved the Claude fold, and
/// a shape-only version resumed every entry's inflated totals forever — the cursor
/// CARRIES them, `restore` accepts them by design (legacy-cursor compat), and the
/// size/mtime fast path never re-folds an idle transcript, so nothing ever corrected.
/// A mismatch is a cold re-fold, never an error (a ledger entry is a cache).
///
/// And the price CATALOG's fingerprint rides in it too (#278): an entry persists dollars, so a price
/// added or changed in `pricing.json` must re-price it. Without it, every Opus 5.5 session the ledger
/// had priced as a lower bound kept its `≥$x` after the model was priced — an idle transcript never
/// changes size, so the fast path never re-folded it. The daily review (#276) queues price changes
/// as ordinary work now, so this has to follow the catalog by itself, not by a remembered bump.
fn ledger_version() -> u64 {
    (u64::from(LEDGER_SHAPE) << 48)
        | (u64::from(claude_replay_core::metrics::PRICING_FINGERPRINT) << 16)
        | u64::from(claude_replay_core::engine::meta_stream::FOLD_VERSION)
}

/// One folded transcript's pricing result. `known_usd` is absent only when every token-bearing
/// model was unpriced; `partial` distinguishes that explicit state from a transcript with no usage.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CostSummary {
    pub(crate) known_usd: Option<f64>,
    pub(crate) partial: bool,
}

impl CostSummary {
    fn from_parts(known_usd: Option<f64>, partial: bool) -> Option<Self> {
        (known_usd.is_some() || partial).then_some(Self { known_usd, partial })
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.known_usd = match (self.known_usd, other.known_usd) {
            (Some(a), Some(b)) => Some(a + b),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        self.partial |= other.partial;
    }
}

/// A ledger refresh either has no authoritative replacement yet, invalidates a stale display, or
/// replaces the row's state. `Replace(None)` is deliberate: a completed fold found no usage and
/// must clear an older cost. `Invalidate` only says that prior bytes were rewritten or truncated;
/// unlike `Replace(None)`, it makes no claim about whether the new source contains usage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CostUpdate {
    Keep,
    Invalidate,
    Replace(Option<CostSummary>),
}

impl CostUpdate {
    fn cached(entry: Option<&Entry>, file_len: u64, file_mtime: Option<u64>) -> Self {
        let Some(entry) = entry else {
            return Self::Keep;
        };
        if entry.len > file_len || (entry.len == file_len && entry.mtime != file_mtime) {
            return Self::Invalidate;
        }
        if entry.len == file_len {
            return Self::Replace(entry.summary());
        }

        if entry.complete {
            // This prefix was authoritative before the append. Preserve an explicit unpriced state
            // across restart/zero-budget cycles; a known price becomes a lower bound because the
            // unread suffix may still add unpriced usage. A formerly usage-free prefix has no cost
            // state worth retaining while the appended bytes remain unread.
            return match entry.summary() {
                Some(mut summary) => {
                    summary.partial = true;
                    Self::Replace(Some(summary))
                }
                None => Self::Invalidate,
            };
        }

        match entry.cost {
            // A known subtotal from an unfinished fold is a lower bound even when every model
            // observed so far was priced: the unread suffix may still add unpriced usage.
            Some(known) => Self::Replace(Some(CostSummary {
                known_usd: Some(known),
                partial: true,
            })),
            // A previous EOF already proved an all-unpriced prefix. A partial append cannot revoke
            // that fact, so retain it across persistence until the suffix establishes more.
            None if entry.publish_unpriced => Self::Replace(Some(CostSummary {
                known_usd: None,
                partial: true,
            })),
            // A cold unfinished prefix with no known subtotal proves neither no usage nor a wholly
            // unpriced transcript. Keep the row until the cursor reaches a stronger state.
            None => Self::Keep,
        }
    }
}

/// One transcript's priced state: what the fold said last time, and where it stopped.
#[derive(Clone)]
struct Entry {
    /// Transcript size and mtime at the last fold — the no-op fast path: a file that
    /// did not move costs one `stat`.
    len: u64,
    mtime: Option<u64>,
    /// Whether `len` was EOF rather than a budget boundary. This makes an explicit fully-unpriced
    /// result distinguishable from an unfinished all-unpriced prefix after a restart.
    complete: bool,
    /// An earlier EOF proved a fully-unpriced prefix which remains true while an append is only
    /// partly folded. Unlike a cold unfinished prefix, this state is safe to publish after restart.
    publish_unpriced: bool,
    cost: Option<f64>,
    /// Some models in the mix were unpriced — the cost is a `≥` lower bound.
    partial: bool,
    cursor: Option<MetricsCursor>,
}

impl Entry {
    fn summary(&self) -> Option<CostSummary> {
        CostSummary::from_parts(self.cost, self.partial)
    }
}

pub struct CostLedger {
    /// `<cache_root>/costs` — the monitor's own root (R5), beside `html/` and
    /// `ignored.json`.
    dir: PathBuf,
    entries: HashMap<String, Entry>,
    /// Stems whose disk entry was already looked for — a missing file must not be
    /// re-stat'ed every cycle.
    probed: std::collections::HashSet<String>,
    /// Whether a fold was cut or put off for lack of allowance since [`CostLedger::take_left`]
    /// last asked (#s1111): what tells the index to price on.
    left: bool,
    /// Whether this pass has read any fresh bytes yet, so a slice begins a snapshot larger than
    /// what it has left only as its first fold (#s1111). [`CostLedger::take_left`] ends a pass.
    pass_read: bool,
    /// Snapshot transcripts folded whole at this length and modification time that came out torn
    /// (#s1111): folded again unchanged, they would tear the same way, so they wait for a change
    /// rather than costing every pass a whole fold.
    torn: HashMap<String, (u64, Option<u64>)>,
}

impl CostLedger {
    pub(crate) fn new(cache_root: &Path) -> Self {
        Self {
            dir: cache_root.join("costs"),
            entries: HashMap::new(),
            probed: std::collections::HashSet::new(),
            left: false,
            pass_read: false,
            torn: HashMap::new(),
        }
    }

    /// Ends a pass, and says whether a fold was cut or put off for lack of allowance in it
    /// (#s1111): a pass that ends with this `true` left a transcript only partly priced. A fold
    /// that stopped at a line it could not read is not counted, nor is a snapshot that tore or
    /// changed under its fold: another pass would not get further.
    pub(crate) fn take_left(&mut self) -> bool {
        self.pass_read = false;
        std::mem::take(&mut self.left)
    }

    /// [`CostLedger::cost_with`] as a read's pass asks it: a snapshot transcript is begun only
    /// when it fits in what is left ([`Snapshots::Fitting`]).
    #[cfg(test)]
    pub(crate) fn cost(&mut self, agent: Agent, path: &Path, budget: &mut u64) -> CostUpdate {
        self.cost_with(agent, path, budget, Snapshots::Fitting)
    }

    /// The equivalent-API cost of the transcript at `path`, folded incrementally. A returned
    /// summary may have no known dollar subtotal when every token-bearing model was unpriced.
    /// `Replace(None)` is the distinct, authoritative usage-free state; `Keep` means no fresh or
    /// cached answer is available yet. `budget` is the pass's remaining fresh-byte allowance: a
    /// fold that would read more than is left is cut at a line or put off, and a later pass picks
    /// it up ([`CostLedger::take_left`] says so). One fold may overshoot the remainder rather than
    /// starve forever behind one huge file. `snapshots` says which snapshot transcripts the pass
    /// may begin; one that is begun is folded to its end.
    pub(crate) fn cost_with(
        &mut self,
        agent: Agent,
        path: &Path,
        budget: &mut u64,
        snapshots: Snapshots,
    ) -> CostUpdate {
        let stem = stem_of(path);
        let snapshot = adapter(agent).rewrites_transcript();
        if !self.entries.contains_key(&stem) && self.probed.insert(stem.clone()) {
            if let Some(e) = load_entry(&self.dir.join(format!("{stem}.json"))) {
                self.entries.insert(stem.clone(), e);
            }
        }
        let Ok(meta) = std::fs::metadata(path) else {
            return CostUpdate::Keep;
        };
        // The JSONL's length, which a fold's offsets count (#s383): a compressed rollout's is its
        // decoded length, counted once and remembered, or `complete` would come early.
        let Ok(len) = claude_replay_core::source::len(path) else {
            return CostUpdate::Keep;
        };
        let mtime = epoch(meta.modified().ok());
        if let Some(e) = self.entries.get(&stem) {
            if e.len == len && e.mtime == mtime {
                return CostUpdate::Replace(e.summary());
            }
        }
        if snapshot && self.torn.get(&stem) == Some(&(len, mtime)) {
            // Folded whole at this very length and time, and torn: it waits for a change.
            return CostUpdate::Keep;
        }
        let cached = self.entries.get(&stem);
        // A snapshot is folded whole or not at all (#s1111): a cut one prices nothing and its
        // cursor cannot be resumed, so a read's pass, which must stay short, begins only one that
        // fits in what it has left, and the index's own slices begin a larger one too, as a
        // slice's first fold, so a slice holds at most one of those.
        let room = *budget > 0
            && (!snapshot || *budget >= len || (snapshots == Snapshots::Whole && !self.pass_read));
        if !room {
            self.left = true;
            if snapshot {
                // An exact refresh needs a complete pass. Leave the existing row in place
                // until this session receives its turn in the fresh-byte budget.
                return CostUpdate::Keep;
            }
            // A larger file is not proof of append: an atomically replaced transcript can be
            // longer too. Validate the parked cursor's CRC window before publishing any cached
            // prefix. This reads only the bounded witness window, not fresh transcript events.
            if let Some(entry) = cached.filter(|entry| entry.len < len) {
                let valid_prefix = entry
                    .cursor
                    .as_ref()
                    .and_then(|cursor| MetricsFold::open(adapter(agent), path, Some(cursor)).ok())
                    .is_some_and(|fold| {
                        fold.start() == FoldStart::Resumed && fold.offset() == entry.len
                    });
                if !valid_prefix {
                    return CostUpdate::Invalidate;
                }
            }
            // Nothing left this cycle — answer from the validated cache and continue next time.
            return CostUpdate::cached(cached, len, mtime);
        }

        let cursor = cached.and_then(|e| e.cursor.clone());
        let Ok(mut fold) = MetricsFold::open(adapter(agent), path, cursor.as_ref()) else {
            // Source facts changed but the replacement could not be opened. The old result is no
            // longer safe to display; a later cycle can establish the replacement state.
            return CostUpdate::Invalidate;
        };
        let source_rewritten =
            matches!(fold.start(), FoldStart::Cold(CursorReject::SourceRewritten));
        let resumed_from_unpriced = fold.start() == FoldStart::Resumed
            && cached.is_some_and(|entry| {
                entry.publish_unpriced || (entry.complete && entry.cost.is_none() && entry.partial)
            });
        // Fold under the cycle's remaining allowance, then STOP at a line boundary and bank
        // the cursor. `MetricsFold` is driven one event at a time and its cursor is valid
        // wherever it stands, so a transcript far bigger than any single cycle's budget makes
        // progress on EVERY cycle instead of being refused by it — which is what the cursor is
        // for.
        //
        // The rule this replaces asked whether the whole remaining file fit in the allowance
        // and answered "no" forever for a file bigger than the budget itself: a 319 MB session
        // went permanently unpriced the moment a `LEDGER_SHAPE` bump discarded its entry.
        //
        // A snapshot, once begun, runs to its end (#s1111): cut, it would price nothing.
        let from = fold.offset();
        let stop_at = if snapshot {
            u64::MAX
        } else {
            from.saturating_add(*budget)
        };
        let mut cut = false;
        while let Ok(Some(_)) = fold.next_event() {
            if fold.offset() >= stop_at {
                cut = true;
                break;
            }
        }
        let read = fold.offset();
        *budget = budget.saturating_sub(read.saturating_sub(from));
        self.pass_read |= read > from;
        let m = fold.metrics();
        let complete = read >= len;
        // Cut short of the end for lack of allowance: a later pass folds the rest. A fold that
        // ended at a line it could not read, or at a line still being written, is not.
        self.left |= cut && !complete;
        if snapshot
            && (!complete
                || std::fs::metadata(path).ok().is_none_or(|after| {
                    after.len() != meta.len() || after.modified().ok() != meta.modified().ok()
                }))
        {
            // A torn or changing snapshot cannot supersede a previously complete view. Nor is it
            // work left for the index's slices: a session rewriting its snapshot as it goes would
            // keep them going for as long as it runs. A changed one is tried again by the next
            // pass that has room; a torn one only once it changes.
            self.torn.insert(stem, (len, mtime));
            return CostUpdate::Keep;
        }
        if snapshot {
            self.torn.remove(&stem);
        }
        // `len` records HOW FAR THIS FILE IS FOLDED — the file's own length whenever the fold
        // reached EOF, which is the complete case and was every case before chunking. A
        // partial fold stores the offset it reached, so the no-op fast path (`e.len == len`)
        // correctly misses next cycle and the remaining bytes are folded then.
        let entry = Entry {
            len: read.min(len),
            mtime,
            complete,
            publish_unpriced: !complete && resumed_from_unpriced,
            cost: m.cost_usd,
            partial: m.cost_partial,
            cursor: fold.cursor().ok(),
        };
        save_entry(&self.dir.join(format!("{stem}.json")), &entry);
        let update = if complete {
            CostUpdate::Replace(entry.summary())
        } else {
            // The unread suffix can add either priced or unpriced usage. A known prefix is therefore
            // a lower bound; a prefix with no known subtotal is not yet an authoritative state.
            let provisional = CostUpdate::cached(Some(&entry), len, mtime);
            if source_rewritten && provisional == CostUpdate::Keep {
                // `Keep` would preserve the previous file's row value. Once the cursor witness has
                // proved replacement, clear that stale value until this new fold reaches a state it
                // can publish independently.
                CostUpdate::Invalidate
            } else {
                provisional
            }
        };
        self.entries.insert(stem, entry);
        update
    }
}

fn epoch(t: Option<SystemTime>) -> Option<u64> {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_nanos()).ok())
}

fn load_entry(path: &Path) -> Option<Entry> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    if v.get("v").and_then(Value::as_u64) != Some(ledger_version()) {
        return None;
    }
    Some(Entry {
        len: v.get("len").and_then(Value::as_u64)?,
        mtime: v.get("mtime").and_then(Value::as_u64),
        complete: v.get("complete").and_then(Value::as_bool)?,
        publish_unpriced: v.get("publish_unpriced").and_then(Value::as_bool)?,
        cost: v.get("cost").and_then(Value::as_f64),
        partial: v.get("partial").and_then(Value::as_bool).unwrap_or(false),
        cursor: v
            .get("cursor")
            .and_then(|c| serde_json::from_value(c.clone()).ok()),
    })
}

/// Best-effort persistence: a write failure leaves the in-memory entry authoritative for
/// this run — the next cold start re-folds, which is correct, just slower.
fn save_entry(path: &Path, e: &Entry) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let v = serde_json::json!({
        "v": ledger_version(),
        "len": e.len,
        "mtime": e.mtime,
        "complete": e.complete,
        "publish_unpriced": e.publish_unpriced,
        "cost": e.cost,
        "partial": e.partial,
        "cursor": e.cursor.as_ref().and_then(|c| serde_json::to_value(c).ok()),
    });
    let _ = std::fs::write(path, v.to_string());
}

/// A transcript's ledger key — its file stem, the same key the index rows use (one key for
/// a rollout in either form, #s383).
fn stem_of(path: &Path) -> String {
    claude_replay_core::discover::transcript_stem(path)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "cm-cost-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A Codex `token_count` line carrying CUMULATIVE usage.
    fn token_count(ts: &str, input: u64, cached: u64, out: u64) -> String {
        format!(
            "{{\"timestamp\":\"{ts}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{{\"input_tokens\":{input},\"cached_input_tokens\":{cached},\"output_tokens\":{out}}}}}}}}}\n"
        )
    }

    fn turn_context(model: &str) -> String {
        format!(
            "{{\"timestamp\":\"2026-08-12T01:00:00Z\",\"type\":\"turn_context\",\"payload\":{{\"model\":\"{model}\"}}}}\n"
        )
    }

    fn credits(credits: f64) -> String {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"model\":\"qmodel\",\"content\":[],\"usage\":{{\"input_tokens\":0,\"output_tokens\":0,\"credits\":{credits}}}}},\"timestamp\":\"2026-08-27T01:00:00Z\"}}\n"
        )
    }

    fn summary(update: CostUpdate) -> Option<CostSummary> {
        match update {
            CostUpdate::Keep | CostUpdate::Invalidate => None,
            CostUpdate::Replace(summary) => summary,
        }
    }

    fn priced(update: CostUpdate) -> (f64, bool) {
        let summary = summary(update).expect("pricing state");
        (
            summary.known_usd.expect("known dollar subtotal"),
            summary.partial,
        )
    }

    /// The monitor prices both stores through their own adapter. This pins the rail-facing
    /// ledger seam, not just the adapters' full-session folds: two credits are $0.02 at the
    /// shared subscription-plan conversion rate.
    #[test]
    fn antigravity_retains_cost_when_a_snapshot_is_deferred_or_torn() {
        let dir = scratch("agy-torn-cost");
        let path = dir.join("transcript.jsonl");
        let step = r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:00Z","model":"gemini-local","input_tokens":7}"#;
        std::fs::write(&path, format!("{step}\n")).unwrap();
        let mut ledger = CostLedger::new(&dir.join("cache"));
        let mut budget = COST_BUDGET_BYTES;
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &path, &mut budget),
            CostUpdate::Replace(Some(CostSummary {
                known_usd: None,
                partial: true
            }))
        );
        std::fs::write(&path, &step[..step.len() - 1]).unwrap();
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &path, &mut 0),
            CostUpdate::Keep
        );
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &path, &mut budget),
            CostUpdate::Keep
        );
        std::fs::write(&path, "").unwrap();
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &path, &mut budget),
            CostUpdate::Replace(None)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #s1111: a snapshot is folded whole or not at all. A read's pass does not begin one larger
    /// than what it has left, spends nothing on it and says work is left, so the index prices on;
    /// the index's own slice begins it with any allowance at all and folds it to its end. Before,
    /// a pass folded such a snapshot up to its allowance and threw the fold away, every pass:
    /// one larger than the allowance was never priced.
    #[test]
    fn a_snapshot_is_folded_whole_or_not_at_all() {
        let dir = scratch("agy-whole");
        let path = dir.join("transcript.jsonl");
        let body: String = (1..=20)
            .map(|i| {
                format!(
                    "{{\"step_index\":{i},\"type\":\"PLANNER_RESPONSE\",\"source\":\"MODEL\",\"status\":\"DONE\",\"created_at\":\"2026-10-07T10:00:00Z\",\"model\":\"gemini-local\",\"input_tokens\":7}}\n"
                )
            })
            .collect();
        std::fs::write(&path, &body).unwrap();
        let len = body.len() as u64;
        let mut ledger = CostLedger::new(&dir.join("cache"));

        let mut read = len - 1;
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &path, &mut read),
            CostUpdate::Keep
        );
        assert_eq!(
            read,
            len - 1,
            "a read spends nothing on a snapshot it cannot finish"
        );
        assert!(ledger.take_left(), "and says work is left");

        let mut slice = 1;
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &path, &mut slice, Snapshots::Whole),
            CostUpdate::Replace(Some(CostSummary {
                known_usd: None,
                partial: true
            })),
            "a slice folds it whole on any allowance"
        );
        assert_eq!(slice, 0);
        assert!(!ledger.take_left(), "nothing is left of it");

        let mut none = 0;
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &path, &mut none),
            CostUpdate::Replace(Some(CostSummary {
                known_usd: None,
                partial: true
            })),
            "priced, it costs a stat"
        );
        assert!(!ledger.take_left());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #s1111: a slice holds at most one snapshot larger than what it has left, begun as its first
    /// fold; and a snapshot that tore when folded whole waits for a change rather than costing
    /// every pass a whole fold and starting the index's pricing each time.
    #[test]
    fn a_slice_begins_a_large_snapshot_first_and_a_torn_one_waits_for_a_change() {
        let dir = scratch("agy-first");
        let step = |i: u32| {
            format!(
                "{{\"step_index\":{i},\"type\":\"PLANNER_RESPONSE\",\"source\":\"MODEL\",\"status\":\"DONE\",\"created_at\":\"2026-10-07T10:00:00Z\",\"model\":\"gemini-local\",\"input_tokens\":7}}\n"
            )
        };
        let body: String = (1..=20).map(step).collect();
        let (a, b) = (dir.join("a.jsonl"), dir.join("b.jsonl"));
        std::fs::write(&a, &body).unwrap();
        std::fs::write(&b, &body).unwrap();
        let len = body.len() as u64;
        let mut ledger = CostLedger::new(&dir.join("cache"));
        let whole = CostUpdate::Replace(Some(CostSummary {
            known_usd: None,
            partial: true,
        }));

        let mut slice = len + len / 2;
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &a, &mut slice, Snapshots::Whole),
            whole
        );
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &b, &mut slice, Snapshots::Whole),
            CostUpdate::Keep,
            "the slice has read; it does not begin a second one larger than what it has left"
        );
        assert!(ledger.take_left(), "it is left for the next slice");
        let mut slice = 1;
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &b, &mut slice, Snapshots::Whole),
            whole,
            "the next slice begins it first"
        );
        assert!(!ledger.take_left());

        // Torn: its last line is half written. A slice folds it whole once, and keeps the price.
        std::fs::write(&a, format!("{body}{}", &step(21)[..40])).unwrap();
        let mut slice = 1;
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &a, &mut slice, Snapshots::Whole),
            CostUpdate::Keep
        );
        assert_eq!(slice, 0, "the whole fold was read");
        assert!(!ledger.take_left(), "a torn snapshot is no work left");
        let mut more = 1;
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &a, &mut more, Snapshots::Whole),
            CostUpdate::Keep
        );
        assert_eq!(more, 1, "unchanged, it is not folded again");
        let mut read = 0;
        assert_eq!(
            ledger.cost(Agent::ANTIGRAVITY, &a, &mut read),
            CostUpdate::Keep
        );
        assert!(
            !ledger.take_left(),
            "nor does a read with no room for it say work is left"
        );

        // Its line is finished: changed, it is folded again.
        std::fs::write(&a, format!("{body}{}", step(21))).unwrap();
        let mut slice = 1;
        assert_eq!(
            ledger.cost_with(Agent::ANTIGRAVITY, &a, &mut slice, Snapshots::Whole),
            whole
        );
        assert!(!ledger.take_left());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #s1111: what tells the index to price on. A fold the allowance cuts, or one it puts off,
    /// leaves work; a fold that reaches the end, the fast path, and a fold that stops at a line
    /// still being written do not.
    #[test]
    fn a_pass_says_when_its_allowance_left_a_transcript_partly_priced() {
        let dir = scratch("left");
        let path = dir.join("rollout.jsonl");
        let mut body = turn_context("gpt-5.6");
        for i in 1..=20u64 {
            body.push_str(&token_count("2026-08-12T01:00:01Z", i * 1000, 0, i * 10));
        }
        std::fs::write(&path, &body).unwrap();
        let mut ledger = CostLedger::new(&dir.join("cache"));

        let mut small = 512;
        let (_, partial) = priced(ledger.cost(Agent::CODEX, &path, &mut small));
        assert!(partial, "cut at its allowance, the price is a lower bound");
        assert!(ledger.take_left(), "a cut fold leaves work");
        assert!(!ledger.take_left(), "asked once");

        let mut none = 0;
        let _ = ledger.cost(Agent::CODEX, &path, &mut none);
        assert!(
            ledger.take_left(),
            "a fold put off for no allowance leaves work"
        );

        let mut plenty = COST_BUDGET_BYTES;
        let (_, partial) = priced(ledger.cost(Agent::CODEX, &path, &mut plenty));
        assert!(!partial);
        assert!(
            !ledger.take_left(),
            "a fold that reaches the end leaves none"
        );
        let _ = ledger.cost(Agent::CODEX, &path, &mut none);
        assert!(
            !ledger.take_left(),
            "nor does the fast path, with no allowance"
        );

        // A line still being written: the fold stops before it, short of the end, with allowance
        // to spare. Another pass would stop there too, so it is no work for the index's slices.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(br#"{"timestamp":"2026-08-12T01:00:02Z","type":"event_msg","pay"#)
            .unwrap();
        drop(f);
        let _ = ledger.cost(Agent::CODEX, &path, &mut plenty);
        assert!(!ledger.take_left(), "a torn last line is not work left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn prices_qoder_and_qoderwork_credits() {
        let d = scratch("qoder-family");
        let cases = [
            (Agent::QODER, "qoder-credit-session.jsonl"),
            (Agent::QODERWORK, "qoderwork-credit-session.jsonl"),
        ];
        let mut ledger = CostLedger::new(&d.join("cache"));
        for (agent, name) in cases {
            let transcript = d.join(name);
            std::fs::write(&transcript, credits(2.0)).unwrap();
            let mut budget = COST_BUDGET_BYTES;
            let (cost, partial) = priced(ledger.cost(agent, &transcript, &mut budget));
            assert!((cost - 0.02).abs() < 1e-12, "{agent:?}: {cost}");
            assert!(!partial);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An answer as a native Qoder or Qwenwork client writes it (#s869): it names a model and
    /// carries no `usage` at all, since those clients keep their counts in their own logs.
    fn silent_answer(model: &str) -> String {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"model\":\"{model}\",\"content\":[]}},\"timestamp\":\"2026-08-27T01:00:00Z\"}}\n"
        )
    }

    /// A session that answered and reported no usage at all reaches the ledger as UNPRICED, and
    /// so a total holding it is a lower bound (#s869, Hong's decision on #s864). Before the rule
    /// the fold said `(None, false)`, which `from_parts` makes no summary of: the session had no
    /// entry, and a project total that left out a whole agent's spend read as complete.
    ///
    /// The ledger itself did not change for this; the case pins that the fold's marker reaches it,
    /// survives a restart, merges into a total as a lower bound, and replaces an entry the 1.616.0
    /// ledger wrote for the same unchanged file.
    #[test]
    fn a_session_that_answered_and_reported_nothing_is_a_lower_bound() {
        let d = scratch("reported-nothing");
        let unpriced = CostSummary {
            known_usd: None,
            partial: true,
        };
        let silent = [
            (Agent::QODER, "qoder-silent.jsonl", "auto"),
            (
                Agent::QWENWORK,
                "qwenwork-silent.jsonl",
                "mode-0123456789abcdef0123456789abcdef",
            ),
        ];
        let mut ledger = CostLedger::new(&d.join("cache"));
        for (agent, name, model) in silent {
            let t = d.join(name);
            std::fs::write(&t, silent_answer(model)).unwrap();
            let mut budget = COST_BUDGET_BYTES;
            assert_eq!(
                ledger.cost(agent, &t, &mut budget),
                CostUpdate::Replace(Some(unpriced)),
                "{agent:?}: an answer that reported nothing is unpriced, not a measured zero"
            );
            let mut restarted = CostLedger::new(&d.join("cache"));
            assert_eq!(
                restarted.cost(agent, &t, &mut 0),
                CostUpdate::Replace(Some(unpriced)),
                "{agent:?}: the persisted entry keeps the marker on the quiet-file fast path"
            );
        }

        // A total over a priced session and a silent one is the priced figure as a lower bound.
        let priced = d.join("qoder-credit-session.jsonl");
        std::fs::write(&priced, credits(2.0)).unwrap();
        let mut budget = COST_BUDGET_BYTES;
        let mut total = summary(ledger.cost(Agent::QODER, &priced, &mut budget)).unwrap();
        assert!(!total.partial, "the control: credits alone are priced");
        total.merge(
            summary(ledger.cost(Agent::QODER, &d.join("qoder-silent.jsonl"), &mut budget)).unwrap(),
        );
        assert!((total.known_usd.unwrap() - 0.02).abs() < 1e-12, "{total:?}");
        assert!(
            total.partial,
            "the silent session makes the total a lower bound"
        );

        // The control the other way: a record naming no model is not a priced answer, so a
        // session of nothing else stays the authoritative no-cost state.
        let nameless = d.join("qoder-nameless.jsonl");
        std::fs::write(
            &nameless,
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[]},\"timestamp\":\"2026-08-27T01:00:00Z\"}\n",
        )
        .unwrap();
        let mut budget = COST_BUDGET_BYTES;
        assert_eq!(
            ledger.cost(Agent::QODER, &nameless, &mut budget),
            CostUpdate::Replace(None)
        );

        // An entry as the 1.616.0 ledger wrote it for a silent session whose file has not moved
        // since: fold version 115, no cost, no marker, file facts matching. The fold version is in
        // the ledger's version, so the entry is refused and the file re-folded under the rule;
        // otherwise the quiet-file fast path would serve "no cost" for good.
        const FOLD_VERSION_1_616_0: u16 = 115;
        const _: () =
            assert!(FOLD_VERSION_1_616_0 < claude_replay_core::engine::meta_stream::FOLD_VERSION);
        let t = d.join("qoder-silent-from-1-616-0.jsonl");
        std::fs::write(&t, silent_answer("auto")).unwrap();
        let meta = std::fs::metadata(&t).unwrap();
        let old = d.join("old-cache");
        let costs = old.join("costs");
        std::fs::create_dir_all(&costs).unwrap();
        std::fs::write(
            costs.join("qoder-silent-from-1-616-0.json"),
            serde_json::json!({
                "v": (u64::from(LEDGER_SHAPE) << 48)
                    | (u64::from(claude_replay_core::metrics::PRICING_FINGERPRINT) << 16)
                    | u64::from(FOLD_VERSION_1_616_0),
                "len": meta.len(),
                "mtime": epoch(meta.modified().ok()),
                "complete": true,
                "publish_unpriced": false,
                "cost": Value::Null,
                "partial": false,
                "cursor": Value::Null,
            })
            .to_string(),
        )
        .unwrap();
        let mut upgraded = CostLedger::new(&old);
        let mut budget = COST_BUDGET_BYTES;
        assert_eq!(
            upgraded.cost(Agent::QODER, &t, &mut budget),
            CostUpdate::Replace(Some(unpriced)),
            "the old entry is re-folded, not served"
        );
        assert!(budget < COST_BUDGET_BYTES, "a real re-fold spent bytes");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Priced without any visit (no durable entry anywhere near this test), resumed
    /// incrementally on append, and served from the mtime/len fast path when quiet.
    #[test]
    fn prices_grows_and_resumes_without_a_visit() {
        let d = scratch("fold");
        let t = d.join("rollout-2026-08-12T01-00-00-fold-test.jsonl");
        let mut f = std::fs::File::create(&t).unwrap();
        write!(f, "{}", turn_context("gpt-5.6")).unwrap();
        write!(
            f,
            "{}",
            token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
        )
        .unwrap();
        drop(f);

        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut budget = COST_BUDGET_BYTES;
        let (c1, partial) = priced(ledger.cost(Agent::CODEX, &t, &mut budget));
        assert!((c1 - 5.0).abs() < 1e-9, "1M input on gpt-5.6: {c1}");
        assert!(!partial);
        assert!(budget < COST_BUDGET_BYTES, "fresh bytes were charged");

        // Quiet file: the fast path answers, spending no budget.
        let mut b2 = COST_BUDGET_BYTES;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut b2),
            CostUpdate::Replace(Some(CostSummary {
                known_usd: Some(c1),
                partial: false,
            }))
        );
        assert_eq!(
            b2, COST_BUDGET_BYTES,
            "a quiet file costs a stat, not bytes"
        );

        // Growth: cumulative usage advances; a FRESH ledger (as after a restart) must
        // resume from the persisted cursor and still price the WHOLE file.
        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        write!(
            f,
            "{}",
            token_count("2026-08-12T01:01:00Z", 2_000_000, 0, 0)
        )
        .unwrap();
        drop(f);
        let mut restarted = CostLedger::new(&d.join("cache"));
        let mut b3 = COST_BUDGET_BYTES;
        let (c2, _) = priced(restarted.cost(Agent::CODEX, &t, &mut b3));
        assert!(
            (c2 - 10.0).abs() < 1e-9,
            "2M cumulative gpt-5.6 input: {c2}"
        );
        // The resumed fold read only the appended line, not the whole file.
        let spent = COST_BUDGET_BYTES - b3;
        assert!(
            spent < std::fs::metadata(&t).unwrap().len(),
            "resume folds the delta, not the file: spent {spent}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A transcript far larger than one cycle's budget is folded ACROSS cycles, resuming from
    /// its cursor, instead of being refused by the allowance forever.
    ///
    /// The rule this replaced asked whether the whole remaining file fit in the budget — which
    /// a file bigger than the budget itself can never satisfy, so it was deferred every cycle.
    /// Observed on a real 319 MB session the moment a `LEDGER_SHAPE` bump discarded its entry:
    /// the rail showed no dollar amount, and never would have again. The budget is a parameter,
    /// so the same shape is provable here with a tiny one rather than a 256 MB fixture.
    #[test]
    fn a_transcript_bigger_than_the_budget_is_folded_across_cycles() {
        let d = scratch("chunked");
        let t = d.join("rollout-2026-08-12T01-00-00-chunked.jsonl");
        let mut body = turn_context("gpt-5.6-terra");
        for i in 1..=40u64 {
            body.push_str(&token_count(
                &format!("2026-08-12T01:{i:02}:00Z"),
                i * 1000,
                0,
                i * 100,
            ));
        }
        std::fs::write(&t, &body).unwrap();
        let full = std::fs::metadata(&t).unwrap().len();

        // What one unbounded cycle would say — the value the chunked folds must converge to.
        let mut whole = COST_BUDGET_BYTES;
        let want =
            summary(CostLedger::new(&d.join("cache-whole")).cost(Agent::CODEX, &t, &mut whole))
                .expect("priced in one go");
        let want_cost = want.known_usd.expect("known whole-file price");

        // Now the same file under a budget a fraction of its size. Every cycle must ADVANCE
        // (the fast path only answers once the whole file is folded), and the answer must land
        // on the same number — never overshoot it by double-counting a resumed range.
        let mut ledger = CostLedger::new(&d.join("cache-chunked"));
        let chunk = (full / 6).max(1);
        let mut cycles = 0;
        let mut last = 0.0;
        loop {
            let mut budget = chunk;
            let got = summary(ledger.cost(Agent::CODEX, &t, &mut budget)).expect("a price");
            let got_cost = got.known_usd.expect("known chunked price");
            assert!(got_cost >= last, "cost went backwards: {last} → {got_cost}");
            assert!(
                got_cost <= want_cost + 1e-9,
                "overshot the whole-file price — a resumed range was counted twice: {got:?} vs {want:?}"
            );
            let folded_through = ledger
                .entries
                .get(&stem_of(&t))
                .is_some_and(|entry| entry.len == full);
            assert_eq!(
                got.partial, !folded_through,
                "a priced prefix is a lower bound until EOF, then becomes complete: {got:?}"
            );
            last = got_cost;
            cycles += 1;
            if folded_through {
                assert!((got_cost - want_cost).abs() < 1e-9);
                break;
            }
            assert!(cycles < 50, "never converged: {got:?} vs {want:?}");
        }
        assert!(
            cycles > 1,
            "the fixture must not fit in one chunk, or this proves nothing"
        );

        // Folded through: the entry now records the file's own length, so the no-op fast path
        // answers without touching the disk again.
        let mut budget = 0; // …and does so even with NO allowance at all.
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut budget),
            CostUpdate::Replace(Some(want))
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An exhausted budget defers the fold and answers from the cache — `Keep` before any
    /// fold ever ran, then the stale known subtotal marked partial after the file grows.
    #[test]
    fn an_exhausted_budget_defers_and_serves_the_cache() {
        let d = scratch("budget");
        let t = d.join("rollout-2026-08-12T01-00-00-budget-test.jsonl");
        std::fs::write(
            &t,
            format!(
                "{}{}",
                turn_context("gpt-5.6"),
                token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
            ),
        )
        .unwrap();
        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut none = 0u64;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut none),
            CostUpdate::Keep,
            "no budget, never folded: honestly unknown"
        );
        let mut full = COST_BUDGET_BYTES;
        let priced = ledger.cost(Agent::CODEX, &t, &mut full);
        assert!(matches!(priced, CostUpdate::Replace(Some(_))));
        // Grown file + zero budget: the STALE price, not a stall and not Keep.
        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        write!(
            f,
            "{}",
            token_count("2026-08-12T01:02:00Z", 9_000_000, 0, 0)
        )
        .unwrap();
        drop(f);
        let mut none2 = 0u64;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut none2),
            CostUpdate::Replace(Some(CostSummary {
                known_usd: Some(5.0),
                partial: true,
            })),
            "deferred fold serves the cached subtotal as a lower bound"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #278: an entry persisted under another price CATALOG is re-priced, not served. The same stale
    /// dollars under the current catalog's version ARE served from the fast path — so it is the
    /// catalog fingerprint in the version, and nothing else, that decides.
    #[test]
    fn an_entry_priced_under_another_catalog_is_repriced() {
        let d = scratch("catalog");
        let t = d.join("rollout-2026-08-12T01-00-00-catalog-test.jsonl");
        std::fs::write(
            &t,
            format!(
                "{}{}",
                turn_context("gpt-5.6"),
                token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
            ),
        )
        .unwrap();
        let meta = std::fs::metadata(&t).unwrap();
        let costs = d.join("cache").join("costs");
        std::fs::create_dir_all(&costs).unwrap();
        let stale = |fingerprint: u32| {
            std::fs::write(
                costs.join("rollout-2026-08-12T01-00-00-catalog-test.json"),
                serde_json::json!({
                    "v": (u64::from(LEDGER_SHAPE) << 48)
                        | (u64::from(fingerprint) << 16)
                        | u64::from(claude_replay_core::engine::meta_stream::FOLD_VERSION),
                    "len": meta.len(),
                    "mtime": epoch(meta.modified().ok()),
                    "complete": true,
                    "publish_unpriced": false,
                    "cost": 1.0,
                    "partial": true,
                    "cursor": Value::Null,
                })
                .to_string(),
            )
            .unwrap();
        };
        let current = claude_replay_core::metrics::PRICING_FINGERPRINT;

        stale(current);
        let mut budget = COST_BUDGET_BYTES;
        let served = CostLedger::new(&d.join("cache")).cost(Agent::CODEX, &t, &mut budget);
        assert_eq!(
            budget, COST_BUDGET_BYTES,
            "same catalog: the fast path answers"
        );
        assert_eq!(
            priced(served),
            (1.0, true),
            "and serves what it stored — the control"
        );

        stale(current ^ 0x5eed);
        let mut budget = COST_BUDGET_BYTES;
        let (cost, partial) =
            priced(CostLedger::new(&d.join("cache")).cost(Agent::CODEX, &t, &mut budget));
        assert!(
            budget < COST_BUDGET_BYTES,
            "another catalog: a real re-fold"
        );
        assert!(
            (cost - 5.0).abs() < 1e-9 && !partial,
            "re-priced exactly: {cost} {partial}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A pricing-policy change needs the same cold re-fold as a JSON-shape change. v3 treated a
    /// known model bucket with no tokens as a priced zero; v4 must not let that quiet-file cache
    /// survive forever merely because its file facts and fold version still match.
    #[test]
    fn a_stale_zero_cost_shape_entry_refolds_to_no_usage() {
        let d = scratch("priceshape");
        let t = d.join("rollout-2026-08-12T01-00-00-priceshape-test.jsonl");
        std::fs::write(&t, turn_context("gpt-5.6")).unwrap();
        let meta = std::fs::metadata(&t).unwrap();
        let costs = d.join("cache").join("costs");
        std::fs::create_dir_all(&costs).unwrap();
        std::fs::write(
            costs.join("rollout-2026-08-12T01-00-00-priceshape-test.json"),
            serde_json::json!({
                "v": (3u64 << 16)
                    | u64::from(claude_replay_core::engine::meta_stream::FOLD_VERSION),
                "len": meta.len(),
                "mtime": epoch(meta.modified().ok()),
                "cost": 0.0,
                "partial": false,
                "cursor": Value::Null,
            })
            .to_string(),
        )
        .unwrap();
        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut budget = COST_BUDGET_BYTES;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut budget),
            CostUpdate::Replace(None),
            "the stale v3 priced-zero state must become authoritative no usage"
        );
        assert!(budget < COST_BUDGET_BYTES, "a real re-fold spent bytes");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A compressed rollout is folded in its JSONL's bytes (#s383), so the length the ledger holds
    /// a fold to is the decoded one: a fold the cycle's budget stops part-way is not taken for a
    /// finished one. Held to the file's own, smaller size, a fold that stopped past it read as
    /// complete, and its partial cost stood for good behind the quiet-file fast path.
    #[test]
    fn a_compressed_rollout_folded_in_pieces_prices_the_whole_file() {
        let d = scratch("zst-pieces");
        let t = d.join("rollout-2026-08-12T01-00-00-zst-pieces.jsonl");
        let mut body = turn_context("gpt-5.6");
        for i in 1..=200u64 {
            body.push_str(&token_count("2026-08-12T01:00:01Z", i * 10_000, 0, 0));
        }
        std::fs::write(&t, &body).unwrap();
        let mut full = COST_BUDGET_BYTES;
        let (whole, _) =
            priced(CostLedger::new(&d.join("cache-plain")).cost(Agent::CODEX, &t, &mut full));
        assert!((whole - 10.0).abs() < 1e-9, "2M input on gpt-5.6: {whole}");

        let z = claude_replay_core::source::compress_in_place_for_tests(&t).unwrap();
        let compressed = std::fs::metadata(&z).unwrap().len();
        assert!(
            compressed * 4 < body.len() as u64,
            "{compressed} of {}",
            body.len()
        );
        let mut ledger = CostLedger::new(&d.join("cache-zst"));
        let mut last = None;
        for _ in 0..60 {
            // More than the compressed file each cycle, and much less than the JSONL.
            let mut budget = compressed + 1;
            if let CostUpdate::Replace(Some(summary)) = ledger.cost(Agent::CODEX, &z, &mut budget) {
                last = Some(summary);
            }
        }
        let last = last.expect("a cost was published");
        assert_eq!(last.known_usd, Some(whole), "the whole file, in pieces");
        assert!(!last.partial);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A budget boundary before the first token record has not proved that the transcript has no
    /// usage. It advances and persists the cursor, but leaves the row untouched until a later cycle
    /// reaches either a real cost state or EOF.
    #[test]
    fn an_incomplete_usage_free_prefix_keeps_the_row_state() {
        let d = scratch("prefix-without-usage");
        let t = d.join("rollout-2026-08-12T01-00-00-prefix-without-usage.jsonl");
        std::fs::write(
            &t,
            format!(
                "not-json\n{}{}",
                turn_context("gpt-5.6"),
                token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
            ),
        )
        .unwrap();

        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut tiny = 1;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut tiny),
            CostUpdate::Keep,
            "a prefix without usage is not an authoritative empty result"
        );
        let mut none = 0;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut none),
            CostUpdate::Keep,
            "the persisted partial cursor must stay non-authoritative when the next cycle has no budget"
        );

        let mut full = COST_BUDGET_BYTES;
        let (cost, partial) = priced(ledger.cost(Agent::CODEX, &t, &mut full));
        assert!((cost - 5.0).abs() < 1e-9);
        assert!(!partial);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An unread suffix may change pricing completeness in either direction. A priced prefix is a
    /// lower bound, while an all-unpriced prefix is not yet proof that the whole transcript is
    /// unpriced; both classifications must survive a zero-budget restart.
    #[test]
    fn incomplete_pricing_states_are_never_presented_as_complete() {
        let d = scratch("incomplete-pricing-state");
        let known = turn_context("gpt-5.6");
        let unknown = turn_context("gpt-5.6-codex");
        let first = token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0);
        let second = token_count("2026-08-12T01:00:02Z", 2_000_000, 0, 0);

        let priced_prefix = format!("{known}{first}");
        let priced_then_unknown = d.join("rollout-priced-then-unknown.jsonl");
        std::fs::write(
            &priced_then_unknown,
            format!("{priced_prefix}{unknown}{second}"),
        )
        .unwrap();
        let mut ledger = CostLedger::new(&d.join("priced-cache"));
        let mut prefix_budget = priced_prefix.len() as u64;
        let provisional =
            summary(ledger.cost(Agent::CODEX, &priced_then_unknown, &mut prefix_budget))
                .expect("priced prefix lower bound");
        assert_eq!(provisional.known_usd, Some(5.0));
        assert!(
            provisional.partial,
            "unread suffix makes the prefix partial"
        );
        let mut none = 0;
        assert_eq!(
            CostLedger::new(&d.join("priced-cache")).cost(
                Agent::CODEX,
                &priced_then_unknown,
                &mut none,
            ),
            CostUpdate::Replace(Some(provisional)),
            "a restart must not promote the prefix to a complete price"
        );
        let mut full = COST_BUDGET_BYTES;
        let final_mixed = summary(ledger.cost(Agent::CODEX, &priced_then_unknown, &mut full))
            .expect("mixed final state");
        assert_eq!(final_mixed.known_usd, Some(5.0));
        assert!(final_mixed.partial);

        let unknown_prefix = format!("{unknown}{first}");
        let unknown_then_priced = d.join("rollout-unknown-then-priced.jsonl");
        std::fs::write(
            &unknown_then_priced,
            format!("{unknown_prefix}{known}{second}"),
        )
        .unwrap();
        let mut ledger = CostLedger::new(&d.join("unknown-cache"));
        let mut prefix_budget = unknown_prefix.len() as u64;
        assert_eq!(
            ledger.cost(Agent::CODEX, &unknown_then_priced, &mut prefix_budget),
            CostUpdate::Keep,
            "an all-unpriced prefix is not yet a whole-transcript verdict"
        );
        let mut none = 0;
        assert_eq!(
            CostLedger::new(&d.join("unknown-cache")).cost(
                Agent::CODEX,
                &unknown_then_priced,
                &mut none,
            ),
            CostUpdate::Keep,
            "a restart must keep an unfinished all-unpriced prefix non-authoritative"
        );
        let mut full = COST_BUDGET_BYTES;
        let final_mixed = summary(ledger.cost(Agent::CODEX, &unknown_then_priced, &mut full))
            .expect("mixed final state");
        assert_eq!(final_mixed.known_usd, Some(5.0));
        assert!(final_mixed.partial);

        let _ = std::fs::remove_dir_all(&d);
    }

    /// A source rewrite invalidates the cursor and replaces the old cost even when the new file
    /// has no usage. Returning `Keep` here would leave a stale dollar amount in the index forever.
    #[test]
    fn a_rewrite_to_no_usage_clears_the_cached_cost() {
        let d = scratch("cleared-cost");
        let t = d.join("rollout-2026-08-12T01-00-00-cleared-cost.jsonl");
        std::fs::write(
            &t,
            format!(
                "{}{}",
                turn_context("gpt-5.6"),
                token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
            ),
        )
        .unwrap();

        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut budget = COST_BUDGET_BYTES;
        assert!(matches!(
            ledger.cost(Agent::CODEX, &t, &mut budget),
            CostUpdate::Replace(Some(_))
        ));

        std::fs::write(&t, turn_context("gpt-5.6")).unwrap();
        let mut budget = COST_BUDGET_BYTES;
        assert_eq!(
            ledger.cost(Agent::CODEX, &t, &mut budget),
            CostUpdate::Replace(None)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A changed source cannot borrow the old source's complete price while folding is deferred,
    /// whether the cycle has zero bytes left or only enough to read a non-authoritative prefix.
    /// `Invalidate` clears the row without claiming the replacement is usage-free.
    #[test]
    fn deferred_folds_invalidate_rewrites_and_truncations() {
        let d = scratch("deferred-source-change");
        let priced_body = format!(
            "{}{}",
            turn_context("gpt-5.6"),
            token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
        );

        let rewritten = d.join("rollout-same-size-rewrite.jsonl");
        std::fs::write(&rewritten, &priced_body).unwrap();
        let rewrite_cache = d.join("rewrite-cache");
        let mut ledger = CostLedger::new(&rewrite_cache);
        let mut full = COST_BUDGET_BYTES;
        assert!(matches!(
            ledger.cost(Agent::CODEX, &rewritten, &mut full),
            CostUpdate::Replace(Some(_))
        ));
        std::thread::sleep(std::time::Duration::from_millis(2));
        let unpriced_body = priced_body.replace("gpt-5.6", "gpt-x.x");
        assert_eq!(priced_body.len(), unpriced_body.len());
        std::fs::write(&rewritten, unpriced_body).unwrap();
        let mut no_budget = 0;
        assert_eq!(
            CostLedger::new(&rewrite_cache).cost(Agent::CODEX, &rewritten, &mut no_budget),
            CostUpdate::Invalidate,
            "same-size rewrite must not expose the previous complete price"
        );

        let longer = d.join("rollout-longer-rewrite.jsonl");
        std::fs::write(&longer, &priced_body).unwrap();
        let longer_cache = d.join("longer-cache");
        let mut ledger = CostLedger::new(&longer_cache);
        let mut full = COST_BUDGET_BYTES;
        assert!(matches!(
            ledger.cost(Agent::CODEX, &longer, &mut full),
            CostUpdate::Replace(Some(_))
        ));
        let unpriced_prefix = format!(
            "{}{}",
            turn_context("gpt-5.6-codex"),
            token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
        );
        std::fs::write(
            &longer,
            format!(
                "{unpriced_prefix}{}{}",
                turn_context("gpt-5.6"),
                token_count("2026-08-12T01:00:02Z", 2_000_000, 0, 0)
            ),
        )
        .unwrap();
        assert!(std::fs::metadata(&longer).unwrap().len() > priced_body.len() as u64);
        let mut restarted = CostLedger::new(&longer_cache);
        let mut no_budget = 0;
        assert_eq!(
            restarted.cost(Agent::CODEX, &longer, &mut no_budget),
            CostUpdate::Invalidate,
            "a longer rewrite must fail the cursor witness instead of masquerading as append"
        );
        let mut prefix_budget = unpriced_prefix.len() as u64;
        assert_eq!(
            restarted.cost(Agent::CODEX, &longer, &mut prefix_budget),
            CostUpdate::Invalidate,
            "a cold rewritten unpriced prefix must clear the old price rather than Keep it"
        );
        assert!(
            restarted
                .entries
                .get(&stem_of(&longer))
                .is_some_and(|entry| !entry.complete),
            "the fixture must stop before EOF or it does not prove deferred invalidation"
        );

        let truncated = d.join("rollout-truncated.jsonl");
        std::fs::write(&truncated, &priced_body).unwrap();
        let truncate_cache = d.join("truncate-cache");
        let mut ledger = CostLedger::new(&truncate_cache);
        let mut full = COST_BUDGET_BYTES;
        assert!(matches!(
            ledger.cost(Agent::CODEX, &truncated, &mut full),
            CostUpdate::Replace(Some(_))
        ));
        std::fs::write(&truncated, turn_context("gpt-5.6")).unwrap();
        let mut no_budget = 0;
        assert_eq!(
            CostLedger::new(&truncate_cache).cost(Agent::CODEX, &truncated, &mut no_budget),
            CostUpdate::Invalidate,
            "truncation must not expose the previous complete price"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A fully unpriced transcript is a KNOWN result, not the same as an unscanned or usage-free
    /// file. The state survives the persisted-ledger fast path so the UI can keep saying
    /// `unpriced` after a restart without re-reading the transcript.
    #[test]
    fn fully_unpriced_state_survives_a_restart() {
        let d = scratch("fully-unpriced");
        let t = d.join("rollout-2026-08-12T01-00-00-unpriced.jsonl");
        std::fs::write(
            &t,
            format!(
                "{}{}",
                turn_context("gpt-5.6-codex"),
                token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
            ),
        )
        .unwrap();

        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut budget = COST_BUDGET_BYTES;
        let unpriced = summary(ledger.cost(Agent::CODEX, &t, &mut budget))
            .expect("the unpriced state is explicit");
        assert_eq!(unpriced.known_usd, None);
        assert!(unpriced.partial);

        let mut restarted = CostLedger::new(&d.join("cache"));
        let mut no_budget = 0;
        assert_eq!(
            restarted.cost(Agent::CODEX, &t, &mut no_budget),
            CostUpdate::Replace(Some(unpriced)),
            "the persisted fast path must retain fully-unpriced state"
        );

        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        write!(
            f,
            "{}{}{}",
            token_count("2026-08-12T01:00:02Z", 2_000_000, 0, 0),
            turn_context("gpt-5.6"),
            token_count("2026-08-12T01:00:03Z", 3_000_000, 0, 0)
        )
        .unwrap();
        drop(f);
        let mut restarted_after_append = CostLedger::new(&d.join("cache"));
        let mut no_budget = 0;
        assert_eq!(
            restarted_after_append.cost(Agent::CODEX, &t, &mut no_budget),
            CostUpdate::Replace(Some(unpriced)),
            "a complete fully-unpriced prefix remains explicit while an append is deferred"
        );
        let mut tiny = 1;
        assert_eq!(
            restarted_after_append.cost(Agent::CODEX, &t, &mut tiny),
            CostUpdate::Replace(Some(unpriced)),
            "partly folding an append must not erase the authoritative unpriced prefix"
        );
        let mut restarted_after_partial = CostLedger::new(&d.join("cache"));
        let mut no_budget = 0;
        assert_eq!(
            restarted_after_partial.cost(Agent::CODEX, &t, &mut no_budget),
            CostUpdate::Replace(Some(unpriced)),
            "the partially advanced cursor must retain unpriced across another restart"
        );
        let mut full = COST_BUDGET_BYTES;
        let mixed = summary(restarted_after_partial.cost(Agent::CODEX, &t, &mut full))
            .expect("the appended priced usage produces a mixed total");
        assert_eq!(mixed.known_usd, Some(5.0));
        assert!(mixed.partial);

        let empty = d.join("rollout-2026-08-12T01-00-00-no-usage.jsonl");
        std::fs::write(&empty, turn_context("gpt-5.6-codex")).unwrap();
        let mut budget = COST_BUDGET_BYTES;
        assert_eq!(
            restarted.cost(Agent::CODEX, &empty, &mut budget),
            CostUpdate::Replace(None),
            "naming a model without token usage is an authoritative no-cost state"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A persisted entry from a DIFFERENT fold version is a cold re-fold, not a resume:
    /// its cursor carries totals folded under the old rules (the v8 lesson — v1.70.0
    /// halved the Claude fold, and shape-only versioning would have served the inflated
    /// prices forever, because the quiet-file fast path never re-folds). The doctored
    /// entry also advertises a stale `len`, so this pins that even the stat fast path
    /// cannot rescue a version-mismatched entry.
    #[test]
    fn a_stale_fold_version_entry_refolds_cold() {
        let d = scratch("foldver");
        let t = d.join("rollout-2026-08-12T01-00-00-foldver-test.jsonl");
        std::fs::write(
            &t,
            format!(
                "{}{}",
                turn_context("gpt-5.6"),
                token_count("2026-08-12T01:00:01Z", 1_000_000, 0, 0)
            ),
        )
        .unwrap();
        // An entry as an OLDER binary would have written it: right shape, wrong fold
        // version, wildly wrong cached cost, and file facts matching the transcript so
        // the fast path would serve it if the version check let it through.
        let meta = std::fs::metadata(&t).unwrap();
        let costs = d.join("cache").join("costs");
        std::fs::create_dir_all(&costs).unwrap();
        std::fs::write(
            costs.join("rollout-2026-08-12T01-00-00-foldver-test.json"),
            serde_json::json!({
                "v": (u64::from(LEDGER_SHAPE) << 16) | 1u64, // fold version 1: stale
                "len": meta.len(),
                "mtime": epoch(meta.modified().ok()),
                "cost": 9999.0,
                "partial": false,
                "cursor": Value::Null,
            })
            .to_string(),
        )
        .unwrap();
        let mut ledger = CostLedger::new(&d.join("cache"));
        let mut budget = COST_BUDGET_BYTES;
        let (c, _) = priced(ledger.cost(Agent::CODEX, &t, &mut budget));
        assert!(
            (c - 5.0).abs() < 1e-9,
            "the stale entry was discarded and the file re-folded: {c}"
        );
        assert!(budget < COST_BUDGET_BYTES, "a real re-fold spent bytes");
        let _ = std::fs::remove_dir_all(&d);
    }
}
