//! **Claude's token/cost metrics adapter** — the Claude half of the shared `metrics`
//! engine (mirrors `codex_metrics`). Folds each Claude transcript line's `/message/usage`
//! into a running [`MetricsAcc`]; the agent-neutral [`Metrics`] value, pricing, and footer
//! formatting live in [`claude_replay_engine::seam`].

use super::super::version_at_least;
use claude_replay_engine::seam::{
    credits_cost, epoch_secs, long_prompt_over, parse_ts, prices_fast, stated_cost, total_cost,
    AnswerClock, AnswerLine, AnswerTiming, Metrics, ReportedCost, RequestPricing, RuntimeInfo,
    ServiceTier, TimeSpan, TokenCounts, UsInference,
};
use serde_json::Value;

/// Where an answer reports what it spent: the fold's ONE money path, and the one place every
/// reader of it takes the path from (#s868). The coverage rows that watch usage (`has_usage` and
/// the leaf rows in `model.rs`) go through `message_usage` too, so the path cannot be changed for
/// the cost without moving the rows that say whether the client still writes it (#s860).
pub(crate) const MESSAGE_USAGE: &str = "/message/usage";
/// The credits inside a usage object (Qoder's and QoderWork's money, `design/qoder-credits-usd.md`
/// INV-1), on an answer's `MESSAGE_USAGE` and on a compaction's `COMPACT_USAGE` alike.
pub(crate) const USAGE_CREDITS: &str = "credits";
/// What the agent itself figured a call cost, in dollars, inside an answer's usage (#s662: the
/// Qwenwork opencode mirror's money).
pub(crate) const USAGE_COST_USD: &str = "cost_usd";
/// Claude's 1-hour/5-minute cache-write split inside an answer's usage (#s359), which prices the
/// 1-hour writes at their own rate.
pub(crate) const USAGE_CACHE_CREATION: &str = "cache_creation";
/// Where an answer ran, inside its usage (#s883): `us` is US-only inference, which Anthropic bills
/// at the catalog's data-residency factor on the models its rule lists (`TokenCounts::us_inference`).
pub(crate) const USAGE_INFERENCE_GEO: &str = "inference_geo";
/// The `inference_geo` word for US-only inference (#s883).
pub(crate) const INFERENCE_GEO_US: &str = "us";
/// The share of its context the Qoder CLI says an answer used, inside its usage (#s950).
pub(crate) const USAGE_CONTEXT_RATIO: &str = "context_usage_ratio";
/// A compaction's own usage, on its `compact_boundary` line: where Qoder CLI >= 1.1.86 keeps the
/// summarization call's credits, and the only place it keeps them.
pub(crate) const COMPACT_USAGE: &str = "compactUsage";

/// An answer's usage object, read at `MESSAGE_USAGE`, by the fold and by the coverage rows alike.
pub(crate) fn message_usage(v: &Value) -> Option<&Value> {
    v.pointer(MESSAGE_USAGE)
}

/// Claude's per-line token/cost accumulator, folded through the shared
/// `MetricsAccumulator` seam — so the streaming engine
/// (`model::parse_stream`, M10) folds metrics in the same pass that builds blocks, and the
/// metrics-only reader path (`metrics::parse_reader_for`) reuses it. `push` sums each line's
/// `/message/usage`; `finish` prices it.
#[derive(Default, Clone)]
pub(crate) struct MetricsAcc {
    /// Tokens keyed by the model that produced them (#104). Claude reports `usage` per
    /// assistant message alongside `/message/model`, so attribution is free — it used to be
    /// discarded, which priced a whole multi-model session at the last model's rate.
    per_model: std::collections::BTreeMap<String, TokenCounts>,
    model: String,
    /// The last model a real `/message/model` named (non-empty, not the client's API-error
    /// placeholder `<synthetic>`), head-pick renamed. `model` above can hold `<synthetic>`
    /// after an error record or still be empty before the first assistant line; a compaction's
    /// `compactUsage` names no model of its own, and attributing its tokens to either would
    /// invent a phantom model row. Persisted in the cursor so a resume keeps it.
    last_real_model: String,
    /// Whether this session produced an answer that NAMES A MODEL (#s869). With
    /// [`saw_readable_usage`](Self::saw_readable_usage) it decides whether the session is
    /// unpriced for having reported nothing (Hong's decision, #s864). An answer here is a
    /// record of type `assistant`, NOT a copied reply (#s683 — priced in the session whose
    /// request produced it, so a moved or forked session whose only answers so far are copies
    /// has answered nothing itself), whose `/message/model` [names a model](names_a_model):
    /// not empty and not the client's API-error placeholder `<synthetic>`, which is the
    /// client's own record rather than an answer. Measured on this box: every one of 41,123
    /// Claude answers carrying no usage names NO model, while every native Qoder (28) and
    /// Qwenwork (3,574) answer names one — which is what keeps the rule from firing on a
    /// Claude session.
    saw_model_answer: bool,
    /// Whether the cost fold itself took a key out of reported usage (#s869): set only where
    /// the fold reads one, so a figure can never exist without it. That is two kinds of read:
    ///
    /// - a token count [`usage_tokens`] found, even at zero, credited to a bucket that
    ///   [names a model](names_a_model) — an answer's `/message/usage` (a record naming none
    ///   is credited to the last model named), an `advisor_message` entry of its
    ///   `usage.iterations` (#s361), or a compaction's `compactUsage`. All three go through
    ///   [`credit_to`](Self::credit_to). Counts credited under an empty name or `<synthetic>`
    ///   are not reported: no price table names either, so they can never give a figure. A
    ///   native session whose only usage is the client's `<synthetic>` API error, at zero,
    ///   beside a silent answer is therefore unpriced, as it is without the error record;
    /// - a `credits` key (an answer's or a compaction's) or a stated `cost_usd` (an answer's),
    ///   whatever the model, since those figures ignore it. A `cost_usd` in `compactUsage` is
    ///   read by nothing, so it reports nothing.
    ///
    /// Key PRESENCE, never a positive value: the `credits` and `cost_usd` bumps sit behind
    /// `billable && c > 0.0`, so the flag is set before that guard, or a reported zero would
    /// read as "nothing reported" and flip a session that did report. A zero that WAS reported
    /// stays priced, which is Hong's sentence: Claude's all-zero answers are API errors and
    /// synthetic records, never money. The usage shapes, as they exist in the data (measured
    /// over 224,520 Claude answers, 28 Qoder and 3,574 Qwenwork), each a row of
    /// `each_usage_shape_decides_whether_a_session_reported_anything`:
    ///
    /// - `absent`, no usage object at all — nothing read. Claude 41,123, and every native Qoder
    ///   and Qwenwork answer;
    /// - `counts`, at least one count above zero — reported. Claude 183,296, native 0;
    /// - `zeros`, counts present and every one zero — REPORTED, so such a session stays priced.
    ///   Claude 101, native 0;
    /// - `empty`, a usage object carrying nothing — nothing read. Zero occurrences anywhere;
    /// - `no_counts`, a non-empty usage object with no key the cost reads — nothing read. Zero
    ///   occurrences anywhere.
    saw_readable_usage: bool,
    /// Whether any tokens came from a usage block carrying no `credits` number (#s1099). Where the
    /// agent's own credits are the session's figure, tokens from a block that carried them are in
    /// it, and tokens from any other block are not: the figure is the credits alone, never the
    /// credits plus an estimate (INV-3). So only a session whose every token came with credits
    /// can drop its lower-bound mark (Hong's choice on #s1098). A Claude block never carries
    /// `credits`, so for Claude this is set by the first token, and the mark is what it was.
    uncredited_tokens: bool,
    span: TimeSpan,
    extra: std::collections::BTreeMap<String, u64>,
    /// The API call the last `usage` belonged to — `message.id`, plus the top-level
    /// `requestId` when present. Claude Code writes ONE assistant message as SEVERAL
    /// lines (one per content item: thinking, text, tool_use) and replicates the SAME
    /// `usage` object on every one of them, so summing per line charges a single call
    /// two or three times over. Measured on a real corpus: 43,519 of 87,211
    /// usage-bearing lines (50%) are such repeats, inflating tokens ~2x and cost ~2.07x.
    ///
    /// The repeats are always CONSECUTIVE usage lines — verified across 26,522 groups
    /// with zero interleaved exceptions — so one key is enough state to collapse them,
    /// which keeps the resumable cursor small.
    last_usage_key: Option<String>,
    /// The RECORDED model `last_usage_key` was guarded under — the last resolved name
    /// (`self.model`) when the line records none, renamed to the current head's pick only
    /// when that name is the router. Both must match before a line is treated as a repeat:
    /// after a restore the single-model-per-message invariant can't be re-verified, and
    /// subtracting against another model's figures would under-credit. Recorded rather than
    /// resolved so a head rename between two lines of one API call still reads as that call
    /// and adds only growth; the growth lands under the new pick once (0 of 255 heads across
    /// 23 sessions landed inside a call, 2026-11-18). A line recording none falls back to
    /// that re-resolved name, so a call mixing recorded and absent lines reads the odd line
    /// as a new call whenever the two names differ — a router recording under a pick; no
    /// repeat group in 31,342 across three stores mixes them (2026-11-18), and tests pin
    /// the fallback.
    last_usage_model: Option<String>,
    /// What has already been credited for `last_usage_key`, so a repeat adds only the
    /// growth. Identical repeats add nothing; a streamed/retried group that grows
    /// (`output` 6,6,6,6,6,478) credits 478 in total, never the 508 a sum would give.
    credited: TokenCounts,
    /// How many advisor entries of `last_usage_key`'s `usage.iterations` are credited (#s361). The
    /// repeat lines of a call carry the same list, so this keeps an entry from counting twice.
    credited_advisors: usize,
    /// The usage unit the most recent push belonged to — the seam's `usage_id`, cleared on
    /// every push: an API call as `message.id/requestId`, or a compaction's summarization
    /// call as `compact:<record uuid>` (v105), a namespace no `message.id/requestId` can
    /// collide with. Transient: never in the cursor.
    usage_id: Option<String>,
    /// The billing class of the most recent push's credit — the seam's `request_pricing`,
    /// cleared on every push. Transient: never in the cursor.
    request_pricing: Option<RequestPricing>,
    /// The `(resolved_model, micro_credits)` added to `extra["credits_micro"]` by the most
    /// recent push — the seam's `push_credits`, cleared on every push. Transient: never in the
    /// cursor.
    push_credits: Option<(String, u64)>,
    /// The latest runtime facts the transcript recorded (#62): Claude Code writes the reasoning
    /// `effort` on each assistant record, a `permission-mode` record whenever the mode is set,
    /// and its `version` on every record — each changes mid-session (effort per request, the
    /// mode per `/permissions`), so the last value wins, as in the Codex family. `recorded`
    /// is declared by the adapter that builds this fold ([`MetricsAcc::recording`]), since the
    /// same fold serves the Qoder family, whose format carries a different set.
    runtime: RuntimeInfo,
    /// The client's own `cost-state` tallies, keyed by `startTime` — ONE EPOCH PER CLI PROCESS.
    /// The value is that epoch's highest `totalCostUSD`, since the figure climbs within an
    /// epoch and resets across one. Summing the values is the session tally; taking the last
    /// record is the 31x understatement described on `ReportedCost`.
    reported: std::collections::BTreeMap<i64, f64>,
    /// `startTime + totalDuration` of the latest tally seen: when the client stopped counting.
    reported_through: Option<i64>,
    /// The same end per epoch (#s687), so the window can be worked out over the epochs counted.
    reported_end: std::collections::BTreeMap<i64, i64>,
    /// The latest timestamp, in epoch seconds, of a reply this session copied from another
    /// (#s683's `copied_reply`). An epoch that began before it is the other session's tally,
    /// carried over (#s687).
    last_copy_secs: Option<i64>,
    /// The client flagged a model it could not price itself.
    reported_unknown_model: bool,
    /// Each answer's timing (#s341): Claude Code writes an answer as one line per content block,
    /// all naming its `message.id`, so the clock pairs them by that id. In the state.
    answers: AnswerClock,
}

impl MetricsAcc {
    /// A fold that declares which runtime facts its FORMAT records, by the wire's key names —
    /// the adapter's statement, not the fold's guess.
    pub(crate) fn recording(keys: &[&str]) -> Self {
        let mut acc = Self::default();
        acc.runtime.recorded = keys.iter().map(|k| k.to_string()).collect();
        acc
    }

    /// Fold an **agent-specific** metric into the accumulating [`Metrics::extra`] bag (sum by
    /// key). The seam for a Claude-only counter: call this from [`push`](Self::push) when the
    /// relevant JSON key is seen. Its first users are the compaction counters below (#108).
    pub(crate) fn bump(&mut self, key: &str, n: u64) {
        *self.extra.entry(key.to_string()).or_default() += n;
    }

    /// Record per-push credits while keeping `push_credits.1 == Δextra["credits_micro"]`
    /// even if a single record carries credits in more than one usage block (e.g. both
    /// `compactUsage` and `/message/usage`). Keeps the first model seen on that push.
    fn record_push_credits(&mut self, model: String, micro: u64) {
        if micro == 0 {
            return;
        }
        match &mut self.push_credits {
            Some((_, prev)) => *prev += micro,
            slot => *slot = Some((model, micro)),
        }
    }

    pub(crate) fn push(&mut self, v: &Value) {
        self.usage_id = None;
        self.request_pricing = None;
        self.push_credits = None;
        let field = |u: &Value, k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        // The runtime snapshot (#62): last value wins. `permission-mode` is its own record type
        // (`{"type":"permission-mode","permissionMode":"bypassPermissions"}`); `effort` rides on
        // the assistant record (top level, beside `message`), `version` on every record. The
        // qwork family's `runtime-config` head carries `reasoningEffort`/`contextWindow` under
        // the same fold — present-and-null in real stores, so they usually stay unknown.
        if v.get("type").and_then(Value::as_str) == Some("permission-mode") {
            remember_string(
                &mut self.runtime.permission_profile,
                v.get("permissionMode"),
            );
        }
        remember_string(&mut self.runtime.reasoning_effort, v.get("effort"));
        remember_string(&mut self.runtime.client_version, v.get("version"));
        if v.get("type").and_then(Value::as_str) == Some("runtime-config") {
            remember_string(&mut self.runtime.reasoning_effort, v.get("reasoningEffort"));
            // The client writes a fresh head on every picker change (23 sessions, 255 heads
            // measured 2026-11-18; 230 arrive mid-turn, naming the pick for the calls after
            // them). The per-turn `businessModelKey` matches it where present but is absent
            // on some turn-openers, so the head is the selection's source. No empty head and
            // no switch back to the router was observed; a reset written as empty would keep
            // the last pick — revisit if a client ever does.
            remember_string(&mut self.runtime.model, v.get("model"));
            if let Some(w) = v.get("contextWindow").and_then(Value::as_u64) {
                self.runtime.context_window_tokens = Some(w);
            }
        }
        // #s950: the Qoder CLI (1.1.102-hotfix.6) writes the share of its context in use on each
        // answer's usage, `context_usage_ratio`, while its head writes `contextWindow` null and its
        // four token counts are 0: the only fact a transcript holds about how full its context is.
        // Measured on denali, 2026-12-09: 22 answers, each a float from about 0.07 rising to about
        // 0.10, never falling (no compaction in that session). Its meaning, the share at that
        // answer, is read from the name and that growth. The latest answer's wins.
        if let Some(ratio) = message_usage(v)
            .and_then(|u| u.get(USAGE_CONTEXT_RATIO))
            .and_then(Value::as_f64)
            .filter(|r| r.is_finite() && *r >= 0.0)
        {
            self.runtime.context_used_ratio = Some(ratio.min(1.0));
        }
        // Compactions (#108). Both are true counters, so they fold by addition exactly like
        // tokens do — which is what lets a resumed session keep counting from the meta record
        // instead of re-reading the transcript.
        //
        // `compact_dropped` SUMS each boundary's own `pre - post` rather than reading the
        // record's `cumulativeDroppedTokens`: that field is missing from 11 of the 65
        // compactions on this machine, and the summed form reproduces it exactly where both
        // exist (594718-8617 then 725463-7015 = 1304549, the second record's own figure).
        if v.get("subtype").and_then(|x| x.as_str()) == Some("compact_boundary") {
            if let Some(m) = v.get("compactMetadata") {
                self.bump("compactions", 1);
                self.bump(
                    "compact_dropped",
                    field(m, "preTokens").saturating_sub(field(m, "postTokens")),
                );
            }
            // The summarization is a real API call the client bills and counts, but it
            // arrives on this system line's `compactUsage`, never on a `/message/usage`
            // an assistant line carries — so the usage fold below never sees it and the
            // session's token and money totals silently omit every compaction. On Qoder
            // CLI >= 1.1.86 credits live ONLY here, so without this fold that money is
            // lost entirely. Tokens and counters are the resumable state, so a resumed
            // fold keeps them without re-reading.
            if let Some(cu) = v.get(COMPACT_USAGE) {
                // The call's own id: the record's uuid, namespaced so it can never collide
                // with a `message.id/requestId`. A fork or copy carrying the same compaction
                // line then merges by id instead of counting it twice (UsageKind::Call).
                if let Some(uuid) = v.get("uuid").and_then(Value::as_str) {
                    self.usage_id = Some(format!("compact:{uuid}"));
                }
                // The line names no model. Prefer the last real model seen; before any
                // assistant line, the head's pick. `self.model` is unusable here: it can
                // hold the API-error placeholder `<synthetic>` or still be empty. Resolved
                // before checking token counts so credits-only compactions (with omitted
                // token fields) still attribute `push_credits` to the same model. With
                // neither a real model nor a pick, leave tokens uncounted (the credits
                // below still land, attributed to "") rather than invent a phantom bucket.
                let compact_model = if !self.last_real_model.is_empty() {
                    self.last_real_model.clone()
                } else {
                    self.runtime
                        .model
                        .as_deref()
                        .filter(|p| names_a_model(p))
                        .map(|p| self.named_model(p))
                        .unwrap_or_default()
                };
                // Its `input_tokens` is the whole prompt, as a Qoder CLI answer's is (#s1047), so
                // the cached part comes out of it: only the Qoder family writes `compactUsage`
                // (`qoderwork::discover`, which keeps it off Claude's record keys), and the one
                // compaction with a cache read this repository holds, the case !111 brought from a
                // Qoder CLI 1.1.86 store, has its whole pre-compaction context in its input
                // (168,685 against `preTokens` 167,713) beside a cache read of 167,287
                // (`compaction_usage_folds_its_tokens_and_credits`).
                if let Some(tokens) = usage_counts(cu).map(cached_part_out) {
                    if names_a_model(&compact_model) {
                        if tokens != TokenCounts::default() {
                            let bucket =
                                self.credit_to(&compact_model, true, carries_credits(cu), tokens);
                            // #s883: the summarization is a call of its own, US-only only where
                            // its own usage says so.
                            if us_inference(cu) {
                                bucket.us_inference += tokens.into();
                            }
                        } else {
                            // Counts read at zero open no bucket here, as before, and are still
                            // usage reported (#s869).
                            self.usage_reported_for(&compact_model);
                        }
                    }
                }
                let billable = cu.get("billable").and_then(Value::as_bool).unwrap_or(true);
                if let Some(c) = cu.get(USAGE_CREDITS).and_then(Value::as_f64) {
                    // Read before the guard: a zero or unbillable credit is reported (#s869). On
                    // Qoder CLI >= 1.1.86 the credits live ONLY here.
                    self.saw_readable_usage = true;
                    if billable && c > 0.0 {
                        let micro = (c * 1e6).round() as u64;
                        self.bump("credits_micro", micro);
                        self.record_push_credits(compact_model, micro);
                    }
                }
            }
        }
        // The client's own cost tally (#240). Keyed by `startTime` because each CLI PROCESS
        // gets its own epoch and `totalCostUSD` RESETS across one — so the per-epoch MAXIMUM
        // is that process's final figure and the sum over epochs is the session's. These
        // records carry no `timestamp`, so when the client stopped counting has to be derived
        // as `startTime + totalDuration`.
        if v.get("type").and_then(Value::as_str) == Some("cost-state") {
            if let (Some(start), Some(cost)) = (
                v.get("startTime").and_then(Value::as_i64),
                v.get("totalCostUSD").and_then(Value::as_f64),
            ) {
                let slot = self.reported.entry(start).or_insert(cost);
                if cost > *slot {
                    *slot = cost;
                }
                let end = start + v.get("totalDuration").and_then(Value::as_i64).unwrap_or(0);
                if self.reported_through.is_none_or(|t| end > t) {
                    self.reported_through = Some(end);
                }
                let last = self.reported_end.entry(start).or_insert(end);
                if end > *last {
                    *last = end;
                }
                if v.get("hasUnknownModelCost")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    self.reported_unknown_model = true;
                }
            }
        }
        // The model THIS message ran on — not `self.model`, which is only the last seen.
        let recorded = v.pointer("/message/model").and_then(|x| x.as_str());
        let m = self.named_model(recorded.unwrap_or(&self.model));
        // A reply another session's request produced (#s683) is priced in that session alone.
        if let Some(u) = message_usage(v).filter(|_| !copied_reply(v)) {
            // Three distinct buckets so the footer can tell them apart: new input,
            // cache writes (new content, cached on first sight), and cache reads
            // (the whole context re-read every turn — the dominant number, kept
            // separate so it doesn't drown out genuinely-new input).
            // Whether a count was read at all is what makes this usage reported (#s869), once it
            // is credited below to a bucket naming a model.
            let read = usage_tokens(u);
            let seen = read.unwrap_or_default();
            // One API call may arrive as several lines carrying the same `usage`; credit
            // only what grew since this call was last seen (see `last_usage_key`). A line
            // that names no call at all falls back to the old add-everything behaviour, so
            // this is never worse than before it — measured at 0 of 88,027 lines locally,
            // since `message.id` is always present.
            let key = v.pointer("/message/id").and_then(|x| x.as_str()).map(|id| {
                match v.get("requestId").and_then(|x| x.as_str()) {
                    Some(r) => format!("{id}\u{0}{r}"),
                    None => id.to_string(),
                }
            });
            // The same call, printable: the key above keeps its NUL form because parked
            // cursors compare against it.
            self.usage_id = v.pointer("/message/id").and_then(|x| x.as_str()).map(|id| {
                match v.get("requestId").and_then(|x| x.as_str()) {
                    Some(r) => format!("{id}/{r}"),
                    None => id.to_string(),
                }
            });
            // The guard compares the RECORDED name, not the resolved one: a head rename
            // between two lines of one call is still that call, so the second line adds
            // only growth instead of re-crediting under the new pick.
            let guard_model = recorded.unwrap_or(m.as_str());
            let repeat = key.is_some()
                && self.last_usage_key == key
                && self.last_usage_model.as_deref() == Some(guard_model);
            let credit = if repeat {
                // Per-field growth. `saturating_sub` because a repeat is never expected to
                // report LESS, and if one ever does, crediting zero beats underflowing.
                TokenCounts {
                    input: seen.input.saturating_sub(self.credited.input),
                    cache_creation: seen
                        .cache_creation
                        .saturating_sub(self.credited.cache_creation),
                    cache_read: seen.cache_read.saturating_sub(self.credited.cache_read),
                    output: seen.output.saturating_sub(self.credited.output),
                    cache_creation_1h: seen
                        .cache_creation_1h
                        .saturating_sub(self.credited.cache_creation_1h),
                    ..Default::default()
                }
            } else {
                seen
            };
            // Per-field max, so a repeat that grew in one field and shrank in another
            // can never be re-credited for the shrunk one later in the same group.
            let prior = self.credited;
            self.credited = if repeat {
                TokenCounts {
                    input: self.credited.input.max(seen.input),
                    cache_creation: self.credited.cache_creation.max(seen.cache_creation),
                    cache_read: self.credited.cache_read.max(seen.cache_read),
                    output: self.credited.output.max(seen.output),
                    cache_creation_1h: self.credited.cache_creation_1h.max(seen.cache_creation_1h),
                    ..Default::default()
                }
            } else {
                seen
            };
            if !repeat {
                self.last_usage_key = key;
                self.last_usage_model = Some(guard_model.to_string());
                self.credited_advisors = 0;
            }
            // A model priced by prompt length (#s47: Claude Haiku 5.5, 5x over 100,000) takes
            // the whole request's tokens into the long subset when its prompt is over the line.
            // The prompt is the call's, so a repeat is judged by what the call has credited in
            // all; one whose prompt grew across the line moves the call's earlier credit too.
            let over = long_prompt_over(&m).map(|over| {
                (
                    self.credited.prompt() > over,
                    repeat && prior.prompt() > over,
                )
            });
            let long = over.and_then(|(now, before)| match (now, before) {
                (true, true) => Some(credit),
                (true, false) => Some(self.credited),
                (false, _) => None,
            });
            // The same judgement as this push's billing class (#s56), for a consumer that keeps
            // classes beside its token deltas — set only for a model whose price depends on the
            // request, where a class changes the price: by prompt length (#s47) or by speed
            // (#s78). The tier is the one the provider returned, confirmed only on the standard
            // speed — except fast mode, which the request records as its SPEED ("fast") and the
            // catalog prices for Fable 5.2, Mythos 5.2, Opus 5.5, Opus 5 and Opus 4.8
            // (`prices_fast`): that is a confirmed Fast. Claude's service_tier "priority" is the
            // Priority Tier, not fast mode, and stays unpriced. A
            // repeat whose prompt crossed the line moved the call's earlier credit into the long
            // subset, which no class of this delta can say, so it has none.
            let fast_rule = prices_fast(&m);
            let class = |long_context: Option<bool>| {
                let tier = u.get("service_tier").and_then(Value::as_str);
                let speed = u.get("speed").and_then(Value::as_str);
                if fast_rule && speed == Some("fast") {
                    return RequestPricing {
                        tier: ServiceTier::Fast,
                        long_context,
                        tier_confirmed: true,
                    };
                }
                RequestPricing {
                    tier: match tier {
                        Some("priority") | None => ServiceTier::Unknown,
                        Some(t) => ServiceTier::from_recorded(t),
                    },
                    long_context,
                    tier_confirmed: tier.is_some() && speed.is_none_or(|s| s == "standard"),
                }
            };
            self.request_pricing = match over {
                Some(_) => over
                    .filter(|&(now, before)| {
                        credit != TokenCounts::default() && !(now && repeat && !before)
                    })
                    .map(|(now, _)| class(Some(now))),
                None if fast_rule && credit != TokenCounts::default() => Some(class(None)),
                None => None,
            };
            let bucket = self.credit_to(&m, read.is_some(), carries_credits(u), credit);
            if let Some(long) = long {
                bucket.long_prompt += long.into();
            }
            // #s883: an answer that ran US-only keeps its tokens, and their long part, in the
            // subset the catalog's data-residency rule prices. Recorded whatever the model: the
            // rule decides which models pay it. A repeat that moved the call's earlier credit into
            // the long part moves it in this subset too.
            let us = us_inference(u);
            if us {
                bucket.us_inference += UsInference {
                    long_prompt: long.map(Into::into).unwrap_or_default(),
                    ..credit.into()
                };
            }
            // #s447: an advisor call credited here is a second request in this push's delta. A
            // consumer prices every model of the push in its class (agent-metrics does), so the
            // class goes wherever it would change an advisor's price: a Fast class over an
            // advisor the catalog prices fast (a Fable 5.2 advisor would bill at 2x), or a long
            // prompt over one priced by prompt length. Elsewhere it prices the advisor as the
            // default does, and the main call keeps its exact class (the advisor call's first line
            // carries most of the main call's tokens). Where it goes, both price at the default
            // class, each flagged as an estimate where its price depends on the request.
            let advisors = self.credit_advisors(u, us);
            if let Some(class) = self.request_pricing {
                let scales = |advisor: &String| {
                    (class.tier == ServiceTier::Fast && prices_fast(advisor))
                        || (class.long_context == Some(true) && long_prompt_over(advisor).is_some())
                };
                if advisors.iter().any(scales) {
                    self.request_pricing = None;
                }
            }
            // Qoder's opaque model aliases cannot be priced from token counts; `credits`
            // supply its cost independently, as micro-credits in `credits_micro`. Real Claude usage
            // has no such field; current QoderWork usage does, and intentionally shares this
            // path with Qoder CLI.
            // `billable:false` lines are skipped — the published rule is that failed calls
            // deduct nothing — and `credits` (the actual deduction) is read over
            // `original_credits` (the pre-adjustment figure).
            let billable = u.get("billable").and_then(|x| x.as_bool()).unwrap_or(true);
            if let Some(c) = u.get(USAGE_CREDITS).and_then(|x| x.as_f64()) {
                // Read before the guard: a zero or unbillable credit is reported (#s869).
                self.saw_readable_usage = true;
                if billable && c > 0.0 {
                    let micro = (c * 1e6).round() as u64;
                    self.bump("credits_micro", micro);
                    self.record_push_credits(m.clone(), micro);
                }
            }
            // #s662: what the agent itself figured a call cost, in US dollars, as the Qwenwork
            // opencode mirror writes it (`cost_usd`, only where above zero), into micro-dollars
            // in `cost_usd_micro`. Claude Code writes no such key.
            if let Some(c) = u.get(USAGE_COST_USD).and_then(|x| x.as_f64()) {
                // Read before the guard, as credits are (#s869).
                self.saw_readable_usage = true;
                if billable && c.is_finite() && c > 0.0 {
                    self.bump("cost_usd_micro", (c * 1e6).round() as u64);
                }
            }
        }
        // Whether this session ANSWERED at all (#s869) — the population the unpriced rule
        // reads. `recorded` and not `m`: the resolved name falls back to `self.model`, so a
        // record naming nothing would borrow the last answer's model and count as one.
        if v.get("type").and_then(Value::as_str) == Some("assistant")
            && !copied_reply(v)
            && recorded.is_some_and(names_a_model)
        {
            self.saw_model_answer = true;
        }
        if v.pointer("/message/model")
            .and_then(|x| x.as_str())
            .is_some()
        {
            if names_a_model(&m) {
                self.last_real_model = m.clone();
            }
            self.model = m;
        }
        if let Some(ts) = v.get("timestamp").and_then(|x| x.as_str()) {
            if let Some(secs) = parse_ts(ts) {
                self.span.observe(secs);
                if copied_reply(v) && self.last_copy_secs.is_none_or(|c| secs > c) {
                    self.last_copy_secs = Some(secs);
                }
            }
        }
        self.time_answer(v);
    }

    /// The Qoder family's assistant records name the ROUTER ("auto"), while the model the
    /// person picked is written reliably in the `runtime-config` head — so a record naming the
    /// router buckets under the head's selection. A record naming a model of its own keeps
    /// it, and a head naming the router itself (or nothing) renames nothing.
    fn named_model(&self, recorded: &str) -> String {
        match self.runtime.model.as_deref() {
            Some(pick) if recorded == "auto" && pick != "auto" => pick.to_string(),
            _ => recorded.to_string(),
        }
    }

    /// Fold the line into [`answers`](Self::answers): an assistant line is a part of the answer
    /// its `message.id` names, and every user line a request (a prompt, a tool result, or a meta
    /// record the client writes with one). A `<synthetic>` record is the client's own (an API
    /// error it reports), not an answer. A sub-agent's lines are read like any: its own file
    /// marks every one `isSidechain` (no parent file on this box held such lines among its own,
    /// 0 of 109, 2026-10-30).
    ///
    /// The Qoder family bills in `credits`, and a usage that carries them zeroed its token counts
    /// for a while but not since: QoderWork 1.1.26's usage beside credits read 0 in every line
    /// from 2026-08-30 to 2026-09-03 and has held the model's real counts from 2026-09-04, the
    /// same release throughout (179,405 lines on one box, 2026-11-01); every Qoder 1.1.69-1.1.80
    /// line beside credits held a real count. So a credited usage's output count is taken when it
    /// is above 0; a 0 beside credits is no count, never a false 0.
    fn time_answer(&mut self, v: &Value) {
        let ts = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(epoch_secs);
        let model = self.named_model(
            v.pointer("/message/model")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        let id = v.pointer("/message/id").and_then(Value::as_str);
        let line = match (v.get("type").and_then(Value::as_str), id) {
            // A copied reply (#s683) is the answer of the session whose request produced it.
            (Some("assistant"), Some(_)) if copied_reply(v) => AnswerLine::Other,
            (Some("assistant"), Some(id)) if model != "<synthetic>" => AnswerLine::Part {
                id: id.to_string(),
                model,
                output_tokens: message_usage(v).and_then(|u| {
                    let n = u.get("output_tokens").and_then(Value::as_u64)?;
                    (n > 0 || u.get(USAGE_CREDITS).is_none()).then_some(n)
                }),
            },
            (Some("user"), _) => AnswerLine::Request,
            _ => AnswerLine::Other,
        };
        self.answers.line(ts, line);
    }

    /// A line the consumer could not read (the seam's `malformed_line`): it may have been the
    /// request the next answer answers or that answer's first line, so neither its `sent` nor its
    /// `first` is known.
    pub(crate) fn malformed_line(&mut self) {
        self.answers.unread();
    }

    /// The seam's `answer`: the answer the most recent push ended.
    pub(crate) fn answer(&self) -> Option<AnswerTiming> {
        self.answers.ended().cloned()
    }

    /// The seam's `open_answer`: the answer whose lines may still be arriving.
    pub(crate) fn open_answer(&self) -> Option<AnswerTiming> {
        self.answers.open().cloned()
    }

    /// Running per-model totals, the counter bag and the observed span (#96 §7).
    pub(crate) fn totals(&self) -> claude_replay_engine::seam::MetricsTotals {
        (
            self.per_model.clone(),
            self.extra.clone(),
            self.span.endpoints().map(|(a, b)| (a as f64, b as f64)),
        )
    }

    /// Credit `tokens` of reported usage to `model`'s bucket, opening it — the one way a push
    /// credits `per_model` (a resume's `restore` and `reseed` write it whole). `reported` says
    /// a key was read for them ([`usage_tokens`] gave `Some`), which marks the session's usage
    /// reported (#s869), at zero too. Counts above zero mark it whatever the caller says: they
    /// are what a figure is made of, so a future read site that passed `false` still cannot
    /// give a figure without the flag. `credited` says the block carrying them priced itself in
    /// the agent's own credits ([`carries_credits`]); tokens from any other block set
    /// [`uncredited_tokens`](Self::uncredited_tokens) (#s1099). Every caller says, so no read site
    /// can leave it out.
    fn credit_to(
        &mut self,
        model: &str,
        reported: bool,
        credited: bool,
        tokens: TokenCounts,
    ) -> &mut TokenCounts {
        if reported || tokens != TokenCounts::default() {
            self.usage_reported_for(model);
        }
        if !credited && tokens != TokenCounts::default() {
            self.uncredited_tokens = true;
        }
        let bucket = self.per_model.entry(model.to_string()).or_default();
        *bucket += tokens;
        bucket
    }

    /// Mark usage read for `model` as reported (#s869), unless `model` names no model: counts
    /// under an empty name or `<synthetic>` can never be priced, so they report nothing.
    fn usage_reported_for(&mut self, model: &str) {
        if names_a_model(model) {
            self.saw_readable_usage = true;
        }
    }

    /// Credit the advisor calls a record's `usage.iterations` carries (#s361). The list has an
    /// entry per inference inside the call: a `message` entry is the call's own, already in the
    /// usage around it, and an `advisor_message` entry is another model the agent consulted, on its
    /// own model and its own tokens, which the usage around it does NOT include. Measured
    /// 2026-11-05 (Claude Code 2.1.318): priced from these entries, 47 of 50 per-model rows land
    /// within 1% of the client's own `modelUsage` figure, and a session's main model matches that
    /// figure to four decimals without them. The repeat lines of a call carried the same list on
    /// all 11,229 repeats measured; an entry past the count credited so far still counts, should a
    /// later line add one.
    /// An entry that names no model cannot be priced and is passed over. A type this fold does not
    /// know reports to `--unknown` (`note_unknown_record_keys`).
    /// The advisor models it credited tokens to: the new advisor calls that rode in this push.
    /// An entry is US-only where it says so itself, else where the call around it ran US-only
    /// (`call_us`, #s883): the page bills the residency factor on every token of a request that
    /// names `us`, and the entries measured carry no `inference_geo` of their own.
    fn credit_advisors(&mut self, usage: &Value, call_us: bool) -> Vec<String> {
        let Some(entries) = usage.get("iterations").and_then(Value::as_array) else {
            return Vec::new();
        };
        let advisors: Vec<&Value> = entries
            .iter()
            .filter(|e| e.get("type").and_then(Value::as_str) == Some("advisor_message"))
            .collect();
        let mut credited = Vec::new();
        for entry in advisors.iter().skip(self.credited_advisors) {
            let Some(model) = entry.get("model").and_then(Value::as_str) else {
                continue;
            };
            let read = usage_tokens(entry);
            let tokens = read.unwrap_or_default();
            if tokens != TokenCounts::default() {
                credited.push(model.to_string());
            }
            // An advisor entry carries no credits of its own, whatever its call carries.
            let bucket = self.credit_to(model, read.is_some(), false, tokens);
            let long = long_prompt_over(model).is_some_and(|over| tokens.prompt() > over);
            if long {
                bucket.long_prompt += tokens.into();
            }
            let us = match entry.get(USAGE_INFERENCE_GEO) {
                Some(_) => us_inference(entry),
                None => call_us,
            };
            if us {
                bucket.us_inference += UsInference {
                    long_prompt: if long {
                        tokens.into()
                    } else {
                        Default::default()
                    },
                    ..tokens.into()
                };
            }
        }
        self.credited_advisors = self.credited_advisors.max(advisors.len());
        credited
    }

    /// The resumable snapshot. Overrides the seam default (which stores bare
    /// [`totals`](Self::totals)) because the repeat-collapsing guard must cross a resume
    /// boundary: park a cursor between lines 2 and 3 of one message's group and a guard
    /// that reset to `None` would treat line 3 as a fresh call and credit it again —
    /// turning the 2x over-count into a smaller, harder-to-spot one.
    /// The seam's `usage_id` for the most recent push.
    pub(crate) fn usage_id(&self) -> Option<String> {
        self.usage_id.clone()
    }

    /// The seam's `request_pricing` for the most recent push.
    pub(crate) fn request_pricing(&self) -> Option<RequestPricing> {
        self.request_pricing
    }

    /// The seam's `push_credits` for the most recent push.
    pub(crate) fn push_credits(&self) -> Option<(&str, u64)> {
        self.push_credits.as_ref().map(|(m, c)| (m.as_str(), *c))
    }

    pub(crate) fn state(&self) -> Value {
        serde_json::json!({
            "totals": self.totals(),
            "last_usage_key": self.last_usage_key,
            "last_usage_model": self.last_usage_model,
            "model": self.model,
            "last_real_model": self.last_real_model,
            "saw_model_answer": self.saw_model_answer,
            "saw_readable_usage": self.saw_readable_usage,
            "uncredited_tokens": self.uncredited_tokens,
            "credited": self.credited,
            "credited_advisors": self.credited_advisors,
            "runtime": self.runtime,
            "reported": self.reported.iter().map(|(k, v)| (k.to_string(), *v))
                .collect::<std::collections::BTreeMap<String, f64>>(),
            "reported_through": self.reported_through,
            "reported_end": self.reported_end.iter().map(|(k, v)| (k.to_string(), *v))
                .collect::<std::collections::BTreeMap<String, i64>>(),
            "last_copy_secs": self.last_copy_secs,
            "reported_unknown_model": self.reported_unknown_model,
            "answers": self.answers,
        })
    }

    /// Restore [`state`](Self::state). Unrecognized input is ignored — a cursor is a cache,
    /// and an unreadable one is a cold start, never an error.
    pub(crate) fn restore(&mut self, state: &Value) {
        self.push_credits = None;
        // Cursors parked by <= v1.69.0 hold a bare `MetricsTotals`, not this object. They
        // must still reseed: silently restoring NOTHING would leave a resumed fold counting
        // only the tail of its transcript, which is a worse (and invisible) error than the
        // over-count this guard exists to fix.
        let totals = match state.get("totals") {
            Some(t) => t.clone(),
            None => state.clone(),
        };
        let Ok((tokens, extra, span)) =
            serde_json::from_value::<claude_replay_engine::seam::MetricsTotals>(totals)
        else {
            return;
        };
        self.reseed(tokens, extra, span);
        self.last_usage_key = state
            .get("last_usage_key")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        // The last model seen (#s51): without it a resume whose remaining lines hold no
        // assistant record ended with no model at all, where a cold fold names one. A cursor
        // parked before it existed keeps the old behaviour.
        if let Some(model) = state.get("model").and_then(|x| x.as_str()) {
            self.model = model.to_string();
        }
        // A cursor parked before this key existed falls back to the restored model when it
        // names a real one, so an old resume keeps attributing compactions sensibly.
        self.last_real_model = state
            .get("last_real_model")
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if self.model.is_empty() || self.model == "<synthetic>" {
                    String::new()
                } else {
                    self.model.clone()
                }
            });
        // A cursor parked before these two keys existed cannot say whether the prefix answered
        // or reported anything, and guessing either way would let a resumed fold disagree with
        // a cold one about the same session. So an old cursor falls back to the ONE pair that
        // cannot fire the rule, which is exactly today's output. `FOLD_VERSION` moved with this
        // change and a cursor folded under another version is rejected cold, so no such cursor
        // is read in practice: this is the belt to that braces.
        match (
            state.get("saw_model_answer").and_then(Value::as_bool),
            state.get("saw_readable_usage").and_then(Value::as_bool),
        ) {
            (Some(answered), Some(reported)) => {
                self.saw_model_answer = answered;
                self.saw_readable_usage = reported;
            }
            _ => {
                self.saw_model_answer = false;
                self.saw_readable_usage = true;
            }
        }
        // A cursor parked before #s1099 cannot say whether its tokens came with credits, so
        // `reseed` above counted any tokens as uncredited, which is the mark as it was.
        if let Some(uncredited) = state.get("uncredited_tokens").and_then(Value::as_bool) {
            self.uncredited_tokens = uncredited;
        }
        self.last_usage_model = state
            .get("last_usage_model")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        self.credited = state
            .get("credited")
            .and_then(|x| serde_json::from_value::<TokenCounts>(x.clone()).ok())
            .unwrap_or_default();
        self.credited_advisors = state
            .get("credited_advisors")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        if let Some(mut runtime) = state
            .get("runtime")
            .and_then(|v| serde_json::from_value::<RuntimeInfo>(v.clone()).ok())
        {
            runtime.recorded = std::mem::take(&mut self.runtime.recorded);
            self.runtime = runtime;
        }
        // The epoch map is keyed by i64 but JSON objects key by string, so it round-trips as
        // strings. A key that will not parse is dropped rather than failing the restore: a
        // cursor is a cache, and the fold re-reads the record on the next pass anyway.
        if let Some(map) = state.get("reported").and_then(Value::as_object) {
            self.reported = map
                .iter()
                .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_f64()?)))
                .collect();
        }
        self.reported_through = state.get("reported_through").and_then(Value::as_i64);
        if let Some(map) = state.get("reported_end").and_then(Value::as_object) {
            self.reported_end = map
                .iter()
                .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_i64()?)))
                .collect();
        }
        self.last_copy_secs = state.get("last_copy_secs").and_then(Value::as_i64);
        self.reported_unknown_model = state
            .get("reported_unknown_model")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // A cursor parked before #s341 holds no clock: the answer whose line comes next may have
        // begun before it, so that one answer's start is not known.
        self.answers = state
            .get("answers")
            .and_then(|a| serde_json::from_value::<AnswerClock>(a.clone()).ok())
            .unwrap_or_else(AnswerClock::resumed_blind);
    }

    /// Re-seed a resumed accumulator (#96 §7).
    pub(crate) fn reseed(
        &mut self,
        tokens: std::collections::BTreeMap<String, TokenCounts>,
        extra: std::collections::BTreeMap<String, u64>,
        span: Option<(f64, f64)>,
    ) {
        // Totals alone cannot say which tokens came with credits (#s1099), so a reseeded fold
        // counts any tokens as uncredited, which keeps the mark as it was. `restore` reads the
        // cursor's own record over it.
        self.uncredited_tokens = tokens.values().any(|c| *c != TokenCounts::default());
        self.per_model = tokens;
        self.extra = extra;
        self.span
            .set_endpoints(span.map(|(a, b)| (a as i64, b as i64)));
    }

    pub(crate) fn finish(self) -> Metrics {
        let duration_secs = self.span.duration_secs();
        // Cost is the SUM over models (#104) — pricing the whole session at one model's rate
        // is wrong whenever it switched, and 4.7% of measured sessions did.
        let (cost_usd, cost_partial) = total_cost(&self.per_model);
        // A credit-billed agent (Qoder) already MEASURED what it charged, so its own figure
        // beats an estimate priced off the token counts it zeroed — converted at the published
        // plan rate (design/qoder-credits-usd.md). `.or(…)` and not a sum: two currencies for
        // one session's money would double-count (INV-3). Claude never writes the key, so it
        // and historical QoderWork sessions without credits stay bit-for-bit what
        // they were (INV-2); current QoderWork sessions with credits intentionally take this
        // path too.
        // The same holds for an agent that reports its own dollar figure (#s662): it beats the
        // estimate, and credits, a measured deduction, beat it.
        let credits = credits_cost(&self.extra);
        // Where the credits are the figure and every token came from a call that priced itself in
        // them, the tokens leave nothing out of it, so they set no lower-bound mark even under a
        // model no catalog prices (#s1099, Hong's choice on #s1098). A Qoder session whose
        // compaction wrote real counts under `qmodel_latest` read `≥` beside a figure that was
        // already whole. Any token from a block without credits keeps the mark as it was, priced
        // model or not: the figure is the credits alone (INV-3), so those tokens are not in it,
        // and a mixed session keeps the mark it had. This only ever drops a mark, never adds one.
        // With no credits figure the mark is what it was (INV-2): a session whose every credit
        // was zero or unbillable has no figure to stand for its tokens, and stays unpriced.
        let cost_partial = cost_partial && (credits.is_none() || self.uncredited_tokens);
        let cost_usd = credits.or_else(|| stated_cost(&self.extra)).or(cost_usd);
        // A session that ANSWERED and reported nothing at all is UNPRICED, not a measured zero
        // (#s869, Hong's decision on #s864). A native Qoder or Qwenwork client computes its four
        // token counts per answer and writes them only into its own log segments, so such a
        // session showed `0 in · 0 out` and no cost — and the monitor's ledger gave it no entry,
        // leaving a project total that omits a whole agent's spend reading as complete. The word
        // `unpriced` is one a reader already meets, and `cost_partial` is what the ledger turns
        // into a lower bound on every total holding it.
        //
        // `cost_usd` never moves (INV-2 in design/qoder-credits-usd.md): nothing was reported, so
        // there is nothing to price. Only the marker changes, and only here. The assert holds by
        // construction: the flag is set wherever the fold reads usage into something that can
        // price (`credit_to`, the `credits` and `cost_usd` reads), not from a list beside them.
        let cost_partial = if self.saw_model_answer && !self.saw_readable_usage {
            debug_assert!(
                cost_usd.is_none(),
                "nothing the cost reads was reported, so no figure can exist: {cost_usd:?}"
            );
            true
        } else {
            cost_partial
        };
        // The flat totals keep their meaning: the sum across models. Every existing consumer
        // reads these unchanged.
        let mut tot = TokenCounts::default();
        for c in self.per_model.values() {
            tot += *c;
        }
        let mut m = Metrics::default();
        m.input_tokens = tot.input;
        m.cache_creation_tokens = tot.cache_creation;
        m.cache_read_tokens = tot.cache_read;
        m.output_tokens = tot.output;
        m.model = self.model;
        m.duration_secs = duration_secs;
        m.cost_usd = cost_usd;
        m.cost_partial = cost_partial;
        m.extra = self.extra;
        m.per_model = self.per_model;
        m.runtime = self.runtime;
        // The client's own tally (#240). Summed over epochs, never the last record — see
        // `ReportedCost`. Nothing here feeds `cost_usd`: our own per-call sum is the figure
        // that covers the WHOLE transcript, and this one is a window of it. Measured, the two
        // agree to 0.01% where it covers the whole transcript (`ReportedCost`), which is what
        // makes it worth showing beside ours.
        // The window is COMPLETE only if it reaches both ends of the session's own span. The
        // span is in seconds and the client's figures in milliseconds; a minute of slack at
        // each end keeps a tally written moments before the last record from reading as
        // partial, which would be a distinction without a difference to a reader.
        const SLACK_MS: i64 = 60_000;
        // An epoch that began before the last reply this session copied from another (#s687) is
        // that session's tally, carried over: Claude Code 2.1.331 restores the cost state of the
        // session a move or a fork came from, its `startTime` included, and counts on from it.
        // So its figure is the other session's spend at the move plus this one's, and the part
        // that is this session's is in the other's transcript alone, which a fold of this one
        // cannot read. It is left out rather than shown as this session's. Measured on denali,
        // 2026-11-24: the moved session c063a2f0's only epoch began 6.6 hours before its first
        // own reply and read $26.02, $24.00 of it the parent's at the move; across 26 recent
        // transcripts nothing else had an epoch older than a copied reply. A session with no
        // copies keeps every epoch (a resume restores its own epoch and counts on in it).
        // One miss is known and is the old behaviour: a fork taken at an earlier message copies the
        // replies up to it only, so a parent epoch that began after that point is kept, with the
        // parent's later spend in it. The unknown-model flag is still the whole session's.
        // REVISIT: subtract the parent's tally at the move where both files are read, to show
        // this session's part.
        let carried = |start: i64| self.last_copy_secs.is_some_and(|c| start < c * 1000);
        let kept: Vec<(i64, f64)> = self
            .reported
            .iter()
            .filter(|(start, _)| !carried(**start))
            .map(|(start, usd)| (*start, *usd))
            .collect();
        let from_ms = kept.first().map(|(start, _)| *start);
        // The end of the epochs counted; a cursor parked before #s687 holds no ends, and then the
        // latest end seen stands, as it did.
        let through_ms = if self.reported_end.is_empty() {
            self.reported_through.filter(|_| !kept.is_empty())
        } else {
            kept.iter()
                .filter_map(|(start, _)| self.reported_end.get(start).copied())
                .max()
        };
        let complete = match (self.span.endpoints(), from_ms, through_ms) {
            (Some((start, end)), Some(from), Some(through)) => {
                from <= start * 1000 + SLACK_MS && through + SLACK_MS >= end * 1000
            }
            _ => false,
        };
        m.reported_cost = (!kept.is_empty()).then(|| ReportedCost {
            usd: kept.iter().map(|(_, usd)| usd).sum(),
            epochs: kept.len() as u32,
            from_ms,
            through_ms,
            complete,
            unknown_model: self.reported_unknown_model,
        });
        m
    }
}

/// Whether a model name names a model (#s869): not empty, and not `<synthetic>`, the client's
/// placeholder on its own API-error records. The fold's one notion of "no model": the last real
/// model, a compaction's pick, an answer, and usage reported all ask it. No price table names
/// either, so counts under them never give a figure.
fn names_a_model(model: &str) -> bool {
    !model.is_empty() && model != "<synthetic>"
}

/// Whether a usage object priced its own call in the agent's credits (#s1099): it carries a
/// `credits` number, as a Qoder CLI or QoderWork answer's usage and a compaction's `compactUsage`
/// do. The read the credits fold makes, at key presence: a zero or a `billable:false` figure is
/// the client's own price for the call too (a failed call is billed nothing), so its tokens are
/// covered as well. Claude Code writes no such key.
fn carries_credits(usage: &Value) -> bool {
    usage.get(USAGE_CREDITS).and_then(Value::as_f64).is_some()
}

/// Whether a usage object says its call ran US-only (#s883). Any other word (`global`,
/// `not_available`, a region not yet seen) or none is priced at the standard rates; the census
/// reports a word it has not seen (`usage_value_known` in `model.rs`).
fn us_inference(usage: &Value) -> bool {
    usage.get(USAGE_INFERENCE_GEO).and_then(Value::as_str) == Some(INFERENCE_GEO_US)
}

/// The tokens of a usage block, or of an `advisor_message` entry, which has the same keys. The
/// aggregate `cache_creation_input_tokens` stays the count of what was written; `cache_creation`
/// says how much of it went to the 1-hour cache (#s359), which costs more. That is what was BILLED,
/// not `promptCacheRequested`, what the client asked for. Measured 2026-11-05 over 851.4M written:
/// 428.4M at 1 hour, 413.0M at 5 minutes, summing to the aggregate, and 10.0M on records with no
/// `cache_creation`, which price at the 5-minute rate as every other family's do. A split larger
/// than its aggregate, none seen, is held to it, so the count stays a subset.
///
/// `None` when not one of those keys holds a count the cost can read (`as_u64`: a `null` or a
/// string is no count), and `Some` — at zero too — when one does: whether usage was REPORTED
/// (#s869) is this function's own reads, so it cannot drift from what the cost takes.
///
/// #s1047: a usage object that carries the context share (`context_usage_ratio`, the Qoder CLI's
/// from 1.1.102) reports `input_tokens` as the whole prompt, the cached part inside it, as Codex's
/// input holds its cached input: agent-metrics' audit (its #s2248) measured input never below the
/// cache read and input over the ratio exactly the 200,000-token window, on 675 answers of 4
/// sessions. Such counts are read apart by [`cached_part_out`]. Every usage without the key reads
/// as written: Claude Code's, the QoderWork family's own stores', and the Qwenwork chats mirrored
/// from opencode, whose input is written beside its cache read. A compaction's `compactUsage` is
/// the caller's to read (see `push`), as a whole prompt whether or not it carries the ratio. The
/// Qoder CLI 1.1.102 writes the ratio there too (#s1095: about 0.88 on the one compaction denali's
/// store held, 2026-12-17), the share in use BEFORE the compaction, which the context reading
/// never takes: it reads an answer's usage alone.
fn usage_tokens(usage: &Value) -> Option<TokenCounts> {
    let tokens = usage_counts(usage)?;
    let whole_prompt = usage.get(USAGE_CONTEXT_RATIO).is_some_and(Value::is_number);
    Some(if whole_prompt {
        cached_part_out(tokens)
    } else {
        tokens
    })
}

/// #s1047: counts whose `input_tokens` is the whole prompt, as the fold keeps them, every part
/// apart. The cache read comes out of the input where the input holds it, and then the cache write
/// where what is left holds that too: a whole prompt holds both, though no Qoder answer with a
/// non-zero write has been seen. An input below its cache read cannot be a whole prompt, and is
/// kept as written.
fn cached_part_out(mut tokens: TokenCounts) -> TokenCounts {
    if tokens.input >= tokens.cache_read {
        tokens.input -= tokens.cache_read;
        if tokens.input >= tokens.cache_creation {
            tokens.input -= tokens.cache_creation;
        }
    }
    tokens
}

/// The counts of a usage object exactly as written; [`usage_tokens`] says how they are read.
fn usage_counts(usage: &Value) -> Option<TokenCounts> {
    let mut read = false;
    let mut count = |n: Option<&Value>| {
        let n = n.and_then(Value::as_u64);
        read |= n.is_some();
        n.unwrap_or(0)
    };
    let cache_creation = count(usage.get("cache_creation_input_tokens"));
    let tokens = TokenCounts {
        input: count(usage.get("input_tokens")),
        cache_creation,
        cache_read: count(usage.get("cache_read_input_tokens")),
        output: count(usage.get("output_tokens")),
        cache_creation_1h: count(
            usage
                .get(USAGE_CACHE_CREATION)
                .and_then(|c| c.get("ephemeral_1h_input_tokens")),
        )
        .min(cache_creation),
        ..Default::default()
    };
    read.then_some(tokens)
}

/// Whether a record is a reply ANOTHER session's API request produced, copied into this one
/// (#s683). Claude Code 2.1.331 opens a session moved (#s294) or forked from another with that
/// session's records, each `sessionId` rewritten to the new session, and tags every copied
/// assistant record with `requestSessionId`: the session whose request produced the reply, the
/// one it was billed to. So a record whose key names another session than its own `sessionId`
/// is a copy, priced and timed in the session it names, never here; the record is still drawn.
/// Measured on denali, 2026-11-24: one move copied 330 calls (567 lines), each with the same
/// usage in both files, and every sum over sessions counted them twice. A key naming the
/// record's own session counts as before, and so does a record with no key, which is how a
/// session's own replies are written, and how older clients wrote any copy (those it cannot
/// tell apart). So does a record with the key and no `sessionId` to compare it with (none met):
/// as a line naming no call, it keeps the add-everything behaviour, never pricing a reply at
/// nothing on a guess.
///
/// Older clients copied without the key, and their copies are told apart all the same (#s688):
/// the clients met (2.1.218 to 2.1.331) also write `session_id` on most of a session's replies,
/// the session the reply was made in, and a copy keeps the parent's there while its `sessionId`
/// is rewritten. Measured on hong-devserver,
/// 2026-11-24, over every Claude transcript (1,353,275 replies): `session_id` differed from
/// `sessionId` on exactly the 7,521 copy lines of 12 forks (clients 2.1.287 to 2.1.310, 3,588
/// calls, about $456 counted in both sessions of a pair) and on no other reply; a Claude
/// sub-agent's lines carry none. So with no `requestSessionId` the fold reads `session_id`; a
/// key that is a string wins where both are written. A sidechain line never reads `session_id`:
/// a sub-agent's `sessionId` names the root session, so a `session_id` naming the sub-agent
/// itself would read as a copy (Qwenwork, whose family shares this fold, writes one on its
/// sidechain lines, equal to `sessionId` on this machine). Such a fork carried its parent's
/// client tally as well (#s687): 9 of those 12 forks' only epoch began at the parent's
/// `startTime`, so with its copies told apart that tally is no longer reported as the fork's.
///
/// Only a client that cannot tag its copies is read that way (agent-metrics#s2875). A session
/// opened by `/clear`, or by a compaction that goes on in a new transcript, may write the old
/// session's id in `session_id` on replies of its OWN until its client is started again, and
/// read as copies those counted in neither session. Measured on one Mac, 2026-12-24, over 635
/// transcripts: more than 22,000 such calls in 17 sessions, none counted in the session named.
/// Two of the 17 ran 2.1.322 and 2.1.325, the rest 2.1.336 to 2.1.353, while the untagged copies
/// there are all of 2.1.311 and earlier. A copy keeps the `version` of the client that made the
/// reply, and the client copying it is no older, so an untagged line of a client that tags is
/// the session's own. The 2.1.322 and 2.1.325 replies still read as copies: nothing on the line
/// tells them from one.
fn copied_reply(v: &Value) -> bool {
    let own = v.get("sessionId").and_then(Value::as_str);
    let sidechain = v.get("isSidechain").and_then(Value::as_bool) == Some(true);
    let from = v
        .get("requestSessionId")
        .and_then(Value::as_str)
        .or_else(|| {
            v.get("session_id")
                .and_then(Value::as_str)
                .filter(|_| !sidechain && !client_tags_copies(v))
        });
    // An empty value names no session (none met): never a copy on it.
    matches!((from, own), (Some(from), Some(own)) if !from.is_empty() && from != own)
}

/// Whether the client that wrote this record tags the replies it copies with `requestSessionId`:
/// Claude Code 2.1.326 on. Read from the published packages, 2026-12-24: 2.1.325 does not hold
/// the key's name and 2.1.326 does. A record with no readable version is taken as older, as are
/// the other clients whose families share this fold (Qoder, at 1.1).
fn client_tags_copies(v: &Value) -> bool {
    v.get("version")
        .and_then(Value::as_str)
        .is_some_and(|version| version_at_least(version, (2, 1, 326)))
}

/// Last value wins; an empty or non-string value changes nothing. (The Codex family keeps its
/// own copy — the two folds stay symmetric rather than sharing a three-line helper.)
fn remember_string(slot: &mut Option<String>, value: Option<&Value>) {
    if let Some(value) = value
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        *slot = Some(value.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_replay_engine::seam::estimate_cost;

    /// A line of ONE assistant message: Claude Code writes each content item (thinking,
    /// text, tool_use) as its own transcript line and replicates the same `usage` on all
    /// of them. Synthetic — never built from a real transcript.
    fn msg_line(id: &str, req: &str, out: u64, cache_read: u64) -> Value {
        serde_json::from_str(&format!(
            r#"{{"type":"assistant","requestId":"{req}","message":{{"role":"assistant",
               "id":"{id}","model":"claude-opus-4-8","usage":{{"input_tokens":2,
               "output_tokens":{out},"cache_creation_input_tokens":945,
               "cache_read_input_tokens":{cache_read}}}}},
               "timestamp":"2026-08-05T10:00:00Z"}}"#
        ))
        .unwrap()
    }

    /// One line of a call that consulted the advisor (#s361). Synthetic, the shape measured on
    /// Claude Code 2.1.318: a `message` entry that repeats the call's own usage, then the advisor's.
    fn advised_line(id: &str, out: u64) -> Value {
        serde_json::from_str(&format!(
            r#"{{"type":"assistant","requestId":"req_{id}","message":{{"role":"assistant",
               "id":"{id}","model":"claude-opus-5-5","usage":{{"input_tokens":2,
               "output_tokens":{out},"cache_creation_input_tokens":0,
               "cache_read_input_tokens":100,"iterations":[
               {{"type":"message","input_tokens":2,"output_tokens":{out},
                 "cache_creation_input_tokens":0,"cache_read_input_tokens":100}},
               {{"type":"advisor_message","model":"claude-fable-5-1","input_tokens":1000000,
                 "output_tokens":100000,"cache_creation_input_tokens":0,
                 "cache_read_input_tokens":0}}]}}}},
               "timestamp":"2026-11-05T10:00:00Z"}}"#
        ))
        .unwrap()
    }

    /// #s361: an advisor call is the advisor model's, once per call, whatever line the call's list
    /// repeats on; the session's model stays the one it ran on; the cost sums both at their own
    /// rates; and the `message` entry, which is the call's own usage, adds nothing.
    #[test]
    fn an_advisor_call_counts_once_under_its_own_model() {
        let mut acc = MetricsAcc::default();
        for line in [advised_line("msg_01", 5), advised_line("msg_01", 40)] {
            acc.push(&line);
        }
        acc.push(&advised_line("msg_02", 7));
        let m = acc.finish();
        assert_eq!(
            m.model, "claude-opus-5-5",
            "the session's model is unchanged"
        );
        let opus = m.per_model["claude-opus-5-5"];
        assert_eq!((opus.input, opus.cache_read, opus.output), (4, 200, 47));
        let advisor = m.per_model["claude-fable-5-1"];
        assert_eq!(
            (advisor.input, advisor.output),
            (2_000_000, 200_000),
            "two calls, each credited once across its repeat lines"
        );
        assert!(m.model_label().ends_with("+1"), "{}", m.model_label());
        // Fable 5.1 is $10 in and $50 out a million, so the advisor's two calls are $30.
        let want = 30.0 + estimate_cost("claude-opus-5-5", 4, 0, 200, 47).unwrap();
        assert!(
            (m.cost_usd.unwrap() - want).abs() < 1e-9,
            "{:?}",
            m.cost_usd
        );
    }

    /// One line of a call that wrote to the cache (#s359). Synthetic, the shape measured on Claude
    /// Code 2.1.318: the aggregate, and `cache_creation` saying how much of it went where.
    fn write_line(id: &str, model: &str, one_hour: u64, five_min: u64, out: u64) -> Value {
        serde_json::from_str(&format!(
            r#"{{"type":"assistant","requestId":"req_{id}","message":{{"role":"assistant",
               "id":"{id}","model":"{model}","usage":{{"input_tokens":0,"output_tokens":{out},
               "cache_read_input_tokens":0,
               "cache_creation_input_tokens":{all},"cache_creation":{{
               "ephemeral_1h_input_tokens":{one_hour},
               "ephemeral_5m_input_tokens":{five_min}}}}}}},
               "timestamp":"2026-11-05T10:00:00Z"}}"#,
            all = one_hour + five_min,
        ))
        .unwrap()
    }

    /// #s359: a 1-hour write costs its own rate, and the aggregate still counts every write.
    #[test]
    fn a_1_hour_write_is_priced_at_its_own_rate() {
        let mut acc = MetricsAcc::default();
        acc.push(&write_line("msg_01", "claude-opus-5-5", 1_000_000, 0, 0));
        acc.push(&write_line("msg_02", "claude-opus-5-5", 0, 1_000_000, 0));
        let m = acc.finish();
        assert_eq!(m.cache_creation_tokens, 2_000_000);
        assert_eq!(m.per_model["claude-opus-5-5"].cache_creation_1h, 1_000_000);
        // $8 for the hour, $5 for the five minutes; $10 is both at the 5-minute rate.
        assert!(
            (m.cost_usd.unwrap() - 13.0).abs() < 1e-9,
            "{:?}",
            m.cost_usd
        );
    }

    /// #s359: the client repeats a call's usage on every line of the answer, so the split is
    /// credited once, also on the third line: a repeat that dropped it from what the call has
    /// credited would charge it again there.
    #[test]
    fn a_call_s_1_hour_write_counts_once_across_its_repeat_lines() {
        let mut acc = MetricsAcc::default();
        for out in [5, 6, 40] {
            acc.push(&write_line("msg_01", "claude-opus-5-5", 1_000_000, 0, out));
        }
        let m = acc.finish();
        let opus = m.per_model["claude-opus-5-5"];
        assert_eq!(
            (opus.cache_creation, opus.cache_creation_1h, opus.output),
            (1_000_000, 1_000_000, 40)
        );
        let want = 8.0 + estimate_cost("claude-opus-5-5", 0, 0, 0, 40).unwrap();
        assert!(
            (m.cost_usd.unwrap() - want).abs() < 1e-9,
            "{:?}",
            m.cost_usd
        );
    }

    /// #s359: a repeat adds only what grew, as it does for every other count.
    #[test]
    fn a_1_hour_write_that_grows_across_a_call_counts_its_last_figure() {
        let mut acc = MetricsAcc::default();
        for one_hour in [100, 300, 300] {
            acc.push(&write_line("msg_01", "claude-opus-5-5", one_hour, 0, 0));
        }
        let opus = acc.finish().per_model["claude-opus-5-5"];
        assert_eq!((opus.cache_creation, opus.cache_creation_1h), (300, 300));
    }

    /// #s359: a cursor parked at any line of a call keeps what the call has credited.
    #[test]
    fn a_resume_inside_a_call_keeps_its_1_hour_credit() {
        for parked_after in 1..3 {
            let mut acc = MetricsAcc::default();
            for out in [5, 6, 40].into_iter().take(parked_after) {
                acc.push(&write_line("msg_01", "claude-opus-5-5", 1_000_000, 0, out));
            }
            let state = acc.state();
            let mut after = MetricsAcc::default();
            after.restore(&state);
            for out in [5, 6, 40].into_iter().skip(parked_after) {
                after.push(&write_line("msg_01", "claude-opus-5-5", 1_000_000, 0, out));
            }
            let opus = after.finish().per_model["claude-opus-5-5"];
            assert_eq!(
                opus.cache_creation_1h, 1_000_000,
                "parked at {parked_after}"
            );
        }
    }

    /// #s359: a record with no `cache_creation` names no duration, so it keeps the 5-minute rate,
    /// and a split larger than the aggregate cannot make the count more than a subset.
    #[test]
    fn a_write_that_names_no_duration_keeps_the_5_minute_rate() {
        let mut acc = MetricsAcc::default();
        acc.push(&msg_line("msg_01", "req_01", 10, 0));
        let m = acc.finish();
        assert_eq!(m.per_model["claude-opus-4-8"].cache_creation_1h, 0);
        let want = estimate_cost("claude-opus-4-8", 2, 945, 0, 10).unwrap();
        assert!(
            (m.cost_usd.unwrap() - want).abs() < 1e-9,
            "{:?}",
            m.cost_usd
        );

        let line: Value = serde_json::from_str(
            r#"{"type":"assistant","message":{"id":"m","model":"claude-opus-5-5","usage":{
               "cache_creation_input_tokens":10,"cache_creation":{
               "ephemeral_1h_input_tokens":99}}}}"#,
        )
        .unwrap();
        let mut acc = MetricsAcc::default();
        acc.push(&line);
        assert_eq!(
            acc.finish().per_model["claude-opus-5-5"].cache_creation_1h,
            10
        );
    }

    /// #s359 on #s47's rule: a 1-hour write in a prompt over 100,000 tokens takes the long input
    /// rate, also when the call's prompt crossed the line on a repeat, which moves its earlier
    /// credit into the long subset.
    #[test]
    fn a_haiku_5_5_prompt_over_the_line_carries_its_1_hour_write_into_the_long_part() {
        let mut acc = MetricsAcc::default();
        acc.push(&write_line("msg_01", "claude-haiku-5-5", 200_000, 0, 0));
        let m = acc.finish();
        assert_eq!(
            m.per_model["claude-haiku-5-5"]
                .long_prompt
                .cache_creation_1h,
            200_000
        );
        // $1 a million.
        assert!((m.cost_usd.unwrap() - 0.2).abs() < 1e-9, "{:?}", m.cost_usd);

        let mut acc = MetricsAcc::default();
        acc.push(&write_line("msg_01", "claude-haiku-5-5", 60_000, 0, 0));
        acc.push(&write_line("msg_01", "claude-haiku-5-5", 60_000, 60_000, 0));
        let m = acc.finish();
        let haiku = m.per_model["claude-haiku-5-5"];
        assert_eq!(haiku.cache_creation_1h, 60_000);
        assert_eq!(haiku.long_prompt.cache_creation, 120_000);
        assert_eq!(haiku.long_prompt.cache_creation_1h, 60_000);
    }

    /// #s359: the class a fast call credits prices its 1-hour write on top of the fast multiplier,
    /// the page's $16 a million on Opus 5.5.
    #[test]
    fn a_fast_call_s_class_prices_its_1_hour_write() {
        let mut line = write_line("msg_01", "claude-opus-5-5", 1_000_000, 0, 0);
        line["message"]["usage"]["speed"] = "fast".into();
        let mut acc = MetricsAcc::default();
        acc.push(&line);
        let class = acc.request_pricing().expect("a fast call has a class");
        let tokens = acc.finish().per_model["claude-opus-5-5"];
        let (price, _) = class.price_with(&Default::default(), "claude-opus-5-5", tokens);
        let usd = price.and_then(|p| p.amount_in("USD")).unwrap();
        assert!((usd - 16.0).abs() < 1e-9, "{usd}");
    }

    /// #s447: a push that credits an advisor call is two requests, and a consumer prices every
    /// model of the push in its class (agent-metrics does). So the class goes where it would
    /// change the advisor's price: a Fast class over an advisor the catalog prices fast (here
    /// Opus 5, which would bill at 2x). A repeat line, which credits nothing new from the
    /// advisor, has it again. Over an advisor with no fast rule (Fable 5.1), or a long prompt over
    /// one with no length rule, the class prices the advisor as the default does, and the main
    /// call keeps it exact.
    #[test]
    fn a_push_keeps_its_class_unless_it_would_change_an_advisor_s_price() {
        let fast = |id: &str, out: u64, advisor: &str| {
            let mut line = advised_line(id, out);
            line["message"]["usage"]["speed"] = "fast".into();
            line["message"]["usage"]["iterations"][1]["model"] = advisor.into();
            line
        };
        let mut acc = MetricsAcc::default();
        acc.push(&fast("msg_01", 5, "claude-opus-5"));
        assert_eq!(
            acc.request_pricing(),
            None,
            "the Fast class would bill a fast-priced advisor at 2x"
        );
        acc.push(&fast("msg_01", 40, "claude-opus-5"));
        assert_eq!(
            acc.request_pricing().map(|c| c.tier),
            Some(ServiceTier::Fast),
            "a repeat line credits nothing new from the advisor"
        );
        acc.push(&fast("msg_02", 7, "claude-fable-5-1"));
        assert_eq!(
            acc.request_pricing().map(|c| c.tier),
            Some(ServiceTier::Fast),
            "an advisor with no fast rule prices the same in the class"
        );
        let m = acc.finish();
        assert_eq!(m.per_model["claude-opus-5"].input, 1_000_000);
        assert_eq!(m.per_model["claude-fable-5-1"].input, 1_000_000);

        let mut long = advised_line("msg_03", 5);
        long["message"]["model"] = "claude-haiku-5-5".into();
        long["message"]["usage"]["input_tokens"] = 200_000.into();
        let mut acc = MetricsAcc::default();
        acc.push(&long);
        assert_eq!(
            acc.request_pricing().map(|c| c.long_context),
            Some(Some(true)),
            "Haiku 5.5's long prompt keeps its class over a Fable 5.1 advisor"
        );
    }

    /// #s359: an advisor entry carries the same `cache_creation` object as the usage around it.
    /// Every one measured wrote nothing (503 of 503, 2026-11-05), so this holds the reading only.
    #[test]
    fn an_advisor_entry_s_1_hour_write_counts_under_the_advisor() {
        let line: Value = serde_json::from_str(
            r#"{"type":"assistant","requestId":"r","message":{"id":"m","model":"claude-opus-5-5",
               "usage":{"input_tokens":1,"output_tokens":1,"iterations":[
               {"type":"advisor_message","model":"claude-fable-5-1",
                "cache_creation_input_tokens":1000000,"cache_creation":{
                "ephemeral_1h_input_tokens":1000000,"ephemeral_5m_input_tokens":0}}]}}}"#,
        )
        .unwrap();
        let mut acc = MetricsAcc::default();
        acc.push(&line);
        let m = acc.finish();
        let advisor = m.per_model["claude-fable-5-1"];
        assert_eq!(advisor.cache_creation_1h, 1_000_000);
    }

    /// #s361: a cursor parked between two lines of an advised call keeps the call's advisor
    /// credit, or the next line would charge it again.
    #[test]
    fn a_resume_inside_an_advised_call_does_not_charge_the_advisor_twice() {
        let mut before = MetricsAcc::default();
        before.push(&advised_line("msg_01", 5));
        let parked = before.state();
        let mut after = MetricsAcc::default();
        after.restore(&parked);
        let mut line = advised_line("msg_01", 40);
        line["message"]["usage"]["speed"] = "fast".into();
        line["message"]["usage"]["iterations"][1]["model"] = "claude-opus-5".into();
        after.push(&line);
        // #s447: the advisor's call is not credited again, so this line's class stands.
        assert_eq!(
            after.request_pricing().map(|c| c.tier),
            Some(ServiceTier::Fast)
        );
        assert_eq!(
            after.finish().per_model["claude-fable-5-1"].input,
            1_000_000
        );
    }

    /// #s361: a list with no advisor entry changes nothing, and an advisor entry with no model is
    /// passed over, since it cannot be priced.
    #[test]
    fn iterations_without_an_advisor_add_nothing() {
        let plain = |it: &str| -> Value {
            serde_json::from_str(&format!(
                r#"{{"type":"assistant","requestId":"r","message":{{"role":"assistant","id":"m",
                   "model":"claude-opus-5-5","usage":{{"input_tokens":2,"output_tokens":3,
                   "iterations":[{it}]}}}}}}"#
            ))
            .unwrap()
        };
        for entry in [
            r#"{"type":"message","input_tokens":2,"output_tokens":3}"#,
            r#"{"type":"advisor_message","input_tokens":9,"output_tokens":9}"#,
        ] {
            let mut acc = MetricsAcc::default();
            acc.push(&plain(entry));
            let m = acc.finish();
            assert_eq!(m.per_model.len(), 1, "{entry}");
            assert_eq!(m.input_tokens, 2, "{entry}");
        }
    }

    /// #u173: the seam's `usage_id` names the call a push's usage belonged to — the same id on
    /// every line of it — and a push with no usage clears it, so a consumer never files one
    /// line's delta under the previous line's call.
    #[test]
    fn usage_id_names_the_call_and_clears_on_a_push_without_usage() {
        let mut acc = MetricsAcc::default();
        acc.push(&msg_line("msg_01A", "req_01A", 5, 0));
        assert_eq!(acc.usage_id().as_deref(), Some("msg_01A/req_01A"));
        acc.push(&msg_line("msg_01A", "req_01A", 40, 0));
        assert_eq!(acc.usage_id().as_deref(), Some("msg_01A/req_01A"));
        acc.push(
            &serde_json::json!({"type": "user", "message": {"role": "user", "content": "go"}}),
        );
        assert_eq!(acc.usage_id(), None);
        acc.push(&msg_line("msg_01B", "req_01B", 7, 0));
        assert_eq!(acc.usage_id().as_deref(), Some("msg_01B/req_01B"));
        let parked = acc.state();
        assert!(
            !parked.to_string().contains("msg_01B/req_01B"),
            "the id is transient, never in the cursor"
        );
    }

    /// One API call written as three lines must be charged ONCE. Summing per line
    /// inflated a real corpus ~2x (43,519 of 87,211 usage lines were such repeats).
    #[test]
    fn one_api_call_split_across_lines_is_counted_once() {
        let mut acc = MetricsAcc::default();
        for _ in 0..3 {
            acc.push(&msg_line("msg_01A", "req_01A", 1400, 45461));
        }
        let m = acc.finish();
        assert_eq!(m.output_tokens, 1400, "3 lines, one call: not 4200");
        assert_eq!(m.cache_read_tokens, 45461, "not 136383");
        assert_eq!(m.input_tokens, 2, "not 6");
        assert_eq!(m.cache_creation_tokens, 945, "not 2835");
    }

    /// The other observed shape: a group whose usage GROWS line to line (streamed or
    /// retried). The final figure is the truth, so per-field growth is credited and the
    /// total lands on the last value — never the sum of the increments.
    #[test]
    fn a_growing_usage_group_credits_the_final_figure() {
        let mut acc = MetricsAcc::default();
        for out in [6, 6, 6, 6, 6, 478] {
            acc.push(&msg_line("msg_01B", "req_01B", out, 9509));
        }
        assert_eq!(acc.finish().output_tokens, 478, "not 508, not 2868");
    }

    /// Two DIFFERENT calls must both count — the guard must not collapse distinct work.
    #[test]
    fn distinct_calls_still_accumulate() {
        let mut acc = MetricsAcc::default();
        acc.push(&msg_line("msg_01C", "req_01C", 100, 10));
        acc.push(&msg_line("msg_01C", "req_01C", 100, 10)); // repeat of the first
        acc.push(&msg_line("msg_01D", "req_01D", 250, 20));
        let m = acc.finish();
        assert_eq!(m.output_tokens, 350, "two calls: 100 + 250");
        assert_eq!(m.cache_read_tokens, 30);
    }

    /// The reason `state`/`restore` are overridden: a cursor parked INSIDE a group must
    /// not let the resumed fold re-credit the rest of that group.
    #[test]
    fn a_group_split_across_a_resume_boundary_is_not_recredited() {
        let mut before = MetricsAcc::default();
        before.push(&msg_line("msg_01E", "req_01E", 1400, 45461));
        before.push(&msg_line("msg_01E", "req_01E", 1400, 45461));
        let parked = before.state();

        let mut after = MetricsAcc::default();
        after.restore(&parked);
        after.push(&msg_line("msg_01E", "req_01E", 1400, 45461)); // line 3 of the group
        let m = after.finish();
        assert_eq!(m.output_tokens, 1400, "resumed fold must not re-credit");
        assert_eq!(m.cache_read_tokens, 45461);
    }

    /// #s51: the model crosses a resume. A fold resumed where no assistant record follows
    /// used to end with no model, while a cold fold of the same lines names one.
    #[test]
    fn the_model_survives_state_and_restore() {
        let mut before = MetricsAcc::default();
        before.push(&msg_line("msg_01G", "req_01G", 10, 0));
        let parked = before.state();
        let prompt = serde_json::json!({"type": "user",
            "message": {"role": "user", "content": "next"}});
        let mut after = MetricsAcc::default();
        after.restore(&parked);
        after.push(&prompt);
        assert_eq!(after.finish().model, "claude-opus-4-8");
        // A cursor parked before the key existed restores as it always did.
        let mut older = parked.clone();
        older.as_object_mut().unwrap().remove("model");
        let mut legacy = MetricsAcc::default();
        legacy.restore(&older);
        legacy.push(&prompt);
        let m = legacy.finish();
        assert_eq!(m.model, "");
        assert_eq!(m.output_tokens, 10, "and its totals still reseed");
    }

    /// A cursor parked by an older build holds a bare `MetricsTotals`. Restoring it must
    /// still reseed: dropping it would leave a resumed fold counting only the tail, which
    /// is a worse and much less visible error than the over-count this guard fixes.
    #[test]
    fn a_legacy_bare_totals_cursor_still_reseeds() {
        let mut before = MetricsAcc::default();
        before.push(&msg_line("msg_01F", "req_01F", 900, 100));
        let legacy = serde_json::to_value(before.totals()).unwrap();

        let mut after = MetricsAcc::default();
        after.restore(&legacy);
        assert_eq!(
            after.finish().output_tokens,
            900,
            "legacy cursor must not silently restore nothing"
        );
    }

    /// #104: a session that SWITCHES models must price each model's tokens at its own rate.
    /// Before this, `finish` applied the LAST model's rate to every token in the session —
    /// measured at 4.7% of local sessions, and wrong in whichever direction the last model
    /// happened to differ.
    #[test]
    fn cost_is_summed_per_model_not_priced_at_the_last_one() {
        let line = |model: &str, out: u64| {
            format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","model":"{model}",
                   "usage":{{"input_tokens":0,"output_tokens":{out}}}}},
                   "timestamp":"2026-08-05T10:00:00Z"}}"#
            )
            .replace('\n', "")
        };
        let mut acc = MetricsAcc::default();
        for l in [
            line("claude-opus-4-8", 1_000_000),
            line("claude-haiku-4-5-20251001", 10),
        ] {
            acc.push(&serde_json::from_str::<Value>(&l).unwrap());
        }
        let m = acc.finish();

        // Attribution survives: two models, tokens with the one that produced them.
        assert_eq!(m.per_model.len(), 2, "both models attributed");
        assert_eq!(m.per_model["claude-opus-4-8"].output, 1_000_000);
        assert_eq!(m.per_model["claude-haiku-4-5-20251001"].output, 10);
        // The flat totals keep their old meaning — the sum across models.
        assert_eq!(m.output_tokens, 1_000_010);

        // The bug: 1M Opus tokens priced at Haiku's rate. Cost must be dominated by the Opus
        // share, i.e. far above what the last model alone would give.
        let all_at_last = estimate_cost("claude-haiku-4-5-20251001", 0, 0, 0, 1_000_010);
        let (got, wrong) = (m.cost_usd.unwrap(), all_at_last.unwrap());
        assert!(
            got > wrong * 4.0,
            "the Opus share must dominate: got ${got:.4}, last-model pricing gave ${wrong:.4}"
        );
        // And it equals the sum of the two priced separately.
        let want = estimate_cost("claude-opus-4-8", 0, 0, 0, 1_000_000).unwrap()
            + estimate_cost("claude-haiku-4-5-20251001", 0, 0, 0, 10).unwrap();
        assert!((got - want).abs() < 1e-9, "cost must be the per-model sum");
        // One line, still: the label signals the extra model without a breakdown.
        assert!(m.model_label().ends_with("+1"), "got {}", m.model_label());
        assert!(!m.cost_partial, "both models are priced");
    }

    /// Per-model attribution exposes a gap flat counters hid: a model the price catalog does not
    /// know contributes nothing, so a sum over models can silently cover only a fraction of the
    /// session. Reporting that partial sum as "the cost" would be worse than marking it as a
    /// lower bound.
    #[test]
    fn an_unpriced_model_makes_the_cost_a_lower_bound() {
        let line = |model: &str, out: u64| {
            format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","model":"{model}",
                   "usage":{{"input_tokens":0,"output_tokens":{out}}}}},
                   "timestamp":"2026-08-05T10:00:00Z"}}"#
            )
        };
        let mut acc = MetricsAcc::default();
        for l in [
            line("claude-opus-4-8", 100),
            line("some-unpriced-model", 9_000_000),
        ] {
            acc.push(&serde_json::from_str::<Value>(&l).unwrap());
        }
        let m = acc.finish();
        assert!(
            m.cost_partial,
            "an unpriced model with tokens must flag the total"
        );
        let c = m.cost_usd.unwrap();
        assert_eq!(
            m.cost_label(c),
            format!("≥${c:.2}"),
            "rendered as a lower bound"
        );
        assert_eq!(m.output_tokens, 9_000_100, "totals still count every token");
    }
    use claude_replay_engine::seam::{human_tokens, parse_reader_with};

    /// Metrics via the public reader dispatch — exercises the shared `MetricsAccumulator`
    /// default path with Claude's accumulator.
    fn parse_reader(jsonl: &str) -> Metrics {
        parse_reader_with(&crate::adapters::ClaudeAdapter, std::io::Cursor::new(jsonl))
    }

    /// One `cost-state` record: the client's running tally for ONE CLI process.
    fn cost_state(start: i64, usd: f64, duration_ms: i64) -> String {
        format!(
            r#"{{"type":"cost-state","sessionId":"s","startTime":{start},
               "totalCostUSD":{usd},"totalDuration":{duration_ms},
               "hasUnknownModelCost":false}}"#
        )
        .replace('\n', " ")
    }

    /// The 31x understatement this whole mechanism exists to avoid. Session 530339ac carries
    /// twelve records climbing to $729.06 under one `startTime` and two that RESTART at $24.08
    /// under the next; the last record is a subtotal, not a total.
    #[test]
    fn a_resumed_session_sums_its_process_epochs_instead_of_taking_the_last() {
        let jsonl = [
            cost_state(1_787_803_976_810, 298.40, 237_228_970),
            cost_state(1_787_803_976_810, 604.38, 527_385_241),
            cost_state(1_787_803_976_810, 729.06, 641_377_062),
            cost_state(1_788_446_363_335, 24.078, 3_947_078),
        ]
        .join("\n");
        let r = parse_reader(&jsonl).reported_cost.expect("a tally");
        assert_eq!(r.epochs, 2, "two CLI processes wrote tallies");
        assert!(
            (r.usd - 753.138).abs() < 0.01,
            "the session is the SUM of each epoch's highest, not the last record: {}",
            r.usd
        );
        assert_eq!(
            r.through_ms,
            Some(1_788_446_363_335 + 3_947_078),
            "the client stopped counting at the end of its last epoch"
        );
    }

    /// An assistant line at a given wall-clock time, so a test can place calls inside and
    /// outside the client's counting window.
    fn msg_at(id: &str, ts: &str) -> String {
        format!(
            r#"{{"type":"assistant","requestId":"{id}","message":{{"role":"assistant",
               "id":"{id}","model":"claude-opus-4-8","usage":{{"input_tokens":2,
               "output_tokens":10,"cache_creation_input_tokens":0,
               "cache_read_input_tokens":100}}}},"timestamp":"{ts}"}}"#
        )
        .replace('\n', " ")
    }

    /// The tally is a WINDOW, not a prefix: the client counts only from the process it started
    /// in until that process ends, so a session can have calls on BOTH sides of it. Session
    /// 5ac56125 is exactly this — calls from 06-12, one epoch covering 08-27 to 09-03, and the
    /// session still running on 09-18.
    #[test]
    fn a_tally_that_covers_only_part_of_the_span_is_not_complete() {
        // 2026-08-27T00:00:00Z .. +2 days, with session traffic well outside it both ways.
        let start = 1_787_788_800_000_i64;
        let jsonl = [
            msg_at("early", "2026-06-12T14:09:00Z"),
            msg_at("inside", "2026-08-27T10:00:00Z"),
            cost_state(start, 5.0, 172_800_000),
            msg_at("late", "2026-09-18T11:02:00Z"),
        ]
        .join("\n");
        let r = parse_reader(&jsonl).reported_cost.expect("a tally");
        assert!(
            !r.complete,
            "the session ran from June and into September; the window is two days of it"
        );
        assert_eq!(r.from_ms, Some(start));
        assert_eq!(r.through_ms, Some(start + 172_800_000));
    }

    /// A session the client counted from end to end has nothing to disclaim.
    #[test]
    fn a_tally_spanning_the_whole_session_is_complete() {
        let start = 1_787_788_800_000_i64; // 2026-08-27T00:00:00Z
        let jsonl = [
            msg_at("a", "2026-08-27T00:10:00Z"),
            msg_at("b", "2026-08-27T01:00:00Z"),
            cost_state(start, 5.0, 7_200_000), // two hours, covering both
        ]
        .join("\n");
        let r = parse_reader(&jsonl).reported_cost.expect("a tally");
        assert!(
            r.complete,
            "from {:?} through {:?}",
            r.from_ms, r.through_ms
        );
    }

    /// Nothing about this touches our own figure — it is a cross-check beside it, never a
    /// replacement, because ours covers the whole transcript and this covers a prefix.
    #[test]
    fn the_clients_tally_does_not_displace_our_own_cost() {
        let jsonl = [
            msg_line("m0", "r0", 10, 100).to_string(),
            cost_state(1_000, 999.0, 60_000),
        ]
        .join("\n");
        let m = parse_reader(&jsonl);
        let ours = m.cost_usd.expect("we price this model");
        assert!(ours < 1.0, "our own estimate stands unchanged: {ours}");
        assert_eq!(m.reported_cost.map(|r| r.usd), Some(999.0));
    }

    /// A transcript with no `cost-state` (every agent but Claude Code, and older Claude
    /// Code) reports nothing rather than a zero that would render as "$0.00".
    #[test]
    fn a_transcript_without_a_tally_reports_none() {
        let jsonl = msg_line("m0", "r0", 10, 100).to_string();
        assert!(parse_reader(&jsonl).reported_cost.is_none());
    }

    /// The tally has to cross a resumed cursor, like every other counter in this fold.
    #[test]
    fn a_tally_survives_state_and_restore() {
        let mut a = MetricsAcc::default();
        for line in [
            msg_line("m0", "r0", 10, 100).to_string(),
            cost_state(1_000, 5.0, 60_000),
            // A second process, starting after the first one's window closed.
            cost_state(100_000, 7.0, 30_000),
        ] {
            a.push(&serde_json::from_str::<Value>(&line).unwrap());
        }
        let parked = a.state();
        let mut b = MetricsAcc::default();
        b.restore(&parked);
        let r = b.finish().reported_cost.expect("a tally");
        assert_eq!(r.epochs, 2);
        assert!(
            (r.usd - 12.0).abs() < 1e-9,
            "5 + 7 across two epochs: {}",
            r.usd
        );
        assert_eq!(
            r.through_ms,
            Some(130_000),
            "the end of the LATER epoch's window"
        );
        assert_eq!(r.from_ms, Some(1_000), "the start of the EARLIER epoch");
    }

    /// `complete` is computed in `finish` by comparing the client's MILLISECOND window against
    /// the span's SECONDS, and the span is reseeded from a parked cursor rather than re-observed.
    /// So the resume path is exactly where a unit slip would hide, and nothing above reaches it:
    /// the case parks mid-session, restores, and pushes a call inside the restored window.
    #[test]
    fn a_restored_fold_still_judges_the_window_against_the_session() {
        const START: i64 = 1_787_788_800_000; // 2026-08-27T00:00:00Z
        let mut a = MetricsAcc::default();
        for line in [
            msg_at("before", "2026-08-27T00:10:00Z"),
            cost_state(START, 5.0, 7_200_000), // two hours
        ] {
            a.push(&serde_json::from_str::<Value>(&line).unwrap());
        }
        let parked = a.state();
        let mut b = MetricsAcc::default();
        b.restore(&parked);
        // A call the resumed fold observes for itself, still inside the client's window.
        b.push(&serde_json::from_str::<Value>(&msg_at("after", "2026-08-27T01:00:00Z")).unwrap());
        let r = b.finish().reported_cost.expect("a tally");
        assert!(
            (r.usd - 5.0).abs() < 1e-9,
            "the figure survives the resume: {}",
            r.usd
        );
        assert!(
            r.complete,
            "the window still covers the span after a resume — a seconds/milliseconds slip here \
             would silently mark every resumed session partial. from {:?} through {:?}",
            r.from_ms, r.through_ms
        );
    }

    /// The agent-specific extension seam: `bump` accumulates by key and `finish` emits the bag.
    #[test]
    fn bump_accumulates_agent_specific_metrics_into_extra() {
        let mut acc = MetricsAcc::default();
        acc.bump("reasoning_tokens", 30);
        acc.bump("web_searches", 1);
        acc.bump("reasoning_tokens", 12);
        let m = acc.finish();
        assert_eq!(m.extra.get("reasoning_tokens"), Some(&42)); // summed
        assert_eq!(m.extra.get("web_searches"), Some(&1));
        // Untouched by the default parse — `extra` stays empty when no agent bumps it.
        assert!(parse_reader("").extra.is_empty());
    }

    /// #108: compactions fold into `extra` as two counters. `compact_dropped` SUMS each
    /// boundary's own `pre - post`, and the figures below are the first two real
    /// compactions from this project's own transcript — whose SECOND record states
    /// `cumulativeDroppedTokens: 1304549`. Reproducing that number from the summed deltas
    /// is what proves the derivation right, and it is the reason the record's own field
    /// (absent from 11 of 65 local compactions) is never read.
    #[test]
    fn compaction_counters_reproduce_the_transcripts_cumulative_dropped() {
        let jsonl = r#"
{"type":"system","subtype":"compact_boundary","timestamp":"2026-07-01T01:32:57.757Z","compactMetadata":{"trigger":"manual","preTokens":594718,"postTokens":8617,"cumulativeDroppedTokens":586101}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-07-03T16:16:27.142Z","compactMetadata":{"trigger":"manual","preTokens":725463,"postTokens":7015}}
"#;
        let m = parse_reader(jsonl);
        assert_eq!(m.compactions(), (2, 1_304_549));
        assert_eq!(
            m.compaction_label().unwrap(),
            "2× compacted, 1.3M dropped",
            "the footer segment"
        );
        assert!(
            m.footer().contains("2× compacted"),
            "footer: {}",
            m.footer()
        );
        assert!(
            m.footer_segments().first().unwrap().0.contains("compacted"),
            "compactions shed first, so they sit ahead of `cached`"
        );
    }

    /// A `compact_boundary`'s `compactUsage` is the summarization call's own usage: real
    /// tokens and credits that never appear on a `/message/usage`, so before v105 the fold
    /// omitted them from both the token and the money totals. On Qoder CLI >= 1.1.86
    /// credits live only here. The line names no model, so its tokens land on the last
    /// real model seen — before any assistant line, the head's pick; with neither, they go
    /// uncounted while the credits still land — and the dropped counter still reads the
    /// metadata untouched. Its input is the whole prompt (#s1047): 168,685 holds the
    /// pre-compaction context of 167,713, and with it the cache read of 167,287, so 1,398 is new.
    #[test]
    fn compaction_usage_folds_its_tokens_and_credits() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-11-20T03:30:00.000Z","message":{"id":"a1","model":"ultimate","usage":{"input_tokens":100,"output_tokens":10,"credits":1.0}}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T03:36:18.828Z","compactMetadata":{"trigger":"auto","preTokens":167713,"postTokens":5142},"compactUsage":{"input_tokens":168685,"output_tokens":9309,"cache_creation_input_tokens":0,"cache_read_input_tokens":167287,"credits":2.5,"billable":true}}
"#;
        let m = parse_reader(jsonl);
        let t = m
            .per_model
            .get("ultimate")
            .expect("compaction attributed to the last real model");
        assert_eq!(
            t.input,
            100 + (168685 - 167287),
            "the cache read counted once"
        );
        assert_eq!(t.output, 10 + 9309);
        assert_eq!(t.cache_read, 167287);
        assert_eq!(m.per_model.len(), 1, "no phantom model bucket");
        assert_eq!(m.credits(), Some(3.5), "1.0 conversation + 2.5 compaction");
        assert_eq!(m.cost_usd, Some(3.5 * 0.01));
        assert_eq!(m.compactions(), (1, 167713 - 5142));
    }

    /// A failed compaction deducts nothing (`billable:false`) but its tokens still count,
    /// exactly as the conversation usage fold keeps them; a compaction whose tokens were
    /// zeroed beside its credits contributes money but no false token count.
    #[test]
    fn compaction_usage_respects_billable_and_zeroed_tokens() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-11-20T03:30:00.000Z","message":{"id":"a1","model":"ultimate","usage":{"input_tokens":100,"output_tokens":10,"credits":1.0}}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T03:36:18.828Z","compactMetadata":{"trigger":"auto","preTokens":1000,"postTokens":100},"compactUsage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"credits":9.4,"billable":true}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T04:00:00.000Z","compactMetadata":{"trigger":"auto","preTokens":2000,"postTokens":200},"compactUsage":{"input_tokens":500,"output_tokens":50,"credits":7.0,"billable":false}}
"#;
        let m = parse_reader(jsonl);
        let t = m.per_model.get("ultimate").unwrap();
        assert_eq!(
            t.input,
            100 + 500,
            "zeroed adds none; the failed call's tokens still count"
        );
        assert_eq!(t.output, 10 + 50);
        assert_eq!(
            m.credits(),
            Some(10.4),
            "1.0 + 9.4; the 7.0 failed call deducts nothing"
        );
        assert_eq!(m.compactions(), (2, (1000 - 100) + (2000 - 200)));
    }

    /// After an API error the client's own `<synthetic>` record becomes `self.model`. A
    /// compaction that follows must still land on the last REAL model, never a
    /// `<synthetic>` bucket.
    #[test]
    fn compaction_after_an_error_lands_on_the_last_real_model() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-11-20T03:30:00.000Z","message":{"id":"a1","model":"ultimate","usage":{"input_tokens":100,"output_tokens":10,"credits":1.0}}}
{"type":"assistant","timestamp":"2026-11-20T03:31:00.000Z","message":{"model":"<synthetic>","content":[{"type":"text","text":"API Error"}]}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T03:36:18.828Z","compactMetadata":{"trigger":"auto","preTokens":1000,"postTokens":100},"compactUsage":{"input_tokens":500,"output_tokens":50,"credits":2.0,"billable":true}}
"#;
        let m = parse_reader(jsonl);
        assert_eq!(m.per_model.len(), 1, "no `<synthetic>` bucket");
        let t = &m.per_model["ultimate"];
        assert_eq!(t.input, 100 + 500);
        assert_eq!(t.output, 10 + 50);
        assert_eq!(m.credits(), Some(3.0));
    }

    /// A compaction before the first assistant line has no model seen yet; the head's pick
    /// names the bucket. With no head either, the tokens stay uncounted rather than landing
    /// in a phantom "" bucket — the credits still accrue.
    #[test]
    fn compaction_before_any_assistant_uses_the_head_pick_or_skips_tokens() {
        let boundary = r#"{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T03:36:18.828Z","compactMetadata":{"trigger":"auto","preTokens":1000,"postTokens":100},"compactUsage":{"input_tokens":500,"output_tokens":50,"credits":2.0,"billable":true}}"#;
        let m = parse_reader(&format!(
            "{}\n{boundary}",
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":1}"#
        ));
        assert_eq!(m.per_model.len(), 1);
        let t = &m.per_model["qmodel_latest"];
        assert_eq!(t.input, 500);
        assert_eq!(t.output, 50);
        assert_eq!(m.credits(), Some(2.0));

        let m = parse_reader(boundary);
        assert!(m.per_model.is_empty(), "no phantom empty-model bucket");
        assert_eq!(m.credits(), Some(2.0), "the money still lands");
        assert_eq!(m.compactions(), (1, 900));
    }

    /// The Qoder family's assistant lines name the router ("auto"); the head's pick renames
    /// them. A compaction inherits the RENAMED model, so the session keeps one bucket.
    #[test]
    fn compaction_inherits_the_head_pick_rename_of_the_router() {
        let jsonl = r#"
{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":1}
{"type":"assistant","timestamp":"2026-11-20T03:30:00.000Z","message":{"id":"a1","model":"auto","usage":{"input_tokens":100,"output_tokens":10,"credits":1.0}}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T03:36:18.828Z","compactMetadata":{"trigger":"auto","preTokens":1000,"postTokens":100},"compactUsage":{"input_tokens":500,"output_tokens":50,"credits":2.0,"billable":true}}
"#;
        let m = parse_reader(jsonl);
        assert_eq!(m.per_model.len(), 1, "no `auto` bucket beside the pick");
        let t = &m.per_model["qmodel_latest"];
        assert_eq!(t.input, 100 + 500);
        assert_eq!(t.output, 10 + 50);
    }

    /// The compaction's seam id is the record's uuid under a `compact:` namespace, so it can
    /// never collide with a `message.id/requestId` and a fork carrying the same line merges
    /// by id. Like every usage id it is transient — never parked in the cursor.
    #[test]
    fn compaction_usage_id_is_the_namespaced_record_uuid() {
        let mut acc = MetricsAcc::default();
        acc.push(&serde_json::json!({
            "type": "system", "subtype": "compact_boundary", "uuid": "u-123",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"input_tokens": 500, "output_tokens": 50, "credits": 2.0}
        }));
        assert_eq!(acc.usage_id().as_deref(), Some("compact:u-123"));
        assert!(
            !acc.state().to_string().contains("compact:u-123"),
            "the id is transient, never in the cursor"
        );
        acc.push(
            &serde_json::json!({"type": "user", "message": {"role": "user", "content": "go"}}),
        );
        assert_eq!(acc.usage_id(), None);
    }

    /// A resumed fold attributes the next compaction through the persisted `last_real_model`;
    /// a cursor parked before the key existed falls back to the restored `model`.
    #[test]
    fn a_resumed_fold_attributes_the_next_compaction() {
        let mut acc = MetricsAcc::default();
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "a1", "model": "ultimate",
                        "usage": {"input_tokens": 100, "output_tokens": 10, "credits": 1.0}}
        }));
        let parked = acc.state();
        let boundary = serde_json::json!({
            "type": "system", "subtype": "compact_boundary", "uuid": "u-9",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"input_tokens": 500, "output_tokens": 50, "credits": 2.0}
        });
        let mut resumed = MetricsAcc::default();
        resumed.restore(&parked);
        resumed.push(&boundary);
        let m = resumed.finish();
        assert_eq!(m.per_model.len(), 1);
        assert_eq!(m.per_model["ultimate"].input, 100 + 500);
        assert_eq!(m.credits(), Some(3.0));

        let mut old_cursor = parked.clone();
        old_cursor
            .as_object_mut()
            .unwrap()
            .remove("last_real_model");
        let mut legacy = MetricsAcc::default();
        legacy.restore(&old_cursor);
        legacy.push(&boundary);
        let m = legacy.finish();
        assert_eq!(m.per_model.len(), 1, "old cursor falls back to `model`");
        assert_eq!(m.per_model["ultimate"].input, 100 + 500);
    }

    /// A token-billed session (no credits anywhere) prices the compaction's tokens like any
    /// call's: the estimate covers them, not just the conversation. Its input of 1,000 holds its
    /// cache read of 300 (#s1047), so 700 is priced as input.
    #[test]
    fn compaction_tokens_price_a_token_billed_session() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-11-20T03:30:00.000Z","message":{"id":"a1","model":"claude-opus-4-8","usage":{"input_tokens":10,"output_tokens":5}}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-20T03:36:18.828Z","compactMetadata":{"trigger":"auto","preTokens":1000,"postTokens":100},"compactUsage":{"input_tokens":1000,"output_tokens":200,"cache_creation_input_tokens":0,"cache_read_input_tokens":300}}
"#;
        let m = parse_reader(jsonl);
        assert!(
            !m.extra.contains_key("credits_micro"),
            "no credits, no money bag"
        );
        assert_eq!(
            m.cost_usd,
            estimate_cost("claude-opus-4-8", 10 + 700, 0, 300, 5 + 200)
        );
    }

    /// A session that never compacted keeps its footer exactly as it was — no empty
    /// segment, no stray separator.
    #[test]
    fn a_session_without_compactions_shows_no_compaction_segment() {
        let m = parse_reader(
            r#"{"type":"assistant","timestamp":"2026-06-28T10:00:00.000Z","message":{"model":"claude-opus-4-8","usage":{"output_tokens":5}}}"#,
        );
        assert_eq!(m.compactions(), (0, 0));
        assert_eq!(m.compaction_label(), None);
        assert!(!m.footer().contains("compacted"), "footer: {}", m.footer());
    }

    /// Qoder's per-line `usage.credits` sums into the reserved `credits_micro` key, surfaces
    /// in the footer, and — since design/qoder-credits-usd.md — converts to the `cost_usd`
    /// every money surface reads (the monitor's ledger banked `None` for these before, so a
    /// machine's Qoder half was worth $0). A line without the field changes nothing.
    #[test]
    fn credits_sum_into_the_extra_bag() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-08-13T10:00:00.000Z","message":{"model":"cmodel","usage":{"input_tokens":0,"output_tokens":0,"credits":12.164261516,"billable":true}}}
{"type":"assistant","timestamp":"2026-08-13T10:01:00.000Z","message":{"model":"cmodel","usage":{"input_tokens":0,"output_tokens":0,"credits":0.5}}}
{"type":"assistant","timestamp":"2026-08-13T10:02:00.000Z","message":{"model":"cmodel","usage":{"input_tokens":0,"output_tokens":0}}}
{"type":"assistant","timestamp":"2026-08-13T10:03:00.000Z","message":{"model":"cmodel","usage":{"input_tokens":0,"output_tokens":0,"credits":99.0,"billable":false}}}
"#;
        let m = parse_reader(jsonl);
        // 12.164262 + 0.5; the billable:false line deducts nothing (failed calls are free).
        assert_eq!(m.extra.get("credits_micro"), Some(&12_664_262));
        assert!((m.credits().unwrap() - 12.664262).abs() < 1e-9);
        assert!(
            m.footer().contains("~12.66 credits"),
            "footer: {}",
            m.footer()
        );
        // The `cmodel` alias is unpriced and the token counts are zero, so the token estimate
        // has nothing to say — the money comes from the credits, at $0.01 each.
        assert!(
            (m.cost_usd.expect("priced from credits") - 0.12664262).abs() < 1e-9,
            "cost: {:?}",
            m.cost_usd
        );
        assert!(!m.cost_partial, "zero tokens omit no model");
        assert!(
            m.footer().contains("~$0.13") && m.footer().contains("~12.66 credits"),
            "footer: {}",
            m.footer()
        );
        // A Claude session (no credits field) keeps an empty bag and the token-priced cost —
        // the delegation equivalence QoderWork's suite pins stays byte-identical.
        let claude = parse_reader(
            r#"{"type":"assistant","timestamp":"2026-08-13T10:00:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":10,"output_tokens":5}}}"#,
        );
        assert!(claude.extra.is_empty());
        assert!(!claude.footer().contains("credits"));
        assert_eq!(
            claude.cost_usd,
            estimate_cost("claude-opus-4-8", 10, 0, 0, 5),
            "a token-billed session is untouched by the credits path"
        );
    }

    #[test]
    fn parses_tokens_model_duration_cost() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-06-28T10:00:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":1000,"output_tokens":500}}}
{"type":"assistant","timestamp":"2026-06-28T10:02:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":2000,"output_tokens":1500}}}
"#;
        let m = parse_reader(jsonl);
        assert_eq!(m.input_tokens, 3000);
        assert_eq!(m.output_tokens, 2000);
        assert_eq!(m.duration_secs, 120);
        assert!(m.cost_usd.unwrap() > 0.0);
        let f = m.footer();
        assert!(f.contains("opus4.8"), "footer: {f}");
        assert!(f.contains("2m"), "footer: {f}");
        // No cache tokens → no "cached" tier in the footer.
        assert!(!f.contains("cached"), "footer: {f}");
    }

    #[test]
    fn sums_cache_tiers_and_shows_them() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-06-28T10:00:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":1000,"cache_creation_input_tokens":40000,"cache_read_input_tokens":2000000,"output_tokens":5000}}}
{"type":"assistant","timestamp":"2026-06-28T10:01:00.000Z","message":{"model":"claude-opus-4-8","usage":{"input_tokens":500,"cache_creation_input_tokens":10000,"cache_read_input_tokens":3000000,"output_tokens":5000}}}
"#;
        let m = parse_reader(jsonl);
        assert_eq!(m.input_tokens, 1500);
        assert_eq!(m.cache_creation_tokens, 50000);
        assert_eq!(m.cache_read_tokens, 5000000);
        assert_eq!(m.output_tokens, 10000);
        let f = m.footer();
        // All three token tiers are present, cache reads dominating.
        assert!(f.contains("1.5k in"), "footer: {f}");
        assert!(f.contains("5.0M cached"), "footer: {f}");
        assert!(f.contains("10.0k out"), "footer: {f}");
        // Cached tokens can reach billions on long sessions.
        assert_eq!(human_tokens(2_728_200_000), "2.7B");
        // Cost prices reads (0.1×) and writes (1.25×) on top of new input.
        let c = m.cost_usd.unwrap();
        // claude-opus-4-8 is $5/$25 per MTok — NOT the retired Opus 4/4.1 $15/$75 this test
        // previously assumed, which is the stale-table bug the published rates exposed.
        let expected =
            (1500.0 + 50000.0 * 1.25 + 5_000_000.0 * 0.10) / 1e6 * 5.0 + 10000.0 / 1e6 * 25.0;
        assert!((c - expected).abs() < 1e-9, "cost {c} vs {expected}");
    }

    /// #278: Opus 5.5 is priced exactly — found unpriced by the daily review (#276), which left
    /// every session on it showing a lower bound (`≥$x`). Its own rates, not Opus 5's, and its
    /// cache read at 0.05× input ($0.20 against $4), not the 0.1× the Opus 4.8 test above assumes.
    #[test]
    fn opus_5_5_is_priced_exactly_so_its_footer_is_no_lower_bound() {
        let jsonl = r#"
{"type":"assistant","timestamp":"2026-09-25T00:00:00.000Z","message":{"model":"claude-opus-5-5","usage":{"input_tokens":1000,"cache_creation_input_tokens":40000,"cache_read_input_tokens":2000000,"output_tokens":5000}}}
"#;
        let m = parse_reader(jsonl);
        assert!(!m.cost_partial, "no model is left unpriced");
        let c = m.cost_usd.expect("claude-opus-5-5 is priced");
        let expected = 1000.0 / 1e6 * 4.0
            + 40000.0 / 1e6 * 5.0
            + 2_000_000.0 / 1e6 * 0.20
            + 5000.0 / 1e6 * 20.0;
        assert!((c - expected).abs() < 1e-9, "cost {c} vs {expected}");
        let f = m.footer();
        assert!(f.contains("~$"), "an exact cost, not a lower bound: {f}");
        assert!(!f.contains("≥$"), "footer: {f}");
    }
}

#[cfg(test)]
mod runtime_tests {
    use super::*;

    fn fold(lines: &[&str]) -> MetricsAcc {
        let mut acc = MetricsAcc::recording(&["effort", "permission", "client"]);
        for l in lines {
            acc.push(&serde_json::from_str::<Value>(l).unwrap());
        }
        acc
    }

    /// #62: effort and the permission mode change mid-session — the last value wins — and the
    /// client version rides on every record.
    #[test]
    fn runtime_records_effort_permission_and_client_last_value_wins() {
        let acc = fold(&[
            r#"{"type":"permission-mode","permissionMode":"bypassPermissions","timestamp":"2026-09-03T10:00:00.000Z"}"#,
            r#"{"type":"user","version":"2.1.220","message":{"role":"user","content":"hi"},"timestamp":"2026-09-03T10:00:01.000Z"}"#,
            r#"{"type":"assistant","effort":"xhigh","version":"2.1.220","message":{"model":"claude-opus-5","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#,
            r#"{"type":"assistant","effort":"max","version":"2.1.234","message":{"model":"claude-fable-5-1","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:03.000Z"}"#,
            r#"{"type":"permission-mode","permissionMode":"default","timestamp":"2026-09-03T10:00:04.000Z"}"#,
        ]);
        let m = acc.finish();
        assert_eq!(m.runtime.reasoning_effort.as_deref(), Some("max"));
        assert_eq!(m.runtime.permission_profile.as_deref(), Some("default"));
        assert_eq!(m.runtime.client_version.as_deref(), Some("2.1.234"));
        assert_eq!(m.runtime.recorded, vec!["effort", "permission", "client"]);
        // Never Claude Code's: the format has no sandbox and no context window.
        assert!(m.runtime.sandbox.is_none() && m.runtime.context_window_tokens.is_none());
    }

    /// A fold that saw nothing still DECLARES what it would record, so a pane can say
    /// "unknown" rather than "not recorded".
    #[test]
    fn runtime_declares_what_the_format_records_before_seeing_anything() {
        let m = fold(&[]).finish();
        assert_eq!(m.runtime.recorded, vec!["effort", "permission", "client"]);
        assert!(m.runtime.reasoning_effort.is_none());
    }

    /// The client rewrites the head when the person switches model mid-session (measured
    /// 2026-11-18: 32, 4 and 5 heads in three switch sessions), so each turn's router-named
    /// replies bucket under the pick in force when they were written.
    #[test]
    fn a_mid_session_head_rewrite_buckets_each_turn_under_its_own_pick() {
        let head_auto = r#"{"type":"runtime-config","sessionId":"q","model":"auto","timestamp":1}"#;
        let head_pick =
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":2}"#;
        let auto1 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let auto2 = r#"{"type":"assistant","requestId":"r2","message":{"role":"assistant","id":"m2","model":"auto","usage":{"output_tokens":7}},"timestamp":"2026-09-03T10:01:02.000Z"}"#;
        let m = fold(&[head_auto, auto1, head_pick, auto2]).finish();
        assert_eq!(m.per_model["auto"].output, 5);
        assert_eq!(m.per_model["qmodel_latest"].output, 7);
        assert_eq!(m.model, "qmodel_latest");
        // Pick to pick, and pick back to the router: each turn's replies stay under the
        // pick in force when they were written.
        let head_fast = r#"{"type":"runtime-config","sessionId":"q","model":"fast","timestamp":3}"#;
        let auto3 = r#"{"type":"assistant","requestId":"r3","message":{"role":"assistant","id":"m3","model":"auto","usage":{"output_tokens":2}},"timestamp":"2026-09-03T10:02:02.000Z"}"#;
        let head_router =
            r#"{"type":"runtime-config","sessionId":"q","model":"auto","timestamp":4}"#;
        let auto4 = r#"{"type":"assistant","requestId":"r4","message":{"role":"assistant","id":"m4","model":"auto","usage":{"output_tokens":3}},"timestamp":"2026-09-03T10:03:02.000Z"}"#;
        let m = fold(&[
            head_auto,
            auto1,
            head_pick,
            auto2,
            head_fast,
            auto3,
            head_router,
            auto4,
        ])
        .finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 7);
        assert_eq!(m.per_model["fast"].output, 2);
        assert_eq!(m.per_model["auto"].output, 8);
        assert_eq!(m.model, "auto");
    }

    /// A state whose runtime carries no `model` key — the shape a pre-v82 cursor had —
    /// restores to no pick: router-named replies keep the router's row until a head names
    /// one again. (The version guard discards pre-v82 cursors outright; this pins the
    /// restore semantics itself, by deleting the key from a fresh state.)
    #[test]
    fn a_restore_without_runtime_model_keeps_the_router_row_until_a_head_names_one() {
        let head =
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":1}"#;
        let auto1 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let auto2 = r#"{"type":"assistant","requestId":"r2","message":{"role":"assistant","id":"m2","model":"auto","usage":{"output_tokens":7}},"timestamp":"2026-09-03T10:01:02.000Z"}"#;
        let mut state = fold(&[head, auto1]).state();
        state["runtime"].as_object_mut().unwrap().remove("model");
        let mut resumed = MetricsAcc::recording(&["effort", "permission", "client"]);
        resumed.restore(&state);
        resumed.push(&serde_json::from_str::<Value>(auto2).unwrap());
        let m = resumed.finish();
        assert!(m.runtime.model.is_none());
        assert_eq!(m.per_model["auto"].output, 7);
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        let mut resumed = MetricsAcc::recording(&["effort", "permission", "client"]);
        resumed.restore(&state);
        resumed.push(&serde_json::from_str::<Value>(head).unwrap());
        resumed.push(&serde_json::from_str::<Value>(auto2).unwrap());
        let m = resumed.finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 12);
        assert_eq!(m.per_model.get("auto").map(|t| t.output).unwrap_or(0), 0);
    }

    /// A head rename between two lines of ONE API call must not re-credit the call: the
    /// repeat guard compares the RECORDED model, so the second line adds only growth.
    #[test]
    fn a_head_rename_inside_one_call_credits_growth_only() {
        let head_p =
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":1}"#;
        let head_q = r#"{"type":"runtime-config","sessionId":"q","model":"fast","timestamp":2}"#;
        let line1 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let line2 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:03.000Z"}"#;
        let m = fold(&[head_p, line1, head_q, line2]).finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        assert_eq!(m.per_model.get("fast").map(|t| t.output).unwrap_or(0), 0);
        // Growth after the rename lands under the new pick, once.
        let line3 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":7}},"timestamp":"2026-09-03T10:00:04.000Z"}"#;
        let m = fold(&[head_p, line1, head_q, line3]).finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        assert_eq!(m.per_model["fast"].output, 2);
        // The guard survives a resume cursor.
        let acc = fold(&[head_p, line1, head_q]);
        let mut resumed = MetricsAcc::recording(&["effort", "permission", "client"]);
        resumed.restore(&acc.state());
        resumed.push(&serde_json::from_str::<Value>(line2).unwrap());
        let m = resumed.finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        assert_eq!(m.per_model.get("fast").map(|t| t.output).unwrap_or(0), 0);
    }

    /// A resumed cursor credits a GROWTH line under the pick the head named after the park:
    /// the guard crosses the cursor and the growth lands once, not the whole call again.
    #[test]
    fn a_restored_cursor_credits_growth_under_the_new_pick() {
        let head_p =
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":1}"#;
        let head_q = r#"{"type":"runtime-config","sessionId":"q","model":"fast","timestamp":2}"#;
        let line1 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let line3 = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":7}},"timestamp":"2026-09-03T10:00:04.000Z"}"#;
        let acc = fold(&[head_p, line1, head_q]);
        let mut resumed = MetricsAcc::recording(&["effort", "permission", "client"]);
        resumed.restore(&acc.state());
        resumed.push(&serde_json::from_str::<Value>(line3).unwrap());
        let m = resumed.finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        assert_eq!(m.per_model["fast"].output, 2);
    }

    /// A line recording no model guards on the RESOLVED name. If another line of the same
    /// call records the router, the pair reads as two calls and credits twice — pinned, not
    /// fixed: 0 of 31,342 repeat groups across three stores mix recorded and absent
    /// (2026-11-18), and inheriting the last recorded name instead would trade that
    /// unobserved over-count for an unobserved under-count on the restore subtraction check.
    /// Neither approach can verify the absent line's model; they differ only on calls that
    /// record the router, where the resolved name is the pick rather than the recording.
    #[test]
    fn a_line_without_a_recorded_model_guards_on_the_resolved_name() {
        let head_p =
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":1}"#;
        let named = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let bare = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:03.000Z"}"#;
        let m = fold(&[head_p, named, bare]).finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 10);
    }

    /// The fallback name is re-resolved through the CURRENT head: with the last resolved
    /// name the router, a later bare line of the same call guards under the head's new
    /// pick, not under the router the earlier line recorded — the pair reads as two calls.
    #[test]
    fn a_bare_line_guards_under_the_head_pick_when_the_last_name_is_the_router() {
        let head_auto = r#"{"type":"runtime-config","sessionId":"q","model":"auto","timestamp":1}"#;
        let named = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let head_p =
            r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","timestamp":2}"#;
        let bare = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","usage":{"output_tokens":5}},"timestamp":"2026-09-03T10:00:03.000Z"}"#;
        let m = fold(&[head_auto, named, head_p, bare]).finish();
        assert_eq!(m.per_model["auto"].output, 5);
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
    }

    /// The resume cursor carries the snapshot; the declaration stays the adapter's.
    #[test]
    fn runtime_survives_state_and_restore() {
        let acc = fold(&[
            r#"{"type":"assistant","effort":"xhigh","version":"2.1.220","message":{"model":"m","usage":{"output_tokens":1}},"timestamp":"2026-09-03T10:00:02.000Z"}"#,
        ]);
        let state = acc.state();
        let mut resumed = MetricsAcc::recording(&["effort", "permission", "client"]);
        resumed.restore(&state);
        let m = resumed.finish();
        assert_eq!(m.runtime.reasoning_effort.as_deref(), Some("xhigh"));
        assert_eq!(m.runtime.client_version.as_deref(), Some("2.1.220"));
        assert_eq!(m.runtime.recorded, vec!["effort", "permission", "client"]);
    }

    /// The qwork family's head, under the same fold: a real head carries the keys as null.
    #[test]
    fn runtime_reads_the_qwork_head_when_it_says_something() {
        let acc = fold(&[
            r#"{"type":"runtime-config","sessionId":"q","model":"qwork","reasoningEffort":"high","contextWindow":128000,"timestamp":1784282861519}"#,
        ]);
        let m = acc.finish();
        assert_eq!(m.runtime.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(m.runtime.context_window_tokens, Some(128_000));
        let m = fold(&[r#"{"type":"runtime-config","sessionId":"q","model":"","reasoningEffort":null,"contextWindow":null,"timestamp":1}"#]).finish();
        assert!(m.runtime.reasoning_effort.is_none() && m.runtime.context_window_tokens.is_none());
    }

    /// #s950: the Qoder CLI (1.1.102) writes the share of its context in use on each answer's
    /// usage, beside a head whose `contextWindow` is null and token counts of 0. The latest
    /// answer's share is the session's, context left reads from it (93% at 0.07 used, 90% at
    /// 0.1), the footer says it, and it survives a resume. A session without the key reads as
    /// before: no context left at all.
    #[test]
    fn a_qoder_answers_context_share_is_the_context_left() {
        let head = r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","reasoningEffort":null,"contextWindow":null,"timestamp":1}"#;
        let answer = |id: &str, ratio: &str| {
            format!(
                r#"{{"type":"assistant","version":"1.1.102-hotfix.6","message":{{"id":"{id}","model":"auto","usage":{{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"inference_geo":"","credits":1.5,"original_credits":1.5,"billable":true,"context_usage_ratio":{ratio}}}}},"timestamp":"2026-12-09T10:00:0{}.000Z"}}"#,
                id.len()
            )
        };
        let early = answer("m1", "0.07");
        let late = answer("m22", "0.1");
        let first = fold(&[head, &early]).finish();
        assert_eq!(first.runtime.context_used_ratio, Some(0.07));
        assert_eq!(first.context_left_percent(), Some(93));
        let acc = fold(&[head, &early, &late]);
        let state = acc.state();
        let m = acc.finish();
        assert_eq!(
            m.runtime.context_used_ratio,
            Some(0.1),
            "the latest answer's"
        );
        assert_eq!(m.context_left_percent(), Some(90));
        assert!(
            m.footer_segments()
                .iter()
                .any(|(text, _)| text == "90% context left"),
            "the footer says it: {:?}",
            m.footer_segments()
        );
        let mut resumed = MetricsAcc::recording(&["context", "effort"]);
        resumed.restore(&state);
        assert_eq!(resumed.finish().context_left_percent(), Some(90));
        // The token path still wins where a transcript records both counts.
        let mut both = m.clone();
        both.runtime.context_window_tokens = Some(200_000);
        both.runtime.context_used_tokens = Some(50_000);
        assert_eq!(both.context_left_percent(), Some(75));
        // A share stored a hair under a whole percent reads as that percent, as tokens would.
        let mut near = m.clone();
        near.runtime.context_used_ratio = Some(0.29);
        assert_eq!(near.context_left_percent(), Some(71));
        let without = fold(&[head, &answer("m1", "null")]).finish();
        assert!(without.runtime.context_used_ratio.is_none());
        assert_eq!(without.context_left_percent(), None);
    }

    /// #s1095: the Qoder CLI (1.1.102) writes `context_usage_ratio` on a compaction's
    /// `compactUsage` too, the share in use BEFORE it compacted (about 0.88 on denali). The
    /// context reading takes an answer's share alone, so a compaction after an answer at 0.1
    /// leaves 90% context left, and a compaction with no answer before it sets none. Its tokens
    /// still count, the cached part out of its input whether it carries the ratio or not.
    #[test]
    fn a_qoder_compactions_context_share_is_not_the_context_left() {
        let head = r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","reasoningEffort":null,"contextWindow":null,"timestamp":1}"#;
        let answer = r#"{"type":"assistant","version":"1.1.102-hotfix.6","message":{"id":"m1","model":"qmodel_latest","usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"inference_geo":"","credits":1.5,"original_credits":1.5,"billable":true,"context_usage_ratio":0.1}},"timestamp":"2026-12-17T01:00:00.000Z"}"#;
        let compaction = |ratio: &str| {
            format!(
                r#"{{"type":"system","subtype":"compact_boundary","version":"1.1.102-hotfix.6","uuid":"c1","compactMetadata":{{"trigger":"auto","preTokens":176000,"postTokens":9000}},"compactUsage":{{"input_tokens":175000,"output_tokens":6000,"cache_creation_input_tokens":0,"cache_read_input_tokens":2000,"credits":17.0,"context_usage_ratio":{ratio}}},"timestamp":"2026-12-17T01:05:00.000Z"}}"#
            )
        };
        let after = fold(&[head, answer, &compaction("0.88")]).finish();
        assert_eq!(after.runtime.context_used_ratio, Some(0.1), "the answer's");
        assert_eq!(after.context_left_percent(), Some(90));
        let t = after
            .per_model
            .get("qmodel_latest")
            .expect("the compaction's tokens");
        assert_eq!((t.input, t.cache_read, t.output), (173_000, 2_000, 6_000));
        let alone = fold(&[head, &compaction("0.88")]).finish();
        assert!(
            alone.runtime.context_used_ratio.is_none(),
            "no answer, no share"
        );
        assert_eq!(alone.context_left_percent(), None);
        let without = fold(&[head, answer, &compaction("null")]).finish();
        assert_eq!(without.per_model, after.per_model, "read alike either way");
    }

    /// The Qoder family's assistant records name the ROUTER ("auto"); the model the
    /// person picked is written reliably in the `runtime-config` head. The pick's tokens
    /// belong on the pick's row, not the router's. A head naming the router itself,
    /// an empty head, or a client writing real model names stays untouched.
    #[test]
    fn auto_buckets_under_the_runtime_config_selection() {
        let head = r#"{"type":"runtime-config","sessionId":"q","model":"qmodel_latest","reasoningEffort":null,"contextWindow":null,"timestamp":1784282861519}"#;
        let auto = r#"{"type":"assistant","requestId":"r1","message":{"role":"assistant","id":"m1","model":"auto","usage":{"input_tokens":10,"output_tokens":5}},"timestamp":"2026-09-03T10:00:02.000Z"}"#;
        let m = fold(&[head, auto]).finish();
        assert_eq!(m.runtime.model.as_deref(), Some("qmodel_latest"));
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        assert_eq!(m.per_model["qmodel_latest"].input, 10);
        assert!(
            !m.per_model.contains_key("auto"),
            "the router is not a model row: {:?}",
            m.per_model.keys()
        );
        assert_eq!(m.model, "qmodel_latest");
        // The answer clock names the pick too, so speed groups by it. An answer ends
        // when the next begins, so a second answer closes the first.
        let mut acc = fold(&[head, auto]);
        acc.push(
            &serde_json::from_str::<Value>(
                r#"{"type":"user","message":{"role":"user","content":"hi"},"timestamp":"2026-09-03T10:00:04.000Z"}"#,
            )
            .unwrap(),
        );
        acc.push(
            &serde_json::from_str::<Value>(
                r#"{"type":"assistant","requestId":"r2","message":{"role":"assistant","id":"m2","model":"auto","usage":{"input_tokens":1,"output_tokens":1}},"timestamp":"2026-09-03T10:00:05.000Z"}"#,
            )
            .unwrap(),
        );
        assert_eq!(
            acc.answer().map(|a| a.model),
            Some("qmodel_latest".to_string())
        );
        // The selection crosses a resume cursor like every runtime fact.
        let acc = fold(&[head]);
        let mut resumed = MetricsAcc::recording(&["effort", "permission", "client"]);
        resumed.restore(&acc.state());
        resumed.push(&serde_json::from_str::<Value>(auto).unwrap());
        let m = resumed.finish();
        assert_eq!(m.per_model["qmodel_latest"].output, 5);
        assert!(!m.per_model.contains_key("auto"));
        // A head naming the router itself leaves the router's row as it was.
        let router_head =
            r#"{"type":"runtime-config","sessionId":"q","model":"auto","timestamp":1}"#;
        let m = fold(&[router_head, auto]).finish();
        assert_eq!(m.per_model["auto"].output, 5);
        // An empty head names nothing; the router's row stays.
        let empty_head = r#"{"type":"runtime-config","sessionId":"q","model":"","timestamp":1}"#;
        let m = fold(&[empty_head, auto]).finish();
        assert_eq!(m.per_model["auto"].output, 5);
        // A client that writes real model names keeps them, head or no head.
        let named = r#"{"type":"assistant","requestId":"r2","message":{"role":"assistant","id":"m2","model":"qwork-ultimate","usage":{"input_tokens":1,"output_tokens":7}},"timestamp":"2026-09-03T10:00:03.000Z"}"#;
        let m = fold(&[head, named]).finish();
        assert_eq!(m.per_model["qwork-ultimate"].output, 7);
        assert!(!m.per_model.contains_key("qmodel_latest"));
        assert_eq!(m.model, "qwork-ultimate");
    }
}

/// #s47: a model priced by prompt length — Claude Haiku 5.5, 5x on every class over 100,000
/// prompt tokens — has each request judged by its own prompt.
#[cfg(test)]
mod long_prompt_tests {
    use super::*;
    use claude_replay_engine::seam::LongPrompt;

    /// A Haiku 5.5 call whose prompt is `input` new tokens, `write` cache writes and `read`
    /// cache reads. Synthetic.
    fn haiku(id: &str, input: u64, write: u64, read: u64, out: u64) -> Value {
        serde_json::json!({"type": "assistant", "requestId": format!("req_{id}"),
            "message": {"role": "assistant", "id": format!("msg_{id}"), "model": "claude-haiku-5-5",
                "usage": {"input_tokens": input, "cache_creation_input_tokens": write,
                    "cache_read_input_tokens": read, "output_tokens": out}},
            "timestamp": "2026-10-08T10:00:00Z"})
    }

    fn usd(acc: &MetricsAcc) -> f64 {
        let m = acc.clone().finish();
        assert!(!m.cost_partial, "Haiku 5.5 is priced, not a lower bound");
        m.cost_usd.expect("priced")
    }

    fn close(got: f64, want: f64) -> bool {
        (got - want).abs() < 1e-12
    }

    /// #s47: the prompt is input + cache writes + cache reads, and the higher rate starts OVER
    /// 100,000 — at exactly 100,000 a request pays the standard rates.
    #[test]
    fn haiku_5_5_prices_each_request_by_its_prompt_and_the_boundary_is_strict() {
        // 10,000 + 20,000 + 70,000 = 100,000: standard. Output $0.50/MTok.
        let mut at = MetricsAcc::default();
        at.push(&haiku("A", 10_000, 20_000, 70_000, 1_000));
        let standard =
            (10_000.0 * 0.10 + 20_000.0 * 0.125 + 70_000.0 * 0.01 + 1_000.0 * 0.50) / 1e6;
        assert!(close(usd(&at), standard), "{} != {standard}", usd(&at));
        assert!(at.clone().finish().per_model["claude-haiku-5-5"]
            .long_prompt
            .is_empty());
        // One more token of cache read: the whole request at 5x, every class.
        let mut over = MetricsAcc::default();
        over.push(&haiku("B", 10_000, 20_000, 70_001, 1_000));
        let long =
            5.0 * (10_000.0 * 0.10 + 20_000.0 * 0.125 + 70_001.0 * 0.01 + 1_000.0 * 0.50) / 1e6;
        assert!(close(usd(&over), long), "{} != {long}", usd(&over));
        // A session with both sums them.
        let mut both = MetricsAcc::default();
        both.push(&haiku("A", 10_000, 20_000, 70_000, 1_000));
        both.push(&haiku("B", 10_000, 20_000, 70_001, 1_000));
        assert!(close(usd(&both), standard + long), "{}", usd(&both));
        let bucket = both.clone().finish().per_model["claude-haiku-5-5"];
        assert_eq!(bucket.cache_read, 140_001, "the totals hold every token");
        assert_eq!(
            bucket.long_prompt.cache_read, 70_001,
            "the subset only the long request's"
        );
    }

    /// One call written as several lines is judged once, as a call: its later lines' growth
    /// joins the tier its prompt put it in, and a prompt that grows over the line across the
    /// lines moves what the call had credited before.
    #[test]
    fn a_call_over_several_lines_keeps_one_tier() {
        let mut acc = MetricsAcc::default();
        acc.push(&haiku("C", 5, 0, 150_000, 10));
        acc.push(&haiku("C", 5, 0, 150_000, 400));
        let b = acc.clone().finish().per_model["claude-haiku-5-5"];
        assert_eq!((b.output, b.long_prompt.output), (400, 400));
        assert_eq!(b.long_prompt.cache_read, 150_000, "credited once");

        let mut crossing = MetricsAcc::default();
        crossing.push(&haiku("D", 5, 0, 99_000, 10));
        crossing.push(&haiku("D", 5, 0, 120_000, 30));
        let b = crossing.clone().finish().per_model["claude-haiku-5-5"];
        assert_eq!(
            b.long_prompt,
            LongPrompt::from(TokenCounts {
                input: 5,
                cache_read: 120_000,
                output: 30,
                ..Default::default()
            })
        );
        assert_eq!(b.cache_read, 120_000);
    }

    /// The tier crosses a resume as the call does: a cursor parked inside a long call adds only
    /// the growth, to the subset.
    #[test]
    fn the_tier_survives_a_resume_inside_a_call() {
        let mut before = MetricsAcc::default();
        before.push(&haiku("E", 5, 0, 150_000, 10));
        let parked = before.state();
        let mut after = MetricsAcc::default();
        after.restore(&parked);
        after.push(&haiku("E", 5, 0, 150_000, 400));
        let b = after.clone().finish().per_model["claude-haiku-5-5"];
        assert_eq!((b.output, b.long_prompt.output), (400, 400));
        assert_eq!(b.long_prompt.cache_read, 150_000);
    }

    /// #s56: a push to a model priced by prompt length names its request's billing class, the
    /// same judgement as the subset, so a consumer that keeps classes per delta prices it alike
    /// and knows it exact (the engine's `a_long_request_s_context_uses_the_model_s_own_factors`
    /// prices these classes).
    #[test]
    fn each_request_to_a_model_priced_by_prompt_names_its_class() {
        let standard = |line: Value| {
            let mut line = line;
            let usage = line.pointer_mut("/message/usage").unwrap();
            usage["service_tier"] = "standard".into();
            usage["speed"] = "standard".into();
            line
        };
        let class = |long: bool| {
            Some(RequestPricing {
                tier: ServiceTier::Standard,
                long_context: Some(long),
                tier_confirmed: true,
            })
        };
        let mut acc = MetricsAcc::default();
        acc.push(&standard(haiku("A", 10_000, 20_000, 70_000, 1_000)));
        assert_eq!(
            acc.request_pricing(),
            class(false),
            "exactly 100,000 is standard"
        );
        acc.push(&standard(haiku("B", 10_000, 20_000, 70_001, 1_000)));
        assert_eq!(acc.request_pricing(), class(true));
        // An identical repeat credits nothing, so it has no class; growth keeps the call's.
        acc.push(&standard(haiku("B", 10_000, 20_000, 70_001, 1_000)));
        assert_eq!(acc.request_pricing(), None);
        acc.push(&standard(haiku("B", 10_000, 20_000, 70_001, 1_400)));
        assert_eq!(acc.request_pricing(), class(true));
        // A line with no usage clears it.
        acc.push(
            &serde_json::json!({"type": "user", "message": {"role": "user", "content": "go"}}),
        );
        assert_eq!(acc.request_pricing(), None);
        assert!(!acc.state().to_string().contains("request_pricing"));

        // A repeat whose prompt crossed the line moved the call's earlier credit: no class.
        let mut crossing = MetricsAcc::default();
        crossing.push(&standard(haiku("D", 5, 0, 99_000, 10)));
        assert_eq!(crossing.request_pricing(), class(false));
        crossing.push(&standard(haiku("D", 5, 0, 120_000, 30)));
        assert_eq!(crossing.request_pricing(), None);

        // A tier the provider did not return, or another speed, is not confirmed.
        let mut unrecorded = MetricsAcc::default();
        unrecorded.push(&haiku("G", 5, 0, 150_000, 10));
        assert_eq!(
            unrecorded.request_pricing(),
            Some(RequestPricing {
                tier: ServiceTier::Unknown,
                long_context: Some(true),
                tier_confirmed: false,
            })
        );
        let mut fast = standard(haiku("H", 5, 0, 150_000, 10));
        fast["message"]["usage"]["speed"] = "fast".into();
        unrecorded.push(&fast);
        assert!(!unrecorded.request_pricing().unwrap().tier_confirmed);

        // A model with one rate whatever the request has no class to name.
        let mut opus = MetricsAcc::default();
        opus.push(&serde_json::json!({"type": "assistant", "requestId": "req_I",
            "message": {"role": "assistant", "id": "msg_I", "model": "claude-opus-4-7",
                "usage": {"input_tokens": 2, "cache_read_input_tokens": 500_000, "output_tokens": 100,
                    "service_tier": "standard"}}}));
        assert_eq!(opus.request_pricing(), None);
    }

    /// #s78: fast mode is a request's SPEED. On Fable 5.2, Mythos 5.2 (#s445), Opus 5.5, Opus 5 and Opus 4.8, which the catalog
    /// prices fast at 2x on every class, a push recorded with `usage.speed` "fast" names a
    /// confirmed Fast class (the engine's `fast_mode_is_twice_standard_where_the_page_offers_it`
    /// prices it at twice standard); a standard-speed push names Standard; Opus 4.7, which refuses fast mode, names none; and a
    /// `service_tier` "priority" (the Priority Tier, not fast mode) is not taken for Fast.
    #[test]
    fn a_fast_mode_request_names_the_fast_class_where_the_catalog_prices_it() {
        let line = |model: &str, id: &str, speed: &str, tier: &str| {
            serde_json::json!({"type": "assistant", "requestId": format!("req_{id}"),
                "message": {"role": "assistant", "id": format!("msg_{id}"), "model": model,
                    "usage": {"input_tokens": 1_000, "cache_creation_input_tokens": 2_000,
                        "cache_read_input_tokens": 30_000, "output_tokens": 500,
                        "service_tier": tier, "speed": speed}}})
        };
        for model in [
            "claude-fable-5-2",
            "claude-mythos-5-2",
            "claude-opus-5-5",
            "claude-opus-5",
            "claude-opus-4-8",
        ] {
            let mut acc = MetricsAcc::default();
            acc.push(&line(model, "F", "fast", "standard"));
            let fast = acc
                .request_pricing()
                .expect("a fast request names its class");
            assert_eq!(
                fast,
                RequestPricing {
                    tier: ServiceTier::Fast,
                    long_context: None,
                    tier_confirmed: true,
                },
                "{model}"
            );
            acc.push(&line(model, "S", "standard", "standard"));
            let standard = acc.request_pricing().expect("so does a standard one");
            assert_eq!(
                (standard.tier, standard.tier_confirmed),
                (ServiceTier::Standard, true)
            );

            let mut priority = MetricsAcc::default();
            priority.push(&line(model, "P", "standard", "priority"));
            assert_eq!(
                priority.request_pricing().unwrap().tier,
                ServiceTier::Unknown,
                "{model}: the Priority Tier is not fast mode"
            );
        }
        let mut refused = MetricsAcc::default();
        refused.push(&line("claude-opus-4-7", "R", "fast", "standard"));
        assert_eq!(refused.request_pricing(), None, "Opus 4.7 has no fast rule");
    }

    /// A model the catalog prices at one rate whatever the prompt never gets a subset.
    #[test]
    fn a_model_without_a_prompt_rule_keeps_no_subset() {
        let mut acc = MetricsAcc::default();
        acc.push(&serde_json::json!({"type": "assistant", "requestId": "req_F",
            "message": {"role": "assistant", "id": "msg_F", "model": "claude-opus-4-8",
                "usage": {"input_tokens": 2, "cache_read_input_tokens": 500_000, "output_tokens": 100}}}));
        assert!(acc.clone().finish().per_model["claude-opus-4-8"]
            .long_prompt
            .is_empty());
    }
}

#[cfg(test)]
mod copied_reply_tests {
    use super::*;
    use claude_replay_engine::seam::estimate_cost;

    /// A reply line in session `in_session` that `requested_in`'s API request produced (#s683,
    /// Claude Code 2.1.331): a session moved or forked from another opens with that session's
    /// replies copied in, each `sessionId` rewritten to the new session, and tags each copy with
    /// `requestSessionId` naming the session it was billed to. `None` writes no key, as the new
    /// session's own replies have. With `advised`, the call also consulted the advisor.
    /// Synthetic — never built from a real transcript.
    fn reply_in(
        in_session: &str,
        requested_in: Option<&str>,
        id: &str,
        out: u64,
        advised: bool,
    ) -> Value {
        let mut usage = serde_json::json!({"input_tokens": 2, "output_tokens": out,
            "cache_creation_input_tokens": 945, "cache_read_input_tokens": 1_000});
        if advised {
            usage["iterations"] = serde_json::json!([
                {"type": "message", "input_tokens": 2, "output_tokens": out},
                {"type": "advisor_message", "model": "claude-fable-5-1",
                    "input_tokens": 1_000, "output_tokens": 100}]);
        }
        let mut line = serde_json::json!({"type": "assistant", "sessionId": in_session,
            "requestId": format!("req_{id}"), "timestamp": "2026-11-24T10:00:00Z",
            "message": {"role": "assistant", "id": id, "model": "claude-opus-4-8",
                "usage": usage}});
        if let Some(from) = requested_in {
            line["requestSessionId"] = serde_json::json!(from);
        }
        line
    }

    /// A reply line as the clients before `requestSessionId` wrote it (#s688, 2.1.287 to
    /// 2.1.310): no key, and `session_id` naming the session the reply was made in, which a
    /// copy keeps while its `sessionId` is rewritten. Synthetic.
    fn older_reply_in(in_session: &str, made_in: &str, id: &str, out: u64) -> Value {
        let mut line = reply_in(in_session, None, id, out, false);
        line["session_id"] = serde_json::json!(made_in);
        line
    }

    /// #s688: a fork by an older client, in miniature: two copied calls carrying the parent's
    /// `session_id` and no key, then the session's own call, which names this session there.
    /// Priced as the key would have it: the copies only in the parent.
    #[test]
    fn a_reply_an_older_client_copied_is_priced_only_where_it_was_made() {
        let mut acc = MetricsAcc::default();
        for line in [
            older_reply_in("new", "old", "msg_A", 5),
            older_reply_in("new", "old", "msg_A", 40),
            older_reply_in("new", "old", "msg_B", 7),
            older_reply_in("new", "new", "msg_C", 11),
        ] {
            acc.push(&line);
        }
        let m = acc.finish();
        let opus = m.per_model["claude-opus-4-8"];
        assert_eq!(
            (
                opus.input,
                opus.cache_creation,
                opus.cache_read,
                opus.output
            ),
            (2, 945, 1_000, 11),
            "msg_C only"
        );
    }

    /// #s688: the key wins where both are written, and a sub-agent's line never reads
    /// `session_id` (its `sessionId` names the root session, so a `session_id` naming the
    /// sub-agent would read as a copy). Each of these is the session's own reply.
    #[test]
    fn session_id_decides_only_without_the_key_and_outside_a_sub_agent() {
        let mut keyed = older_reply_in("new", "old", "msg_A", 5);
        keyed["requestSessionId"] = serde_json::json!("new");
        let mut sub_agent = older_reply_in("root", "agent-1", "msg_B", 7);
        sub_agent["isSidechain"] = serde_json::json!(true);
        let same = older_reply_in("new", "new", "msg_C", 11);
        for line in [&keyed, &sub_agent, &same] {
            assert!(!copied_reply(line), "{line}");
        }
        let mut copied = older_reply_in("new", "new", "msg_D", 13);
        copied["requestSessionId"] = serde_json::json!("old");
        assert!(copied_reply(&copied), "the key names the parent: a copy");
        assert!(copied_reply(&older_reply_in("new", "old", "msg_E", 17)));
        assert!(
            !copied_reply(&older_reply_in("new", "", "msg_F", 19)),
            "an empty session_id names no session"
        );
    }

    /// #s688: an older client's fork carried its parent's tally too: on hong-devserver 9 of the 12
    /// forks' only epoch began at the parent's own `startTime`, before the fork's last copy (one
    /// fork with no reply of its own reported $3,492.62). So an unkeyed copy sets the #s687
    /// cutoff as a keyed one does: the carried epoch is left out, and one begun after the copies
    /// is reported. The copies are dated 2026-11-24T10:00:00Z (`reply_in`).
    #[test]
    fn an_older_fork_s_carried_tally_is_not_reported_as_its_own() {
        const COPY_MS: i64 = 1_795_514_400_000; // 2026-11-24T10:00:00Z
        let cost_state = |start: i64, usd: f64| {
            serde_json::json!({"type": "cost-state", "sessionId": "new", "startTime": start,
                "totalCostUSD": usd, "totalDuration": 600_000, "hasUnknownModelCost": false})
        };
        let mut acc = MetricsAcc::default();
        for line in [
            older_reply_in("new", "old", "msg_A", 5),
            older_reply_in("new", "new", "msg_C", 11),
            cost_state(COPY_MS - 86_400_000, 3_492.62),
        ] {
            acc.push(&line);
        }
        assert!(acc.clone().finish().reported_cost.is_none());
        acc.push(&cost_state(COPY_MS + 300_000, 3.5));
        let r = acc.finish().reported_cost.expect("the fork's own tally");
        assert_eq!((r.epochs, r.usd), (1, 3.5));
    }

    /// A continued session's own reply as clients 2.1.326 on may write it (agent-metrics#s2875):
    /// no `requestSessionId`, and `session_id` still naming the session this one continues.
    /// Synthetic.
    fn continued_reply_in(in_session: &str, continues: &str, id: &str, out: u64) -> Value {
        let mut line = older_reply_in(in_session, continues, id, out);
        line["version"] = serde_json::json!("2.1.353");
        line
    }

    /// agent-metrics#s2875: a session continued from another opens with tagged copies, then makes
    /// calls of its own whose `session_id` still names the old session. The copies count only in
    /// the old session, and each of its own calls counts here, once, at every cursor position.
    #[test]
    fn a_continued_session_s_own_replies_count_though_session_id_names_the_old_one() {
        let mut copy = continued_reply_in("new", "old", "msg_A", 5);
        copy["requestSessionId"] = serde_json::json!("old");
        let lines = [
            copy,
            continued_reply_in("new", "old", "msg_B", 7),
            continued_reply_in("new", "old", "msg_B", 40),
            continued_reply_in("new", "old", "msg_C", 11),
            // Once the client is started again, `session_id` names this session.
            continued_reply_in("new", "new", "msg_D", 13),
        ];
        for cut in 0..=lines.len() {
            let mut before = MetricsAcc::default();
            for line in &lines[..cut] {
                before.push(line);
            }
            let mut after = MetricsAcc::default();
            after.restore(&before.state());
            for line in &lines[cut..] {
                after.push(line);
            }
            let opus = after.finish().per_model["claude-opus-4-8"];
            assert_eq!(
                (
                    opus.input,
                    opus.cache_creation,
                    opus.cache_read,
                    opus.output
                ),
                (6, 2_835, 3_000, 64),
                "msg_B, msg_C and msg_D, parked after line {cut}"
            );
        }
    }

    /// agent-metrics#s2875: `session_id` decides only on a line from a client that could not tag
    /// a copy: one before 2.1.326, or one whose version is missing or no version at all.
    #[test]
    fn session_id_decides_only_for_a_client_that_could_not_tag_a_copy() {
        let from = |version: Option<&str>| {
            let mut line = older_reply_in("new", "old", "msg_A", 5);
            if let Some(version) = version {
                line["version"] = serde_json::json!(version);
            }
            copied_reply(&line)
        };
        for older in ["2.1.287", "2.1.311", "2.1.325", "1.1.107-hotfix.6", "dev"] {
            assert!(from(Some(older)), "{older}: a copy");
        }
        assert!(from(None), "no version: a copy");
        // A part's suffix is no part of its number: a pre-release of the first client that tags does too.
        for tagging in [
            "2.1.326",
            "2.1.326-dev.1",
            "2.1.353",
            "2.2.0",
            "3.0.0-beta.1",
        ] {
            assert!(!from(Some(tagging)), "{tagging}: the session's own");
        }
    }

    /// agent-metrics#s2875: a session's own replies set no #s687 cutoff, so the client's tally of
    /// a continued session is reported. The replies are dated 2026-11-24T10:00:00Z (`reply_in`).
    #[test]
    fn a_continued_session_s_own_tally_is_reported() {
        const REPLY_MS: i64 = 1_795_514_400_000; // 2026-11-24T10:00:00Z
        let mut acc = MetricsAcc::default();
        acc.push(&continued_reply_in("new", "old", "msg_A", 5));
        acc.push(
            &serde_json::json!({"type": "cost-state", "sessionId": "new",
            "startTime": REPLY_MS - 60_000, "totalCostUSD": 3.5, "totalDuration": 600_000,
            "hasUnknownModelCost": false}),
        );
        let r = acc.finish().reported_cost.expect("the session's own tally");
        assert_eq!((r.epochs, r.usd), (1, 3.5));
    }

    /// The moved session's transcript in miniature: two copied calls (one over two lines, one
    /// that consulted the advisor), then the session's own call, then a reply whose key names
    /// its own session.
    fn moved_session() -> Vec<Value> {
        vec![
            reply_in("new", Some("old"), "msg_A", 5, false),
            reply_in("new", Some("old"), "msg_A", 40, false),
            reply_in("new", Some("old"), "msg_B", 7, true),
            reply_in("new", None, "msg_C", 11, false),
            reply_in("new", Some("new"), "msg_D", 13, false),
        ]
    }

    /// #s687: a moved or forked session's client tally that began before its last copied reply is
    /// the other session's, carried over, and is not reported as this one's; an epoch that began
    /// after it is this session's own and still counts, and a session with no copies keeps every
    /// epoch. The copies are dated 2026-11-24T10:00:00Z (`reply_in`).
    #[test]
    fn a_tally_carried_over_from_the_session_a_move_came_from_is_not_this_one_s() {
        const COPY_MS: i64 = 1_795_514_400_000; // 2026-11-24T10:00:00Z
        let cost_state = |start: i64, usd: f64, duration_ms: i64| {
            serde_json::json!({"type": "cost-state", "sessionId": "new", "startTime": start,
                "totalCostUSD": usd, "totalDuration": duration_ms, "hasUnknownModelCost": false})
            .to_string()
        };
        // The carried tally ends last, so the window must end with the epoch kept, not with it.
        let carried = cost_state(COPY_MS - 41_775_000, 26.02, 43_000_000);
        let own = cost_state(COPY_MS + 300_000, 3.5, 600_000);
        let fold = |lines: &[Value], tallies: &[&str]| {
            let mut acc = MetricsAcc::default();
            for line in lines {
                acc.push(line);
            }
            for t in tallies {
                acc.push(&serde_json::from_str::<Value>(t).unwrap());
            }
            acc
        };

        // The moved session's only tally is the carried one: no tally is reported.
        let moved = moved_session();
        assert!(fold(&moved, &[&carried]).finish().reported_cost.is_none());

        // A later process of its own, counting afresh, is reported alone, over its own window.
        let r = fold(&moved, &[&carried, &own])
            .finish()
            .reported_cost
            .expect("the session's own tally");
        assert_eq!((r.epochs, r.usd), (1, 3.5));
        assert_eq!(r.from_ms, Some(COPY_MS + 300_000));
        assert_eq!(r.through_ms, Some(COPY_MS + 900_000));

        // The same across a cursor parked between the carried tally and its own.
        let mut resumed = MetricsAcc::default();
        resumed.restore(&fold(&moved, &[&carried]).state());
        resumed.push(&serde_json::from_str::<Value>(&own).unwrap());
        let r = resumed
            .finish()
            .reported_cost
            .expect("the session's own tally");
        assert_eq!(
            (r.epochs, r.usd, r.through_ms),
            (1, 3.5, Some(COPY_MS + 900_000))
        );

        // And restored whole: each epoch's end crosses the cursor, or the window would end with the
        // carried tally.
        let mut whole = MetricsAcc::default();
        whole.restore(&fold(&moved, &[&carried, &own]).state());
        let r = whole
            .finish()
            .reported_cost
            .expect("the session's own tally");
        assert_eq!(r.through_ms, Some(COPY_MS + 900_000));

        // With no copies, the same early epoch is the session's own and counts.
        let unmoved: Vec<Value> = moved
            .iter()
            .cloned()
            .map(|mut l| {
                l.as_object_mut().unwrap().remove("requestSessionId");
                l
            })
            .collect();
        let r = fold(&unmoved, &[&carried, &own])
            .finish()
            .reported_cost
            .expect("both tallies");
        assert_eq!(r.epochs, 2);
        assert!((r.usd - 29.52).abs() < 1e-9, "{}", r.usd);
    }

    /// #s683: a reply copied from the session whose request produced it is priced there and only
    /// there. Measured on denali (2026-11-24): a 2.1.331 move copied 330 calls, 567 lines, each
    /// with the same usage in both files, and the monitor priced each in both. The session's own
    /// calls count as before, and so does a reply whose key names this very session.
    #[test]
    fn a_reply_copied_from_another_session_is_priced_only_there() {
        let mut acc = MetricsAcc::default();
        for line in moved_session() {
            acc.push(&line);
        }
        let m = acc.finish();
        let opus = m.per_model["claude-opus-4-8"];
        assert_eq!(
            (
                opus.input,
                opus.cache_creation,
                opus.cache_read,
                opus.output
            ),
            (4, 1_890, 2_000, 24),
            "msg_C and msg_D only"
        );
        assert!(
            !m.per_model.contains_key("claude-fable-5-1"),
            "a copied call's advisor is the other session's too"
        );
        let want = estimate_cost("claude-opus-4-8", 4, 1_890, 2_000, 24).unwrap();
        assert!(
            (m.cost_usd.unwrap() - want).abs() < 1e-9,
            "{:?}",
            m.cost_usd
        );
    }

    /// #s683: a copied line hands a consumer no token delta, so no usage id either, and the
    /// session's first own call after the copies is a call of its own.
    #[test]
    fn a_copied_reply_names_no_usage_unit() {
        let mut acc = MetricsAcc::default();
        let lines = moved_session();
        acc.push(&lines[0]);
        assert_eq!(acc.usage_id(), None);
        assert_eq!(acc.request_pricing(), None);
        acc.push(&lines[3]);
        assert_eq!(acc.usage_id().as_deref(), Some("msg_C/req_msg_C"));
    }

    /// #s683: a record with the key and no `sessionId` cannot be told a copy, so it counts, as a
    /// line naming no call does.
    #[test]
    fn a_key_with_no_session_to_compare_counts() {
        let mut line = reply_in("new", Some("old"), "msg_E", 9, false);
        line.as_object_mut().unwrap().remove("sessionId");
        let mut acc = MetricsAcc::default();
        acc.push(&line);
        assert_eq!(acc.finish().per_model["claude-opus-4-8"].output, 9);
    }

    /// #s683: a copied line between two lines of one of the session's own calls leaves that call
    /// credited once, with its growth: a copy must not reset the repeat guard, or the call's next
    /// line is credited whole again. Held at every cursor position too.
    #[test]
    fn a_copy_inside_an_own_call_leaves_the_call_credited_once() {
        let lines = [
            reply_in("new", None, "msg_C", 5, false),
            reply_in("new", Some("old"), "msg_B", 7, false),
            reply_in("new", None, "msg_C", 40, false),
        ];
        for cut in 0..=lines.len() {
            let mut before = MetricsAcc::default();
            for line in &lines[..cut] {
                before.push(line);
            }
            let mut after = MetricsAcc::default();
            after.restore(&before.state());
            for line in &lines[cut..] {
                after.push(line);
            }
            let opus = after.finish().per_model["claude-opus-4-8"];
            assert_eq!(
                (opus.input, opus.cache_read, opus.output),
                (2, 1_000, 40),
                "parked after line {cut}"
            );
        }
    }

    /// #s683: a cursor parked at any line of the moved session resumes to the same totals.
    #[test]
    fn a_moved_session_resumes_to_the_same_totals_at_every_line() {
        let lines = moved_session();
        let mut whole = MetricsAcc::default();
        for line in &lines {
            whole.push(line);
        }
        let want = whole.finish().per_model;
        for cut in 0..=lines.len() {
            let mut before = MetricsAcc::default();
            for line in &lines[..cut] {
                before.push(line);
            }
            let mut after = MetricsAcc::default();
            after.restore(&before.state());
            for line in &lines[cut..] {
                after.push(line);
            }
            assert_eq!(after.finish().per_model, want, "parked after line {cut}");
        }
    }
}

#[cfg(test)]
mod answer_tests {
    use super::*;

    /// A line for the answer clock (#s341): an assistant line of answer `id` at `ts` with `out`
    /// output tokens, a user line (a prompt or a tool result), or a line with no time.
    /// Synthetic — never built from a real transcript.
    fn part(id: &str, out: u64, ts: &str) -> Value {
        serde_json::json!({"type": "assistant", "timestamp": ts, "message": {
            "role": "assistant", "id": id, "model": "claude-opus-4-8",
            "usage": {"input_tokens": 2, "output_tokens": out}}})
    }
    fn user(ts: &str) -> Value {
        serde_json::json!({"type": "user", "timestamp": ts,
            "message": {"role": "user", "content": "go"}})
    }
    /// A record Claude Code writes out of time order: an attachment stamped after the answer's
    /// first line, though it sits before it.
    fn late(ts: &str) -> Value {
        serde_json::json!({"type": "attachment", "timestamp": ts,
            "attachment": {"type": "total_tokens_reminder"}})
    }

    /// Every answer the pushes end, then the one still open — what a consumer reading the whole
    /// file collects.
    fn answers(acc: &mut MetricsAcc, lines: &[Value]) -> Vec<AnswerTiming> {
        let mut out = Vec::new();
        for line in lines {
            acc.push(line);
            out.extend(acc.answer());
        }
        out.extend(acc.open_answer());
        out
    }

    fn secs(ts: &str) -> Option<f64> {
        epoch_secs(ts)
    }

    /// #s683: a reply copied from the session whose request produced it is that session's
    /// answer, timed there; here it is no answer, as a Codex fork's copied items are not. The
    /// copies keep their own timestamps, so timing them here hands each answer out twice.
    #[test]
    fn a_reply_copied_from_another_session_is_no_answer() {
        let copied = |id: &str, ts: &str| {
            let mut line = part(id, 30, ts);
            line["sessionId"] = serde_json::json!("new");
            line["requestSessionId"] = serde_json::json!("old");
            line
        };
        let mut own = part("msg_01C", 30, "2026-11-24T10:00:11Z");
        own["sessionId"] = serde_json::json!("new");
        let got = answers(
            &mut MetricsAcc::default(),
            &[
                user("2026-11-24T10:00:00Z"),
                copied("msg_01A", "2026-11-24T10:00:01Z"),
                user("2026-11-24T10:00:02Z"),
                copied("msg_01B", "2026-11-24T10:00:03Z"),
                user("2026-11-24T10:00:10Z"),
                own,
            ],
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].id, "msg_01C");
        assert_eq!(got[0].sent, secs("2026-11-24T10:00:10Z"));
        assert_eq!(got[0].first, secs("2026-11-24T10:00:11Z"));
    }

    /// #s341: an answer written as several lines, a tool result between two of them, is ONE
    /// record: sent at the prompt (never at a record written out of time order before it), first
    /// and last at its first and last line, the highest output count, and it ends only when the
    /// next answer begins.
    #[test]
    fn an_answer_over_several_lines_is_one_timed_record() {
        let mut acc = MetricsAcc::default();
        let got = answers(
            &mut acc,
            &[
                user("2026-10-30T10:00:00.250Z"),
                late("2026-10-30T10:00:03.000Z"),
                part("msg_01A", 6, "2026-10-30T10:00:02.000Z"),
                part("msg_01A", 6, "2026-10-30T10:00:05.500Z"),
                user("2026-10-30T10:00:06.000Z"),
                part("msg_01A", 478, "2026-10-30T10:00:07.750Z"),
                user("2026-10-30T10:00:09.000Z"),
                part("msg_bdrk_01B", 90, "2026-10-30T10:00:12.000Z"),
            ],
        );
        assert_eq!(got.len(), 2, "{got:?}");
        let a = &got[0];
        assert_eq!(a.id, "msg_01A");
        assert_eq!(a.model, "claude-opus-4-8");
        assert_eq!(a.provider, None);
        assert_eq!(
            a.sent,
            secs("2026-10-30T10:00:00.250Z"),
            "the prompt, not the late record"
        );
        assert_eq!(a.first, secs("2026-10-30T10:00:02.000Z"));
        assert_eq!(
            a.last,
            secs("2026-10-30T10:00:07.750Z"),
            "the tool result did not end it"
        );
        assert_eq!(a.lines, 3);
        assert_eq!(a.output_tokens, Some(478));
        let b = &got[1];
        assert_eq!(b.id, "msg_bdrk_01B");
        assert_eq!(b.sent, secs("2026-10-30T10:00:09.000Z"));
        assert_eq!(
            (b.first, b.last, b.lines),
            (b.last, secs("2026-10-30T10:00:12.000Z"), 1)
        );
    }

    /// #s341: the answer a push ended is handed out on that push only, and the session's last
    /// answer is open, never ended, until another begins; a `<synthetic>` record (the client's own
    /// API error) is no answer and ends none; a part with no time keeps the last time seen.
    #[test]
    fn an_answer_ends_only_when_another_begins() {
        let mut acc = MetricsAcc::default();
        acc.push(&user("2026-10-30T10:00:00Z"));
        acc.push(&part("msg_01A", 10, "2026-10-30T10:00:01Z"));
        assert_eq!(acc.answer(), None);
        assert_eq!(acc.open_answer().map(|a| a.id).as_deref(), Some("msg_01A"));
        let mut synthetic = part("msg_synth", 0, "2026-10-30T10:00:02Z");
        synthetic["message"]["model"] = "<synthetic>".into();
        acc.push(&synthetic);
        let mut untimed = part("msg_01A", 12, "");
        untimed.as_object_mut().unwrap().remove("timestamp");
        acc.push(&untimed);
        assert_eq!(acc.answer(), None);
        let a = acc.open_answer().unwrap();
        assert_eq!((a.lines, a.output_tokens), (2, Some(12)));
        assert_eq!(
            a.last,
            secs("2026-10-30T10:00:01Z"),
            "an untimed part keeps the last time"
        );
        acc.push(&part("msg_01B", 10, "2026-10-30T10:00:04Z"));
        assert_eq!(acc.answer().map(|a| a.id).as_deref(), Some("msg_01A"));
        let b = acc.open_answer().unwrap();
        assert_eq!(b.sent, secs("2026-10-30T10:00:00Z"), "the latest request");
        acc.push(&part("msg_01B", 10, "2026-10-30T10:00:05Z"));
        assert_eq!(
            acc.answer(),
            None,
            "handed out once, on the push that ended it"
        );
    }

    /// #s341: a sub-agent's own file marks every line `isSidechain`, and its answers are timed
    /// like any (the review of #s341: skipping such lines lost every sub-agent's answers).
    #[test]
    fn a_sub_agent_s_own_file_is_timed_like_any() {
        let side = |mut v: Value| {
            v["isSidechain"] = true.into();
            v
        };
        let got = answers(
            &mut MetricsAcc::default(),
            &[
                side(user("2026-10-30T10:00:00Z")),
                side(part("msg_01A", 300, "2026-10-30T10:00:03Z")),
                side(part("msg_01A", 300, "2026-10-30T10:00:04Z")),
            ],
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].sent, secs("2026-10-30T10:00:00Z"));
        assert_eq!(got[0].lines, 2);
    }

    /// #s341: a usage billed in credits that zeroed its counts (QoderWork, 2026-08-30 to
    /// 2026-09-03; see `time_answer`) gives no output count, never a false 0.
    #[test]
    fn an_answer_billed_in_credits_with_zeroed_counts_has_no_output_count() {
        let mut credited = part("msg_01Q", 0, "2026-10-30T10:00:01Z");
        credited["message"]["usage"]["credits"] = 2.5.into();
        let got = answers(&mut MetricsAcc::default(), &[credited]);
        assert_eq!(got[0].output_tokens, None);
    }

    /// A Qoder-family answer as current releases write it: every part at the one time the answer
    /// ended, the usage on its last line only, billed in credits beside the model's real counts.
    /// It is timed from the request before it, with that count.
    #[test]
    fn a_qoder_family_answer_billed_in_credits_keeps_its_real_count() {
        let qoder = |kind: &str, usage: Option<Value>| {
            let mut v = serde_json::json!({"type": "assistant",
                "timestamp": "2026-10-30T10:00:13.200Z", "message": {
                "role": "assistant", "id": "resp_01q", "model": "ultimate",
                "content": [{"type": kind}]}});
            if let Some(u) = usage {
                v["message"]["usage"] = u;
            }
            v
        };
        let usage = serde_json::json!({"input_tokens": 54_000, "output_tokens": 650,
            "credits": 20.9, "original_credits": 20.9, "billable": true});
        let got = answers(
            &mut MetricsAcc::default(),
            &[
                user("2026-10-30T10:00:00.000Z"),
                qoder("thinking", None),
                qoder("text", None),
                qoder("tool_use", Some(usage)),
            ],
        );
        assert_eq!(got.len(), 1);
        let a = &got[0];
        assert_eq!(
            a.output_tokens,
            Some(650),
            "the real count beside the credits"
        );
        assert_eq!(a.sent, secs("2026-10-30T10:00:00.000Z"));
        assert_eq!(
            (a.first, a.last),
            (a.last, secs("2026-10-30T10:00:13.200Z"))
        );
        assert_eq!(a.lines, 3);
    }

    #[test]
    fn an_unbilled_qoder_answer_keeps_tokens_without_charging_credits() {
        let mut credited = part("resp_01Q", 450, "2026-10-30T10:00:05Z");
        credited["message"]["usage"]["credits"] = 2.5.into();
        credited["message"]["usage"]["billable"] = false.into();
        let mut acc = MetricsAcc::default();
        let got = answers(&mut acc, &[user("2026-10-30T10:00:00Z"), credited]);
        assert_eq!(got[0].output_tokens, Some(450));
        assert_eq!(got[0].sent, secs("2026-10-30T10:00:00Z"));
        assert!(!acc.finish().extra.contains_key("credits_micro"));
    }

    /// #s341: a fold resumed mid-answer from its state hands out exactly what a whole-file fold
    /// does, and the timing is in the state.
    #[test]
    fn a_resume_mid_answer_times_it_as_a_whole_file_fold() {
        let lines = [
            user("2026-10-30T10:00:00.100Z"),
            part("msg_01A", 30, "2026-10-30T10:00:01.200Z"),
            part("msg_01A", 300, "2026-10-30T10:00:04.700Z"),
            user("2026-10-30T10:00:05.000Z"),
            part("msg_01B", 70, "2026-10-30T10:00:06.300Z"),
        ];
        let whole = answers(&mut MetricsAcc::default(), &lines);
        for cut in 1..lines.len() {
            let mut before = MetricsAcc::default();
            let mut got = answers(&mut before, &lines[..cut]);
            got.retain(|a| a.id != before.open_answer().map(|o| o.id).unwrap_or_default());
            let parked = serde_json::to_string(&before.state()).unwrap();
            let mut after = MetricsAcc::default();
            after.restore(&serde_json::from_str(&parked).unwrap());
            got.extend(answers(&mut after, &lines[cut..]));
            assert_eq!(got, whole, "resumed after line {cut}");
        }
    }

    /// #s341: a cursor parked before the clock existed cannot tell when the next answer began
    /// (it may have begun before the cursor): that answer's `sent` and `first` are `None`, and
    /// the answers after it are timed whole.
    #[test]
    fn a_cursor_from_before_the_clock_leaves_the_next_answer_s_start_unknown() {
        let mut acc = MetricsAcc::default();
        let mut parked = acc.state();
        parked.as_object_mut().unwrap().remove("answers");
        acc.restore(&parked);
        let got = answers(
            &mut acc,
            &[
                part("msg_01A", 30, "2026-10-30T10:00:01Z"),
                user("2026-10-30T10:00:02Z"),
                part("msg_01B", 30, "2026-10-30T10:00:03Z"),
            ],
        );
        assert_eq!((got[0].sent, got[0].first), (None, None));
        assert_eq!(got[0].last, secs("2026-10-30T10:00:01Z"));
        assert_eq!(got[1].sent, secs("2026-10-30T10:00:02Z"));
        assert_eq!(got[1].first, secs("2026-10-30T10:00:03Z"));
    }

    /// A fresh accumulator over these lines. The twin of `runtime_tests::fold`, which this
    /// module cannot see.
    fn fold(lines: &[&str]) -> MetricsAcc {
        let mut acc = MetricsAcc::recording(&["effort", "permission", "client"]);
        for l in lines {
            acc.push(&serde_json::from_str::<Value>(l).unwrap());
        }
        acc
    }

    /// An answer naming `model`, carrying `usage` verbatim when given (#s869). `None` is the
    /// `absent` shape: no usage key at all, which is what a native Qoder or Qwenwork answer is.
    fn answer_with(model: &str, usage: Option<&str>) -> String {
        let u = usage
            .map(|u| format!(r#","usage":{u}"#))
            .unwrap_or_default();
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","id":"msg_x",
               "model":"{model}"{u}}},"timestamp":"2026-12-06T10:00:00Z"}}"#
        )
    }

    /// The five usage shapes, each row the control for the others (#s869). A filter that
    /// silently matched nothing would read exactly like one that found nothing wrong, so the
    /// table holds both verdicts: `counts` and `zeros` must NOT fire, the other three must.
    #[test]
    fn each_usage_shape_decides_whether_a_session_reported_anything() {
        let cases: &[(&str, Option<&str>, bool)] = &[
            // absent: no usage key. Claude 41,123 (all naming no model), every native answer.
            ("absent", None, true),
            // counts: at least one count above zero. Claude 183,296, native 0.
            (
                "counts",
                Some(r#"{"input_tokens":5,"output_tokens":2}"#),
                false,
            ),
            // zeros: counts present and every one zero. Claude 101 — API errors and synthetic
            // records, never money. A reported zero STAYS PRICED, which is Hong's sentence.
            (
                "zeros",
                Some(r#"{"input_tokens":0,"output_tokens":0}"#),
                false,
            ),
            // empty: a usage object carrying nothing. Zero occurrences in any store.
            ("empty", Some("{}"), true),
            // no_counts: non-empty, no key the cost reads. Zero occurrences in any store.
            ("no_counts", Some(r#"{"service_tier":"standard"}"#), true),
            // A count the cost cannot read is nothing reported: it reads with `as_u64`.
            ("null count", Some(r#"{"input_tokens":null}"#), true),
            // credits and a stated cost are sites the cost reads, at zero as well — the
            // `billable && c > 0.0` guards must not decide this.
            ("credits at zero", Some(r#"{"credits":0}"#), false),
            (
                "unbillable credits",
                Some(r#"{"credits":7,"billable":false}"#),
                false,
            ),
            ("stated cost at zero", Some(r#"{"cost_usd":0}"#), false),
        ];
        for (name, usage, want_unpriced) in cases {
            let m = fold(&[&answer_with("claude-opus-5-5", *usage)]).finish();
            assert_eq!(
                m.cost_partial, *want_unpriced,
                "{name}: cost_partial should be {want_unpriced}"
            );
            if *want_unpriced {
                // Nothing was reported, so no figure can exist (INV-2).
                assert_eq!(m.cost_usd, None, "{name}: a figure out of nothing");
            }
        }
    }

    /// The rule's population, both ways (#s869). What it costs to be wrong here is a session
    /// that reads unpriced when its cost is simply zero, so each clause has its own row.
    #[test]
    fn only_a_session_that_answered_reads_unpriced_for_reporting_nothing() {
        // Fires: an answer naming a real model that reported nothing.
        assert!(
            fold(&[&answer_with("claude-opus-5-5", None)])
                .finish()
                .cost_partial
        );
        // The router name native clients write is a model named (Qwenwork's `mode-` hash, and
        // Qoder's "auto"): these are the sessions the rule is for.
        assert!(fold(&[&answer_with("auto", None)]).finish().cost_partial);
        // Does NOT fire: an answer naming no model is not a priced answer. Every one of this
        // box's 41,123 usage-less Claude answers is this shape, which is why 0 of 400 Claude
        // sessions fire.
        assert!(
            !fold(&[
                r#"{"type":"assistant","message":{"role":"assistant","id":"msg_x"},
               "timestamp":"2026-12-06T10:00:00Z"}"#
            ])
            .finish()
            .cost_partial
        );
        // Nor the client's own API-error placeholder, which is not an answer.
        assert!(
            !fold(&[&answer_with("<synthetic>", None)])
                .finish()
                .cost_partial
        );
        // Nor an empty name.
        assert!(!fold(&[&answer_with("", None)]).finish().cost_partial);
        // Nor a session with no answer at all.
        assert!(
            !fold(
                &[r#"{"type":"user","message":{"role":"user","content":"hi"},
               "timestamp":"2026-12-06T10:00:00Z"}"#]
            )
            .finish()
            .cost_partial
        );
    }

    /// A copied reply (#s683) is the answer of the session whose request produced it, so a
    /// session holding only copies has answered nothing itself (#s869). A fork or a moved
    /// session opens exactly this way, and the byte gate would not hold it.
    #[test]
    fn a_session_whose_only_answers_are_copies_has_not_answered() {
        // A copy is told apart by its OWN id differing from the session whose request produced
        // the reply, so both keys are needed and they must differ.
        let copied = r#"{"type":"assistant","sessionId":"22222222-2222-4222-8222-222222222222",
               "requestSessionId":"11111111-1111-4111-8111-111111111111",
               "message":{"role":"assistant","id":"msg_x","model":"claude-opus-5-5"},
               "timestamp":"2026-12-06T10:00:00Z"}"#;
        assert!(!fold(&[copied]).finish().cost_partial);
        // Its own answer, reporting nothing, still fires — the copy neither arms nor disarms it.
        assert!(
            fold(&[copied, &answer_with("claude-opus-5-5", None)])
                .finish()
                .cost_partial
        );
    }

    /// One answer that reported counts covers the whole session, wherever it sits (#s869): the
    /// rule asks whether NOT ONE answer gave the cost anything, not whether the last did.
    #[test]
    fn one_reporting_answer_keeps_a_session_priced() {
        let silent = answer_with("claude-opus-5-5", None);
        let reported = answer_with(
            "claude-opus-5-5",
            Some(r#"{"input_tokens":5,"output_tokens":2}"#),
        );
        for order in [[&silent, &reported], [&reported, &silent]] {
            let m = fold(&[order[0], order[1]]).finish();
            assert!(!m.cost_partial, "a reporting answer must keep it priced");
            assert!(m.cost_usd.is_some(), "and keep its figure");
        }
    }

    /// A resumed fold must answer exactly as a cold one does (#s869): the two facts the rule
    /// reads ride in the cursor, so a resume at EVERY line agrees with reading the lot.
    #[test]
    fn a_resumed_fold_reads_the_same_verdict_as_a_cold_one() {
        let silent = answer_with("claude-opus-5-5", None);
        let reported = answer_with(
            "claude-opus-5-5",
            Some(r#"{"input_tokens":5,"output_tokens":2}"#),
        );
        let user = r#"{"type":"user","message":{"role":"user","content":"hi"},
               "timestamp":"2026-12-06T10:00:00Z"}"#
            .to_string();
        // The review's shapes (#s869): an advisor iteration alone, a `<synthetic>` zero, and a
        // nameless record credited to the model before it.
        let advisor = answer_with(
            "claude-opus-5-5",
            Some(
                r#"{"iterations":[{"type":"advisor_message","model":"claude-opus-5-5",
                    "input_tokens":10,"output_tokens":5}]}"#,
            ),
        );
        let synthetic_zero = answer_with(
            "<synthetic>",
            Some(r#"{"input_tokens":0,"output_tokens":0}"#),
        );
        let nameless = r#"{"type":"assistant","message":{"role":"assistant","id":"msg_y",
               "usage":{"input_tokens":5,"output_tokens":2}},"timestamp":"2026-12-06T10:00:01Z"}"#
            .to_string();
        for lines in [
            vec![&silent],
            vec![&user, &silent],
            vec![&silent, &silent],
            vec![&reported, &silent],
            vec![&silent, &reported],
            vec![&silent, &advisor, &advisor],
            vec![&synthetic_zero, &silent],
            vec![&silent, &nameless],
        ] {
            let refs: Vec<&str> = lines.iter().map(|l| l.as_str()).collect();
            let cold = fold(&refs).finish().cost_partial;
            for split in 0..=refs.len() {
                let mut before = MetricsAcc::recording(&["effort", "permission", "client"]);
                for l in &refs[..split] {
                    before.push(&serde_json::from_str::<Value>(l).unwrap());
                }
                let parked = before.state();
                let mut after = MetricsAcc::recording(&["effort", "permission", "client"]);
                after.restore(&parked);
                for l in &refs[split..] {
                    after.push(&serde_json::from_str::<Value>(l).unwrap());
                }
                assert_eq!(
                    after.finish().cost_partial,
                    cold,
                    "a resume at line {split} of {refs:?} disagreed with the cold fold"
                );
            }
        }
    }

    /// A cursor from before the rule keeps today's output rather than guessing (#s869). It
    /// cannot say whether the prefix answered or reported, so it falls back to the one pair
    /// that cannot fire.
    #[test]
    fn a_cursor_from_before_the_rule_does_not_fire_it() {
        let mut acc = MetricsAcc::recording(&["effort", "permission", "client"]);
        let mut parked = acc.state();
        parked
            .as_object_mut()
            .unwrap()
            .remove("saw_model_answer")
            .expect("the key the fallback is about");
        parked.as_object_mut().unwrap().remove("saw_readable_usage");
        acc.restore(&parked);
        // Even an answer that reports nothing after the resume leaves it priced, because the
        // prefix may have reported and the cursor cannot say.
        acc.push(&serde_json::from_str::<Value>(&answer_with("claude-opus-5-5", None)).unwrap());
        assert!(!acc.finish().cost_partial);
    }

    /// An answer with its own call id, so two in a row are two calls (#s1099).
    fn call(id: &str, model: &str, usage: &str) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","id":"{id}",
               "model":"{model}","usage":{usage}}},"timestamp":"2026-12-06T10:00:00Z"}}"#
        )
    }

    /// A compaction carrying `usage` as its `compactUsage`, as Qoder CLI writes it (#s1099).
    fn compaction_with(uuid: &str, usage: &str) -> String {
        format!(
            r#"{{"type":"system","subtype":"compact_boundary","uuid":"{uuid}",
               "timestamp":"2026-12-06T10:05:00Z",
               "compactMetadata":{{"trigger":"auto","preTokens":1000,"postTokens":100}},
               "compactUsage":{usage}}}"#
        )
    }

    /// Tokens a call priced in its own credits leave no lower bound where those credits are the
    /// figure (#s1099, Hong's choice on #s1098). The rows that flip are the change; the rows that
    /// keep `≥` are what the change must not touch: a block without credits, a priced model or an
    /// advisor outside the credits, a session with no credits figure, and Claude.
    #[test]
    fn tokens_a_call_priced_in_its_own_credits_leave_no_lower_bound() {
        let credited = r#"{"input_tokens":100,"output_tokens":10,"credits":1.0}"#;
        let bare = r#"{"input_tokens":100,"output_tokens":10}"#;
        let compacted = r#"{"input_tokens":1000,"output_tokens":50,"credits":2.0,"billable":true}"#;
        let compacted_bare = r#"{"input_tokens":1000,"output_tokens":50}"#;
        let failed = r#"{"input_tokens":1000,"output_tokens":50,"credits":7.0,"billable":false}"#;
        let cases: Vec<(&str, Vec<String>, bool, Option<f64>)> = vec![
            // f086ce17's shape: Qoder's alias, every call carrying credits.
            (
                "every call credited",
                vec![
                    call("a1", "qmodel_latest", credited),
                    compaction_with("c1", compacted),
                ],
                false,
                Some(0.03),
            ),
            // QoderWork's tier names take the same path.
            (
                "a QoderWork tier",
                vec![call("a1", "ultimate", credited)],
                false,
                Some(0.01),
            ),
            // A failed compaction is billed nothing, and its credits say so.
            (
                "an unbillable compaction beside a billed answer",
                vec![
                    call("a1", "qmodel_latest", credited),
                    compaction_with("c1", failed),
                ],
                false,
                Some(0.01),
            ),
            // The figure is the credits alone (INV-3), so a priced model's tokens without credits
            // are not in it: the mark stays (#s1099 review).
            (
                "a priced model without credits",
                vec![
                    call("a1", "claude-opus-5-5", bare),
                    call("a2", "qmodel_latest", credited),
                ],
                true,
                Some(0.01),
            ),
            // An advisor entry inside a credited call is a request of its own, which those
            // credits did not price.
            (
                "an advisor inside a credited call",
                vec![call(
                    "a1",
                    "qmodel_latest",
                    r#"{"input_tokens":100,"output_tokens":10,"credits":1.0,
                        "iterations":[{"type":"advisor_message","model":"claude-opus-5-5",
                        "input_tokens":10,"output_tokens":5}]}"#,
                )],
                true,
                Some(0.01),
            ),
            (
                "a compaction without credits",
                vec![
                    call("a1", "qmodel_latest", credited),
                    compaction_with("c1", compacted_bare),
                ],
                true,
                Some(0.01),
            ),
            (
                "an answer without credits",
                vec![
                    call("a1", "qmodel_latest", bare),
                    compaction_with("c1", compacted),
                ],
                true,
                Some(0.02),
            ),
            // No credits figure: nothing stands for the tokens, so the mark is what it was.
            (
                "only zero credits",
                vec![call(
                    "a1",
                    "qmodel_latest",
                    r#"{"input_tokens":100,"output_tokens":10,"credits":0}"#,
                )],
                true,
                None,
            ),
            (
                "only unbillable credits",
                vec![call(
                    "a1",
                    "qmodel_latest",
                    r#"{"input_tokens":100,"output_tokens":10,"credits":7.0,"billable":false}"#,
                )],
                true,
                None,
            ),
            (
                "Claude on a model no catalog prices",
                vec![call("a1", "claude-unknown-9", bare)],
                true,
                None,
            ),
        ];
        for (name, lines, want_partial, want_cost) in cases {
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let m = fold(&refs).finish();
            assert_eq!(m.cost_partial, want_partial, "{name}: cost_partial");
            match want_cost {
                Some(want) => {
                    let got = m.cost_usd.unwrap_or_else(|| panic!("{name}: no figure"));
                    assert!((got - want).abs() < 1e-9, "{name}: {got} for {want}");
                }
                None => assert_eq!(m.cost_usd, None, "{name}: a figure"),
            }
        }
    }

    /// A resume reads the same mark as a cold fold wherever it parks between a credited block and
    /// one without credits (#s1099), and a cursor parked before the rule keeps the mark rather
    /// than guessing which of its tokens came with credits.
    #[test]
    fn a_resumed_fold_keeps_which_tokens_came_with_credits() {
        let credited = call(
            "a1",
            "qmodel_latest",
            r#"{"input_tokens":100,"output_tokens":10,"credits":1.0}"#,
        );
        let bare = call(
            "a2",
            "qmodel_latest",
            r#"{"input_tokens":100,"output_tokens":10}"#,
        );
        let compacted = compaction_with(
            "c1",
            r#"{"input_tokens":1000,"output_tokens":50,"credits":2.0}"#,
        );
        let compacted_bare = compaction_with("c2", r#"{"input_tokens":1000,"output_tokens":50}"#);
        for lines in [
            vec![&credited, &compacted],
            vec![&credited, &compacted, &compacted_bare],
            vec![&bare, &credited, &compacted],
            vec![&credited, &bare],
        ] {
            let refs: Vec<&str> = lines.iter().map(|l| l.as_str()).collect();
            let cold = fold(&refs).finish().cost_partial;
            for split in 0..=refs.len() {
                let parked = fold(&refs[..split]).state();
                let mut after = MetricsAcc::recording(&["effort", "permission", "client"]);
                after.restore(&parked);
                for l in &refs[split..] {
                    after.push(&serde_json::from_str::<Value>(l).unwrap());
                }
                assert_eq!(
                    after.finish().cost_partial,
                    cold,
                    "a resume at line {split} of {refs:?} disagreed with the cold fold"
                );
            }
        }
        assert!(!fold(&[&credited, &compacted]).finish().cost_partial);
        let mut parked = fold(&[&credited]).state();
        parked
            .as_object_mut()
            .unwrap()
            .remove("uncredited_tokens")
            .expect("the key the fallback is about");
        let mut old = MetricsAcc::recording(&["effort", "permission", "client"]);
        old.restore(&parked);
        old.push(&serde_json::from_str::<Value>(&compacted).unwrap());
        assert!(
            old.finish().cost_partial,
            "a cursor that cannot say keeps the mark"
        );
    }

    /// A compaction carrying `compactUsage`, after the answers before it (#s869).
    fn compaction(usage: &str) -> String {
        format!(
            r#"{{"type":"system","subtype":"compact_boundary","uuid":"c1",
               "compactUsage":{usage},"timestamp":"2026-12-06T10:00:01Z"}}"#
        )
    }

    /// An advisor call is usage the cost prices (#s361), so it is usage reported (#s869 review):
    /// a usage object whose only counts sit in a `usage.iterations` `advisor_message` entry gives
    /// the cost a figure, and the session must read priced, not unpriced with a figure beside it.
    /// Before reported usage was what the fold credits, this answer tripped `finish`'s
    /// `debug_assert` and, in a release build, marked a priced session unpriced.
    #[test]
    fn reported_usage_includes_an_advisor_iteration_alone() {
        let usage = r#"{"iterations":[{"type":"message"},
            {"type":"advisor_message","model":"claude-opus-5-5","input_tokens":10,"output_tokens":5}]}"#;
        let m = fold(&[&answer_with("claude-opus-5-5", Some(usage))]).finish();
        assert!(m.cost_usd.is_some(), "the advisor's tokens are priced");
        assert!(!m.cost_partial, "and a priced session is not unpriced");
        // At zero too: the entry's keys are present, which is what reported means.
        let zeros = r#"{"iterations":[{"type":"advisor_message","model":"claude-opus-5-5",
            "input_tokens":0,"output_tokens":0}]}"#;
        assert!(
            !fold(&[&answer_with("claude-opus-5-5", Some(zeros))])
                .finish()
                .cost_partial
        );
        // An entry naming no model is passed over by the cost, so it reports nothing.
        let nameless = r#"{"iterations":[{"type":"advisor_message","input_tokens":10}]}"#;
        let m = fold(&[&answer_with("claude-opus-5-5", Some(nameless))]).finish();
        assert!(m.cost_partial && m.cost_usd.is_none());
    }

    /// `<synthetic>` and an empty name are no model (#s869 review): no price table names them, so
    /// counts credited under them can never give a figure, and they are not usage reported. A
    /// native session whose only usage-bearing record is the client's `<synthetic>` API error,
    /// with zero counts, beside a silent answer naming a model, is unpriced, as it would be
    /// without the error record. A nameless record that resolves to a real model's bucket IS
    /// reported, since its counts are priced there.
    #[test]
    fn reported_usage_is_counts_credited_to_a_real_model() {
        let silent = answer_with("claude-opus-5-5", None);
        let zeros = Some(r#"{"input_tokens":0,"output_tokens":0}"#);
        let counts = Some(r#"{"input_tokens":5,"output_tokens":2}"#);
        let synthetic_zero = answer_with("<synthetic>", zeros);
        for lines in [[&synthetic_zero, &silent], [&silent, &synthetic_zero]] {
            let m = fold(&[lines[0], lines[1]]).finish();
            assert!(m.cost_partial, "a <synthetic> zero reports nothing");
            assert_eq!(m.cost_usd, None);
        }
        // Counts under either non-name give no figure, whatever their size, which is what makes
        // leaving them out of "reported" safe for `finish`'s invariant.
        for name in ["<synthetic>", ""] {
            let m = fold(&[&silent, &answer_with(name, counts)]).finish();
            assert_eq!(m.cost_usd, None, "{name:?} is priced by no table");
            assert!(m.cost_partial, "{name:?}");
        }
        // A record naming no model after a real answer is credited to that answer's model.
        let nameless = r#"{"type":"assistant","message":{"role":"assistant","id":"msg_y",
               "usage":{"input_tokens":5,"output_tokens":2}},"timestamp":"2026-12-06T10:00:01Z"}"#;
        let m = fold(&[&silent, nameless]).finish();
        assert!(m.cost_usd.is_some() && !m.cost_partial);
        // Credits on a `<synthetic>` record are money whatever the model: reported.
        let credited = answer_with("<synthetic>", Some(r#"{"credits":0}"#));
        assert!(!fold(&[&silent, &credited]).finish().cost_partial);
    }

    /// A compaction's `compactUsage` is reported where the fold reads it (#s869): its counts,
    /// even at zero, once a real model is there to take them, and its `credits`. A `cost_usd`
    /// there is read by no one, so it reports nothing.
    #[test]
    fn reported_usage_in_a_compaction_is_what_the_fold_reads_there() {
        let silent = answer_with("claude-opus-5-5", None);
        let cases: &[(&str, &str, bool)] = &[
            ("counts", r#"{"input_tokens":5,"output_tokens":2}"#, false),
            ("zeros", r#"{"input_tokens":0,"output_tokens":0}"#, false),
            ("credits", r#"{"credits":0,"billable":false}"#, false),
            ("empty", "{}", true),
            ("stated cost", r#"{"cost_usd":1.5}"#, true),
        ];
        for (name, usage, want_unpriced) in cases {
            let m = fold(&[&silent, &compaction(usage)]).finish();
            assert_eq!(m.cost_partial, *want_unpriced, "{name}");
        }
        // With no real model before it (only a `<synthetic>` one), the counts land nowhere.
        let synthetic = answer_with("<synthetic>", None);
        let counts = compaction(r#"{"input_tokens":5,"output_tokens":2}"#);
        let m = fold(&[&synthetic, &counts, &silent]).finish();
        assert!(m.cost_partial && m.cost_usd.is_none());
    }
}

/// #s883: an answer whose usage reports `inference_geo` "us" keeps its tokens apart, in
/// `TokenCounts::us_inference`, and the catalog's data-residency rule prices them at 1.1x on the
/// models it lists (the engine's `residency_tests` hold the arithmetic). Synthetic lines in the
/// shape Claude Code 2.1.337 writes, the region the only thing changed.
#[cfg(test)]
mod residency_tests {
    use super::*;

    const MILLION: u64 = 1_000_000;

    /// One line of an answer: a million of every class (a 5-minute and a 1-hour write each),
    /// `output` its output, and `geo` its `inference_geo` (left out where `None`).
    fn answer(id: &str, model: &str, geo: Option<&str>, output: u64) -> Value {
        let mut usage = serde_json::json!({
            "input_tokens": MILLION, "output_tokens": output,
            "cache_creation_input_tokens": 2 * MILLION, "cache_read_input_tokens": MILLION,
            "cache_creation": {"ephemeral_1h_input_tokens": MILLION,
                "ephemeral_5m_input_tokens": MILLION},
            "service_tier": "standard", "speed": "standard"});
        if let Some(geo) = geo {
            usage[USAGE_INFERENCE_GEO] = geo.into();
        }
        serde_json::json!({"type": "assistant", "requestId": format!("req_{id}"),
            "message": {"role": "assistant", "id": id, "model": model, "usage": usage},
            "timestamp": "2026-12-06T10:00:00Z"})
    }

    fn fold(lines: &[Value]) -> Metrics {
        let mut acc = MetricsAcc::default();
        for line in lines {
            acc.push(line);
        }
        acc.finish()
    }

    fn close(got: f64, want: f64) -> bool {
        (got - want).abs() < 1e-9
    }

    /// Opus 5.5 at the page's rates, a million each: $4 input, $5 a 5-minute write, $8 a 1-hour
    /// write, $0.20 a cache read and $20 output, $37.20 an answer; US-only, 1.1x of it, $40.92.
    #[test]
    fn a_us_only_answer_pays_eleven_tenths_and_a_global_one_does_not() {
        let m = fold(&[
            answer("msg_us", "claude-opus-5-5", Some("us"), MILLION),
            answer("msg_global", "claude-opus-5-5", Some("global"), MILLION),
        ]);
        let opus = m.per_model["claude-opus-5-5"];
        let one = TokenCounts {
            input: MILLION,
            cache_creation: 2 * MILLION,
            cache_creation_1h: MILLION,
            cache_read: MILLION,
            output: MILLION,
            ..Default::default()
        };
        assert_eq!(
            opus.us_inference,
            UsInference::from(one),
            "the US-only answer alone"
        );
        assert_eq!((opus.input, opus.output), (2 * MILLION, 2 * MILLION));
        let got = m.cost_usd.unwrap();
        assert!(close(got, 37.2 + 40.92), "{got}");
        assert!(!m.cost_partial);

        let global = fold(&[
            answer("msg_a", "claude-opus-5-5", Some("global"), MILLION),
            answer("msg_b", "claude-opus-5-5", Some("global"), MILLION),
        ]);
        assert!(close(global.cost_usd.unwrap(), 2.0 * 37.2));
        assert!(global.per_model["claude-opus-5-5"].us_inference.is_empty());
    }

    /// #s951: the empty word (the Qoder CLI 1.1.102's on every usage object) names no region, so
    /// an answer carrying it pays no surcharge: priced as a global one, nothing kept apart.
    #[test]
    fn an_empty_inference_geo_pays_no_surcharge() {
        let empty = fold(&[answer("msg_e", "claude-opus-5-5", Some(""), MILLION)]);
        let global = fold(&[answer("msg_g", "claude-opus-5-5", Some("global"), MILLION)]);
        assert!(close(empty.cost_usd.unwrap(), 37.2), "{:?}", empty.cost_usd);
        assert!(close(empty.cost_usd.unwrap(), global.cost_usd.unwrap()));
        assert!(empty.per_model["claude-opus-5-5"].us_inference.is_empty());
    }

    /// #s885: a compaction is a call of its own, US-only only where its own usage says so
    /// (#s883). Its tokens join the last real model's bucket, and with `inference_geo` "us" that
    /// bucket's `us_inference` too: a million input and a million output on Opus 5.5 are $24,
    /// $26.40 US-only, while the global answer before it stays $37.20 either way.
    #[test]
    fn a_us_only_compaction_pays_eleven_tenths_and_a_global_one_does_not() {
        let compaction = |geo: &str| {
            let mut line = serde_json::json!({"type": "system", "subtype": "compact_boundary",
                "timestamp": "2026-12-06T10:05:00Z",
                "compactMetadata": {"trigger": "auto", "preTokens": 2 * MILLION,
                    "postTokens": 5_000},
                "compactUsage": {"input_tokens": MILLION, "output_tokens": MILLION,
                    "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}});
            line["compactUsage"][USAGE_INFERENCE_GEO] = geo.into();
            line
        };
        let before = || answer("msg_g", "claude-opus-5-5", Some("global"), MILLION);

        let us = fold(&[before(), compaction("us")]);
        let opus = us.per_model["claude-opus-5-5"];
        assert_eq!(
            (opus.input, opus.output),
            (2 * MILLION, 2 * MILLION),
            "the compaction lands on the last real model"
        );
        assert_eq!(
            opus.us_inference,
            UsInference::from(TokenCounts {
                input: MILLION,
                output: MILLION,
                ..Default::default()
            }),
            "the US-only compaction alone"
        );
        let got = us.cost_usd.unwrap();
        assert!(close(got, 37.2 + 1.1 * 24.0), "{got}");

        let global = fold(&[before(), compaction("global")]);
        assert!(global.per_model["claude-opus-5-5"].us_inference.is_empty());
        let got = global.cost_usd.unwrap();
        assert!(close(got, 37.2 + 24.0), "{got}");

        // A US-only answer before a global compaction: the subset is the answer's alone, so the
        // compaction reads its own usage, never the call before it.
        let us_answer = || answer("msg_u", "claude-opus-5-5", Some("us"), MILLION);
        let after_us = fold(&[us_answer(), compaction("global")]);
        assert_eq!(
            after_us.per_model["claude-opus-5-5"].us_inference,
            fold(&[us_answer()]).per_model["claude-opus-5-5"].us_inference,
            "the US-only answer alone"
        );
        let got = after_us.cost_usd.unwrap();
        assert!(close(got, 40.92 + 24.0), "{got}");
    }

    /// Only the word `us` is US-only: `global` (the default), `not_available` (older clients), a
    /// null, no key and a region the page does not price are all the standard rates.
    #[test]
    fn only_us_is_us_only() {
        for geo in [
            Some("global"),
            Some("not_available"),
            None,
            Some("eu"),
            Some("US"),
        ] {
            let m = fold(&[answer("msg_01", "claude-opus-5-5", geo, MILLION)]);
            assert!(
                m.per_model["claude-opus-5-5"].us_inference.is_empty(),
                "{geo:?}"
            );
            assert!(close(m.cost_usd.unwrap(), 37.2), "{geo:?}");
        }
        let mut null = answer("msg_01", "claude-opus-5-5", None, MILLION);
        null["message"]["usage"][USAGE_INFERENCE_GEO] = Value::Null;
        assert!(close(fold(&[null]).cost_usd.unwrap(), 37.2));
    }

    /// The page's earlier models refuse the parameter and bill standard, so a US-only answer on one
    /// keeps its tokens apart and pays nothing more: Opus 4.5 is $5 / $6.25 / $10 / $0.50 / $25.
    #[test]
    fn a_us_only_answer_on_a_model_before_4_6_is_priced_as_before() {
        let m = fold(&[answer("msg_01", "claude-opus-4-5", Some("us"), MILLION)]);
        assert!(!m.per_model["claude-opus-4-5"].us_inference.is_empty());
        let got = m.cost_usd.unwrap();
        assert!(close(got, 5.0 + 6.25 + 10.0 + 0.5 + 25.0), "{got}");
    }

    /// One call written as several lines carries its usage on each: the subset takes the growth,
    /// as the counts do, and a resume inside the call keeps it.
    #[test]
    fn a_call_s_repeat_lines_and_a_resume_count_its_us_only_tokens_once() {
        let lines = [
            answer("msg_01", "claude-sonnet-4-6", Some("us"), 10),
            answer("msg_01", "claude-sonnet-4-6", Some("us"), 10),
            answer("msg_01", "claude-sonnet-4-6", Some("us"), 400),
            answer("msg_02", "claude-sonnet-4-6", Some("global"), 7),
        ];
        let whole = fold(&lines);
        let sonnet = whole.per_model["claude-sonnet-4-6"];
        assert_eq!(sonnet.us_inference.output, 400);
        assert_eq!(sonnet.us_inference.input, MILLION);
        assert_eq!(sonnet.output, 407);
        for parked_after in 1..lines.len() {
            let mut acc = MetricsAcc::default();
            for line in &lines[..parked_after] {
                acc.push(line);
            }
            let mut after = MetricsAcc::default();
            after.restore(&acc.state());
            for line in &lines[parked_after..] {
                after.push(line);
            }
            let m = after.finish();
            assert_eq!(m.per_model, whole.per_model, "parked at {parked_after}");
            assert_eq!(m.cost_usd, whole.cost_usd, "parked at {parked_after}");
        }
        // Sonnet 4.6: $3 / $3.75 / $6 / $0.30 / $15; the US-only call's 400 output and its
        // million of the rest at 1.1x, the global call's 7 output and its million at 1x.
        let rest = 3.0 + 3.75 + 6.0 + 0.3;
        let want = 1.1 * (rest + 400.0 * 15.0 / 1e6) + rest + 7.0 * 15.0 / 1e6;
        assert!(close(whole.cost_usd.unwrap(), want), "{:?}", whole.cost_usd);
    }

    /// Haiku 5.5 over 100,000 prompt tokens pays 5x, and US-only 1.1x of that (the page names it):
    /// a call whose prompt crosses the line on a repeat moves its earlier credit into the long
    /// part of the subset as well as the counts'.
    #[test]
    fn a_haiku_5_5_call_over_the_line_carries_its_us_only_tokens_into_the_long_part() {
        let haiku = |input: u64, geo: &str| {
            serde_json::json!({"type": "assistant", "requestId": "req_h",
                "message": {"role": "assistant", "id": "msg_h", "model": "claude-haiku-5-5",
                    "usage": {"input_tokens": input, "output_tokens": 0,
                        "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0,
                        "inference_geo": geo}},
                "timestamp": "2026-12-06T10:00:00Z"})
        };
        let m = fold(&[haiku(60_000, "us"), haiku(120_000, "us")]);
        let h = m.per_model["claude-haiku-5-5"];
        assert_eq!(h.long_prompt.input, 120_000);
        assert_eq!(h.us_inference.input, 120_000);
        assert_eq!(h.us_inference.long_prompt.input, 120_000);
        // 120,000 at $0.50 a million (5x $0.10), and 1.1x of it.
        let got = m.cost_usd.unwrap();
        assert!(close(got, 0.066), "{got}");
    }

    /// An advisor's entry names no region (none measured carries one), so it is US-only where the
    /// call around it is: the page bills the factor on every token of a request that names `us`.
    #[test]
    fn an_advisor_inside_a_us_only_call_is_us_only_too() {
        let advised = |geo: &str| {
            serde_json::json!({"type": "assistant", "requestId": "req_a",
                "message": {"role": "assistant", "id": "msg_a", "model": "claude-opus-5-5",
                    "usage": {"input_tokens": 0, "output_tokens": 0,
                        "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0,
                        "inference_geo": geo, "iterations": [
                        {"type": "message", "input_tokens": 0, "output_tokens": 0},
                        {"type": "advisor_message", "model": "claude-fable-5-2",
                         "input_tokens": MILLION, "output_tokens": MILLION}]}},
                "timestamp": "2026-12-06T10:00:00Z"})
        };
        // Fable 5.2: $8 in and $40 out a million.
        let us = fold(&[advised("us")]);
        assert_eq!(
            us.per_model["claude-fable-5-2"].us_inference.output,
            MILLION
        );
        assert!(close(us.cost_usd.unwrap(), 1.1 * 48.0), "{:?}", us.cost_usd);
        let global = fold(&[advised("global")]);
        assert!(
            close(global.cost_usd.unwrap(), 48.0),
            "{:?}",
            global.cost_usd
        );
    }
}

/// #s1047: a Qoder CLI answer that writes its context share (`context_usage_ratio`, client 1.1.102
/// on) reports `input_tokens` as the whole prompt, the cached part inside it, as Codex's
/// `input_tokens` holds `cached_input_tokens`. agent-metrics measured it on 675 answers of 4
/// sessions (its #s2248): input never below the cache read, and input over the ratio exactly the
/// 200,000-token window. Synthetic lines in that shape, the counts the only thing that matters.
#[cfg(test)]
mod inclusive_input_tests {
    use super::*;

    /// One Qoder answer: `input` the whole prompt, `read` and `write` the cached parts, and `ratio`
    /// the context share, left out where `None` (every client but the Qoder CLI's).
    fn answer(id: &str, input: u64, read: u64, write: u64, ratio: Option<f64>) -> Value {
        let mut usage = serde_json::json!({
            "input_tokens": input, "output_tokens": 1_000,
            "cache_creation_input_tokens": write, "cache_read_input_tokens": read,
            "inference_geo": "", "credits": 1.5, "original_credits": 1.5, "billable": true});
        if let Some(r) = ratio {
            usage[USAGE_CONTEXT_RATIO] = r.into();
        }
        serde_json::json!({"type": "assistant", "version": "1.1.103",
            "message": {"role": "assistant", "id": id, "model": "ultimate", "usage": usage},
            "timestamp": "2026-12-13T10:00:00Z"})
    }

    fn fold(lines: &[Value]) -> Metrics {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        for line in lines {
            acc.push(line);
        }
        acc.finish()
    }

    fn counts(m: &Metrics) -> (u64, u64, u64, u64) {
        (
            m.input_tokens,
            m.cache_read_tokens,
            m.cache_creation_tokens,
            m.output_tokens,
        )
    }

    /// 150,000 of a 200,000 window in use (0.75): 140,000 read from the cache and 2,000 written
    /// to it, so 8,000 new. Two such answers fold to twice that, the cache counted once.
    #[test]
    fn an_answer_writing_its_context_share_counts_the_cached_part_once() {
        let m = fold(&[
            answer("m1", 150_000, 140_000, 2_000, Some(0.75)),
            answer("m2", 150_000, 140_000, 2_000, Some(0.75)),
        ]);
        assert_eq!(counts(&m), (16_000, 280_000, 4_000, 2_000));
    }

    /// The same counts with no share are Claude-shaped, every part apart (Claude Code, the
    /// QoderWork family's own stores, and the Qwenwork chats mirrored from opencode, whose input
    /// is written beside its cache read): read as before.
    #[test]
    fn an_answer_without_a_context_share_keeps_its_parts_apart() {
        let m = fold(&[answer("m1", 150_000, 140_000, 2_000, None)]);
        assert_eq!(counts(&m), (150_000, 140_000, 2_000, 1_000));
    }

    /// A share beside an input smaller than its cache read cannot be a whole prompt: kept as
    /// written rather than taken below zero. An input that holds the read and not the write has
    /// the read taken out alone. The 1.1.102-hotfix.6 client's zeros stay zeros.
    #[test]
    fn only_what_the_input_holds_comes_out_of_it() {
        let m = fold(&[answer("m1", 5_000, 140_000, 2_000, Some(0.025))]);
        assert_eq!(counts(&m), (5_000, 140_000, 2_000, 1_000));
        let m = fold(&[answer("m1", 140_500, 140_000, 2_000, Some(0.7))]);
        assert_eq!(
            counts(&m),
            (500, 140_000, 2_000, 1_000),
            "an input that holds the read but not the write too"
        );
        let m = fold(&[answer("m1", 0, 0, 0, Some(0.07))]);
        assert_eq!(counts(&m), (0, 0, 0, 1_000));
    }

    /// One call whose usage is written on two lines counts once, its cached part out once.
    #[test]
    fn a_call_on_two_lines_counts_its_cached_part_out_once() {
        let line = answer("m1", 150_000, 140_000, 2_000, Some(0.75));
        let m = fold(&[line.clone(), line]);
        assert_eq!(counts(&m), (8_000, 140_000, 2_000, 1_000));
    }
}

#[cfg(test)]
mod push_credits_tests {
    use super::*;

    #[test]
    fn assistant_turn_with_tokens_reports_push_credits_and_clears_on_next_push() {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_1",
            "timestamp": "2026-12-14T10:00:00Z",
            "message": {
                "id": "msg_1",
                "model": "ultimate",
                "usage": {
                    "input_tokens": 1200,
                    "output_tokens": 300,
                    "credits": 1.25,
                    "billable": true
                }
            }
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 1_250_000)));
        assert!(
            !acc.state().to_string().contains("push_credits"),
            "push_credits is strictly transient and never serialized in state()"
        );

        // Next non-credit user push clears it.
        acc.push(&serde_json::json!({
            "type": "user",
            "timestamp": "2026-12-14T10:00:05Z",
            "message": {"role": "user", "content": "next"}
        }));
        assert_eq!(acc.push_credits(), None);

        // Next credit-bearing push sets it again, and a non-credit assistant push clears it.
        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_2",
            "timestamp": "2026-12-14T10:00:10Z",
            "message": {
                "id": "msg_2",
                "model": "ultimate",
                "usage": {"input_tokens": 500, "output_tokens": 100, "credits": 0.5}
            }
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 500_000)));

        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_3",
            "timestamp": "2026-12-14T10:00:15Z",
            "message": {
                "id": "msg_3",
                "model": "ultimate",
                "usage": {"input_tokens": 500, "output_tokens": 100}
            }
        }));
        assert_eq!(acc.push_credits(), None);
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&1_750_000));
    }

    #[test]
    fn assistant_turn_with_all_zero_or_omitted_tokens_still_reports_push_credits() {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_z1",
            "timestamp": "2026-12-14T10:00:00Z",
            "message": {
                "id": "msg_z1",
                "model": "ultimate",
                "usage": {
                    "input_tokens": 0,
                    "output_tokens": 0,
                    "credits": 2.75,
                    "billable": true
                }
            }
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 2_750_000)));
        assert_eq!(acc.usage_id().as_deref(), Some("msg_z1/req_z1"));

        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_z2",
            "timestamp": "2026-12-14T10:00:10Z",
            "message": {
                "id": "msg_z2",
                "model": "ultimate",
                "usage": {"credits": 0.25}
            }
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 250_000)));

        let m = acc.finish();
        assert_eq!(m.extra.get("credits_micro"), Some(&3_000_000));
        assert_eq!(m.input_tokens + m.output_tokens, 0);
    }

    #[test]
    fn multi_model_session_attributes_each_push_and_sums_to_credits_micro() {
        // Explicit model switch (`auto` -> `ultimate`).
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        let lines = [
            serde_json::json!({
                "type": "assistant",
                "requestId": "r1",
                "message": {"id": "m1", "model": "auto", "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 1.25}}
            }),
            serde_json::json!({
                "type": "assistant",
                "requestId": "r2",
                "message": {"id": "m2", "model": "ultimate", "usage": {"input_tokens": 100, "output_tokens": 20, "credits": 3.5}}
            }),
            serde_json::json!({
                "type": "assistant",
                "requestId": "r3",
                "message": {"id": "m3", "model": "auto", "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 0.75}}
            }),
        ];
        let mut seen = Vec::new();
        for line in &lines {
            acc.push(line);
            if let Some((model, micro)) = acc.push_credits() {
                seen.push((model.to_string(), micro));
            }
        }
        assert_eq!(
            seen,
            vec![
                ("auto".to_string(), 1_250_000),
                ("ultimate".to_string(), 3_500_000),
                ("auto".to_string(), 750_000),
            ]
        );
        let sum: u64 = seen.iter().map(|(_, c)| *c).sum();
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&sum));

        // Router rename via mid-session `runtime-config` (`auto` renamed to `ultimate`).
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        let routed = [
            serde_json::json!({"type": "runtime-config", "sessionId": "s", "model": "auto", "timestamp": 1}),
            serde_json::json!({
                "type": "assistant",
                "requestId": "r1",
                "message": {"id": "m1", "model": "auto", "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 1.0}}
            }),
            serde_json::json!({"type": "runtime-config", "sessionId": "s", "model": "ultimate", "timestamp": 2}),
            serde_json::json!({
                "type": "assistant",
                "requestId": "r2",
                "message": {"id": "m2", "model": "auto", "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 2.5}}
            }),
        ];
        let mut seen = Vec::new();
        for line in &routed {
            acc.push(line);
            if let Some((model, micro)) = acc.push_credits() {
                seen.push((model.to_string(), micro));
            }
        }
        assert_eq!(
            seen,
            vec![
                ("auto".to_string(), 1_000_000),
                ("ultimate".to_string(), 2_500_000),
            ]
        );
        let sum: u64 = seen.iter().map(|(_, c)| *c).sum();
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&sum));
    }

    #[test]
    fn empty_and_synthetic_models_follow_named_model_verbatim() {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        // No model seen yet and none recorded -> `""`.
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "m1", "usage": {"credits": 1.0}}
        }));
        assert_eq!(acc.push_credits(), Some(("", 1_000_000)));

        // `<synthetic>` recorded on the line -> kept verbatim as `"<synthetic>"`.
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "m2", "model": "<synthetic>", "usage": {"credits": 0.5}}
        }));
        assert_eq!(acc.push_credits(), Some(("<synthetic>", 500_000)));
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&1_500_000));
    }

    #[test]
    fn compact_usage_with_zero_or_omitted_tokens_resolves_model_for_push_credits() {
        // 1. After an assistant turn and an intervening `<synthetic>` API error, both zero-token
        //    and omitted-token `compactUsage` attribute to `last_real_model`.
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "a1", "model": "ultimate", "usage": {"input_tokens": 100, "output_tokens": 10, "credits": 1.0}}
        }));
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "API Error"}]}
        }));
        assert_eq!(acc.push_credits(), None);

        // Zero token fields.
        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c-zero",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"input_tokens": 0, "output_tokens": 0, "credits": 1.75, "billable": true}
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 1_750_000)));
        assert_eq!(acc.usage_id().as_deref(), Some("compact:c-zero"));

        // Completely omitted token fields (`usage_counts(cu)` is `None`).
        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c-omitted",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 2.25, "billable": true}
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 2_250_000)));
        assert_eq!(acc.usage_id().as_deref(), Some("compact:c-omitted"));

        // Resumed accumulator restores `last_real_model` and keeps attributing compactions.
        let parked = acc.state();
        assert!(!parked.to_string().contains("push_credits"));
        let mut resumed = MetricsAcc::recording(&["context", "effort"]);
        resumed.restore(&parked);
        assert_eq!(resumed.push_credits(), None);
        resumed.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c-resumed",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 0.5}
        }));
        assert_eq!(resumed.push_credits(), Some(("ultimate", 500_000)));
        assert_eq!(
            resumed.finish().extra.get("credits_micro"),
            Some(&(1_000_000 + 1_750_000 + 2_250_000 + 500_000))
        );

        // 2. Compaction before any assistant turn falls back to `runtime.model` even with
        //    completely omitted token fields.
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        acc.push(&serde_json::json!({
            "type": "runtime-config",
            "sessionId": "q",
            "model": "qmodel_latest",
            "timestamp": 1
        }));
        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c-head",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 1.5, "billable": true}
        }));
        assert_eq!(acc.push_credits(), Some(("qmodel_latest", 1_500_000)));

        // 3. Compaction with no prior assistant model and no runtime pick (or `<synthetic>`)
        //    attributes credits to `""` so sums still match `extra["credits_micro"]`.
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        acc.push(&serde_json::json!({
            "type": "runtime-config",
            "sessionId": "q",
            "model": "<synthetic>",
            "timestamp": 1
        }));
        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c-none",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 1.25}
        }));
        assert_eq!(acc.push_credits(), Some(("", 1_250_000)));
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&1_250_000));
    }

    #[test]
    fn non_billable_zero_sub_micro_and_copied_credits_return_none() {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);

        // Assistant: billable: false
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "m1", "model": "ultimate", "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 99.0, "billable": false}}
        }));
        assert_eq!(acc.push_credits(), None);

        // Assistant: credits == 0
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "m2", "model": "ultimate", "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 0.0, "billable": true}}
        }));
        assert_eq!(acc.push_credits(), None);

        // Assistant: negative credits
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "m3", "model": "ultimate", "usage": {"credits": -2.0, "billable": true}}
        }));
        assert_eq!(acc.push_credits(), None);

        // Assistant: sub-micro rounds to 0 micro-credits
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "m4", "model": "ultimate", "usage": {"credits": 1e-9, "billable": true}}
        }));
        assert_eq!(acc.push_credits(), None);

        // Assistant: copied reply from another session
        acc.push(&serde_json::json!({
            "type": "assistant",
            "sessionId": "child-session",
            "requestSessionId": "parent-session",
            "message": {"id": "m5", "model": "ultimate", "usage": {"credits": 5.0, "billable": true}}
        }));
        assert_eq!(acc.push_credits(), None);

        // Compaction: billable: false and credits == 0
        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c1",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 10.0, "billable": false}
        }));
        assert_eq!(acc.push_credits(), None);

        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c2",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 0.0, "billable": true}
        }));
        assert_eq!(acc.push_credits(), None);

        assert_eq!(
            acc.finish()
                .extra
                .get("credits_micro")
                .copied()
                .unwrap_or(0),
            0
        );
    }

    #[test]
    fn hybrid_line_with_compact_and_message_credits_accumulates_without_overwriting() {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        acc.push(&serde_json::json!({
            "type": "assistant",
            "message": {"id": "a1", "model": "ultimate", "usage": {"input_tokens": 10, "output_tokens": 5, "credits": 1.0}}
        }));
        let before = acc.totals().1.get("credits_micro").copied().unwrap_or(0);

        // Synthetic hybrid line carrying both `compactUsage.credits` and `message.usage.credits`.
        acc.push(&serde_json::json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "cmp_hybrid",
            "compactMetadata": {"trigger": "auto", "preTokens": 1000, "postTokens": 100},
            "compactUsage": {"credits": 1.25, "billable": true},
            "message": {
                "id": "msg_hybrid",
                "model": "auto",
                "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 0.75, "billable": true}
            }
        }));
        let after = acc.totals().1.get("credits_micro").copied().unwrap_or(0);
        let delta = after - before;
        assert_eq!(delta, 2_000_000);
        assert_eq!(acc.push_credits(), Some(("ultimate", delta)));
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&3_000_000));
    }

    #[test]
    fn streaming_repeat_lines_with_credits_keep_push_credits_and_credits_micro_in_sync() {
        let mut acc = MetricsAcc::recording(&["context", "effort"]);
        // First line of call `msg_rep/req_rep`: tokens + credits.
        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_rep",
            "timestamp": "2026-12-14T10:00:00Z",
            "message": {
                "id": "msg_rep",
                "model": "ultimate",
                "usage": {"input_tokens": 100, "output_tokens": 10, "credits": 0.5, "billable": true}
            }
        }));
        assert_eq!(acc.push_credits(), Some(("ultimate", 500_000)));
        assert_eq!(acc.usage_id().as_deref(), Some("msg_rep/req_rep"));

        // Consecutive repeat of the same call (`repeat == true`) with zero token growth and
        // additional credits: `push_credits` reports the line's credits and matches `Δcredits_micro`.
        let before = acc.totals().1.get("credits_micro").copied().unwrap_or(0);
        acc.push(&serde_json::json!({
            "type": "assistant",
            "requestId": "req_rep",
            "timestamp": "2026-12-14T10:00:01Z",
            "message": {
                "id": "msg_rep",
                "model": "ultimate",
                "usage": {"input_tokens": 100, "output_tokens": 10, "credits": 0.75, "billable": true}
            }
        }));
        let after = acc.totals().1.get("credits_micro").copied().unwrap_or(0);
        assert_eq!(after - before, 750_000);
        assert_eq!(acc.push_credits(), Some(("ultimate", 750_000)));
        assert_eq!(acc.usage_id().as_deref(), Some("msg_rep/req_rep"));

        // Reusing a previously-pushed accumulator across `restore()` clears stale `push_credits`.
        let parked = acc.state();
        acc.restore(&parked);
        assert_eq!(acc.push_credits(), None);
        assert_eq!(acc.finish().extra.get("credits_micro"), Some(&1_250_000));
    }
}
