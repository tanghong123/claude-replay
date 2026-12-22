//! Session metrics parsed from the transcript: token totals, wall-clock
//! duration, model, and a best-effort USD cost estimate.

use crate::model::UsdCost;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

/// One persisted rate-limit window, normalized from an agent's usage snapshots.
#[derive(Debug, Default, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
pub struct RateLimitWindow {
    pub used_percent: f64,
    pub window_minutes: u64,
    pub resets_at: Option<i64>,
}

/// The latest persisted rate-limit state for a session.
#[derive(Debug, Default, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
pub struct RateLimits {
    pub primary: Option<RateLimitWindow>,
    pub secondary: Option<RateLimitWindow>,
    pub plan_type: Option<String>,
    pub reached: Option<String>,
    /// When this reading was taken, in epoch seconds: the time of the transcript event it came
    /// from (#s14). `None` for a reading with no event behind it, such as a status-line payload.
    /// With [`AgentAccount::signed_in_at`] it lets a consumer tell a reading from before a
    /// re-login from one after it.
    #[serde(default)]
    pub observed_at: Option<i64>,
}

/// The account an agent is signed in as on this machine, as the agent's own configuration
/// names it (#375). Identity only: never a token or any other credential, so a consumer may
/// store and show it. Filled by [`TranscriptAdapter::signed_in_account`](crate::adapter::TranscriptAdapter::signed_in_account).
#[derive(Debug, Default, PartialEq, Eq, Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentAccount {
    /// The agent's stable id for the account.
    pub id: String,
    pub email: Option<String>,
    /// A display name, when the configuration records one.
    pub name: Option<String>,
    /// The plan or rate-limit tier, verbatim as the configuration names it.
    pub tier: Option<String>,
    /// When this sign-in happened, in epoch seconds, when the agent records it (#s14: Codex's id
    /// token `auth_time`, which a token refresh keeps and a new login moves). `None` otherwise.
    #[serde(default)]
    pub signed_in_at: Option<i64>,
}

/// Latest persisted execution context/settings. This is session metadata, not a synthetic
/// historical block: adapters fill only fields their transcripts actually record, and shared
/// presenters can expose the snapshot in their status/header surfaces.
#[derive(Debug, Default, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
pub struct RuntimeInfo {
    pub context_window_tokens: Option<u64>,
    pub context_used_tokens: Option<u64>,
    /// The share of the context window in use, 0 to 1, where the transcript records it as a
    /// share rather than as tokens (#s950: the Qoder CLI's `context_usage_ratio` on each answer's
    /// usage, from 1.1.102, while its head writes `contextWindow` null). Last value wins.
    /// [`Metrics::context_left_percent`] reads it only when the two token counts are absent.
    #[serde(default)]
    pub context_used_ratio: Option<f64>,
    pub reasoning_effort: Option<String>,
    pub approval_policy: Option<String>,
    pub sandbox: Option<String>,
    pub permission_profile: Option<String>,
    pub collaboration_mode: Option<String>,
    pub service_tier: Option<String>,
    pub rate_limits: Option<RateLimits>,
    /// The agent CLIENT's version, when the transcript names it (Claude Code writes
    /// `version` on every record); last value wins, like every field here.
    #[serde(default)]
    pub client_version: Option<String>,
    /// The model the person picked in the client, when the transcript's `runtime-config`
    /// head names it: the Qoder family writes its picker's key there (`qmodel_latest`,
    /// `qfmodel`, …) while its assistant records name the router ("auto") instead, so the
    /// head is the reliable place the selection is written (the per-turn
    /// `businessModelKey` carries it too where present). Last value wins, like every field
    /// here; an empty or absent head model names nothing.
    #[serde(default)]
    pub model: Option<String>,
    /// Which of this snapshot's facts the agent's transcript FORMAT records at all, by the
    /// wire's own key names (`context`, `effort`, `mode`, `sandbox`, `approvals`, `permission`,
    /// `tier`, `plan`, `client`) — declared by the family's accumulator, so a presenter can
    /// tell "unknown" (recorded by this agent, not seen yet) from "not recorded by this agent"
    /// (#62) without a per-agent table of its own. Empty for a fold that declares nothing.
    #[serde(default)]
    pub recorded: Vec<String>,
}

/// The agent CLIENT's own cost tally, when the transcript records one.
///
/// **This is not a session total, and must never be presented as one.** Claude Code writes
/// `cost-state` records keyed by `startTime` — one epoch per CLI PROCESS — and `totalCostUSD`
/// climbs within an epoch but RESETS when the session is resumed in a new process. Session
/// 530339ac carries twelve records climbing to $729.06 under one `startTime` and two more that
/// restart at $24.08 under the next: reading the last record understates that session 31x.
/// So the tally here is the sum over epochs of each epoch's highest figure.
///
/// It is also a SNAPSHOT that stops, and it does not reach back to the session's start either.
/// The client counts only from the process it was started in until that process ends, while the
/// transcript spans everything: session 5ac56125 holds calls from 06-12 onward, and its one
/// epoch covers 08-27 to 09-03. So the tally is a WINDOW, carried here as
/// [`from_ms`](Self::from_ms)..[`through_ms`](Self::through_ms), and a presenter that shows the
/// figure without that window is showing a stale partial number as a current total.
///
/// Where the two overlap they AGREE: sliced to the client's own windows, our per-call sums come
/// to 0.97x and 1.00x of its `cacheReadInputTokens` and 0.90x-0.96x of its `outputTokens`; and in
/// dollars, four sessions whose one epoch covers the whole transcript land within 0.01% of it once
/// advisor calls (#s361) and 1-hour cache writes (#s359) are priced (2026-11-05). That is what makes
/// this worth carrying — it is an independent check on our own pricing, not a replacement for it.
#[derive(Debug, Default, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReportedCost {
    /// Sum over process epochs of each epoch's highest `totalCostUSD`.
    pub usd: UsdCost,
    /// How many process epochs contributed — 1 for a session never resumed.
    pub epochs: u32,
    /// Start of the earliest epoch the client counted, in epoch MILLIseconds. Calls the session
    /// made before this are in no epoch and are not in [`usd`](Self::usd).
    pub from_ms: Option<i64>,
    /// Wall-clock end of the last epoch the client covered, in epoch MILLIseconds
    /// (`startTime + totalDuration`; the records carry no `timestamp` of their own).
    pub through_ms: Option<i64>,
    /// Whether the window reaches both ends of the session's own span — false whenever the
    /// figure is a partial one, which is the common case for any resumed session.
    pub complete: bool,
    /// The client itself flagged a model it could not price (`hasUnknownModelCost`), so even
    /// within its window its figure is a lower bound.
    pub unknown_model: bool,
}

/// A session's token/cost tally.
///
/// **Two-way compatible by design.** The parse side is liberal: each accumulator pulls only
/// the JSON keys it knows, defaulting a *missing* field to `0` (an **older** transcript) and
/// *ignoring* unknown ones (a **newer** transcript) — so neither direction fails, at worst a
/// brand-new token category isn't yet counted. The struct is `#[non_exhaustive]`, so new
/// fields can be **added** without breaking downstream crates (they read fields + use
/// [`Default`], never a struct literal). Evolving a *specific* agent's usage format is a
/// change in that agent's accumulator (`claude_metrics` / `codex_metrics`), not here — the
/// shared value stays stable.
///
/// For a metric a *single* agent reports that the shared struct shouldn't grow a field for,
/// the mechanism is the **accumulating extension bag** [`extra`](Self::extra) below — an
/// agent's accumulator folds keys into it (via its `bump` helper) exactly like the typed
/// counters. It makes a brand-new category need *no* struct change — the complement to
/// `#[non_exhaustive]`. The seam is wired through the `MetricsAccumulator` interface; Codex
/// currently uses it for skipped-record diagnostics rendered by the standard footer.
///
/// Two keys are **reserved, cross-agent diagnostic names** rather than agent-private ones —
/// `"malformed_lines"` and `"unsupported_items"` — because the shared footer sums exactly
/// those into its `⚠ N skipped` label. Any agent may bump them; everything else in the bag
/// stays opaque to the engine.
/// (If `Metrics` is ever persisted — e.g. a `SessionAccumulator` checkpoint — add `serde(default)`
/// per field and don't `deny_unknown_fields`; the bag then carries unknown keys for free.)
#[derive(Debug, Default, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct Metrics {
    /// Genuinely-new input tokens (excludes cached content — see the two cache
    /// fields below). Small on cache-heavy sessions.
    pub input_tokens: u64,
    /// Tokens written to the prompt cache the first time content is seen.
    pub cache_creation_tokens: u64,
    /// Cached tokens re-read on later turns. This dominates a long session (the
    /// whole context is re-read every turn), so it's tallied separately from
    /// `input_tokens` rather than lumped in.
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub model: String,
    pub duration_secs: i64,
    /// Best-effort estimated cost in US dollars; see [`UsdCost`]. `None` when the model isn't
    /// priced.
    pub cost_usd: Option<UsdCost>,
    /// **Agent-specific metrics** an accumulator folded in — namespaced snake_case keys (e.g.
    /// `reasoning_tokens`, `web_searches`), summed across the session. The accumulating
    /// extension bag: data-only (not shown by the standard [`footer`](Self::footer)), so a
    /// brand-new category needs no struct change. Empty for an agent that reports none.
    pub extra: BTreeMap<String, u64>,
    /// Tokens **attributed to the model that produced them** (#104). A session can switch
    /// models — measured at 4.7% of local sessions — and pricing every token at one model's
    /// rate is simply wrong, so [`cost_usd`](Self::cost_usd) is the SUM over this map.
    /// `model` above remains the last one seen, which is what a live session is running now.
    pub per_model: BTreeMap<String, TokenCounts>,
    /// Set when [`cost_usd`](Self::cost_usd) omits a model that produced tokens but is absent
    /// from the price table — the figure is then a LOWER BOUND, rendered `≥$x` not `~$x`.
    /// Phrased as the *exception* so `Default` (false = nothing omitted) is correct.
    pub cost_partial: bool,
    /// Latest context, settings, and limits snapshot carried by the transcript.
    pub runtime: RuntimeInfo,
    /// The agent client's OWN cost tally, when its transcript records one — see
    /// [`ReportedCost`], which explains why this is a prefix of the session and not a total.
    /// `None` for a format that records nothing (every agent but Claude Code today).
    #[serde(default)]
    pub reported_cost: Option<ReportedCost>,
}

/// One model's share of a session's tokens. The four typed counters of [`Metrics`], split out
/// so they can be keyed by model.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct TokenCounts {
    pub input: u64,
    pub cache_creation: u64,
    pub cache_read: u64,
    pub output: u64,
    /// Of [`cache_creation`](Self::cache_creation), the tokens written to the 1-hour prompt cache
    /// (#s359) — a SUBSET, never added on top, so a reader that knows nothing of it still sees
    /// every token. The rest of the count is 5-minute writes, and a record that names no duration
    /// is all 5-minute writes. [`price_with`](Self::price_with) prices this part at 2x the model's
    /// input rate. Absent from the serialized form while zero, so a session with no 1-hour write
    /// serializes exactly as before.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_creation_1h: u64,
    /// Of the four counts above, the part that came from requests whose PROMPT was over the
    /// model's long-prompt threshold (#s47) — a SUBSET, never added on top, so a reader that
    /// knows nothing of it still sees every token. Claude Haiku 5.5 bills a prompt over 100,000
    /// tokens at 5x on every class, and the transcript records usage per request, so only the
    /// fold can tell the two apart; [`price_with`](Self::price_with) prices this part at the
    /// model's long factors. Absent from the serialized form while empty, so a session with no
    /// long prompt serializes exactly as before.
    #[serde(default, skip_serializing_if = "LongPrompt::is_empty")]
    pub long_prompt: LongPrompt,
    /// Of the counts above, the part that came from answers whose usage reports
    /// `inference_geo: "us"` (#s883), with its own long-prompt part — a SUBSET, never added on
    /// top, so a reader that knows nothing of it still sees every token. Anthropic bills US-only
    /// inference at 1.1x on every token class for the models the catalog's `data_residency` rule
    /// lists; [`price_with`](Self::price_with) adds that surcharge for this part, after the
    /// long factors and the 1-hour write rate. Recorded whatever the model, so a model the rule
    /// comes to list later prices right without a refold; a model it does not list is priced as
    /// before. Absent from the serialized form while empty, so a session with no US-only answer
    /// serializes exactly as before.
    #[serde(default, skip_serializing_if = "UsInference::is_empty")]
    pub us_inference: UsInference,
}

/// The token classes of the answers that ran US-only — see [`TokenCounts::us_inference`].
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct UsInference {
    pub input: u64,
    pub cache_creation: u64,
    pub cache_read: u64,
    pub output: u64,
    /// Of this subset's `cache_creation`, the 1-hour writes — see
    /// [`TokenCounts::cache_creation_1h`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_creation_1h: u64,
    /// Of this subset, the part over the model's long-prompt threshold — see
    /// [`TokenCounts::long_prompt`].
    #[serde(default, skip_serializing_if = "LongPrompt::is_empty")]
    pub long_prompt: LongPrompt,
}

impl UsInference {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The subset as counts of their own, its long part included, so it prices by the same
    /// rules as any counts.
    pub fn counts(&self) -> TokenCounts {
        TokenCounts {
            input: self.input,
            cache_creation: self.cache_creation,
            cache_read: self.cache_read,
            output: self.output,
            cache_creation_1h: self.cache_creation_1h,
            long_prompt: self.long_prompt,
            us_inference: Self::default(),
        }
    }

    /// What `self` holds beyond `before`, field by field and its long part with it.
    fn saturating_sub(&self, before: &Self) -> Self {
        Self {
            input: self.input.saturating_sub(before.input),
            cache_creation: self.cache_creation.saturating_sub(before.cache_creation),
            cache_read: self.cache_read.saturating_sub(before.cache_read),
            output: self.output.saturating_sub(before.output),
            cache_creation_1h: self
                .cache_creation_1h
                .saturating_sub(before.cache_creation_1h),
            long_prompt: self.long_prompt.saturating_sub(&before.long_prompt),
        }
    }
}

impl From<TokenCounts> for UsInference {
    /// A request's classes and their long part, all of them US-only.
    fn from(t: TokenCounts) -> Self {
        Self {
            input: t.input,
            cache_creation: t.cache_creation,
            cache_read: t.cache_read,
            output: t.output,
            cache_creation_1h: t.cache_creation_1h,
            long_prompt: t.long_prompt,
        }
    }
}

impl std::ops::AddAssign for UsInference {
    fn add_assign(&mut self, o: Self) {
        self.input += o.input;
        self.cache_creation += o.cache_creation;
        self.cache_read += o.cache_read;
        self.output += o.output;
        self.cache_creation_1h += o.cache_creation_1h;
        self.long_prompt += o.long_prompt;
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A 1-hour prompt-cache write as a multiple of the model's input rate (#s359, Hong's choice on
/// #s362). The vendor's page lists it as 2x base input on every row, and at that rule our figures
/// land within 0.5% of the client's own per-model tally on 57 of 67 rows measured, and on none at
/// the 5-minute rate. It is a rule here, not a catalog column, so a host's override of `input`
/// carries it along; `unknown-review.md` has the daily price check read the page's column against
/// it. It applies to every model the catalog prices, the claude-3 ids the page no longer lists
/// among them: no other rate has been published for them, and a record names a 1-hour write only
/// where the provider billed one.
const CACHE_WRITE_1H_INPUT_MULTIPLE: u64 = 2;

/// The token classes of the requests over a model's long-prompt threshold — see
/// [`TokenCounts::long_prompt`].
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct LongPrompt {
    pub input: u64,
    pub cache_creation: u64,
    pub cache_read: u64,
    pub output: u64,
    /// Of this subset's `cache_creation`, the 1-hour writes — see
    /// [`TokenCounts::cache_creation_1h`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_creation_1h: u64,
}

impl LongPrompt {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What `self` holds beyond `before`, field by field.
    fn saturating_sub(&self, before: &Self) -> Self {
        Self {
            input: self.input.saturating_sub(before.input),
            cache_creation: self.cache_creation.saturating_sub(before.cache_creation),
            cache_read: self.cache_read.saturating_sub(before.cache_read),
            output: self.output.saturating_sub(before.output),
            cache_creation_1h: self
                .cache_creation_1h
                .saturating_sub(before.cache_creation_1h),
        }
    }
}

impl From<TokenCounts> for LongPrompt {
    /// A request's classes, all of them over the threshold.
    fn from(t: TokenCounts) -> Self {
        Self {
            input: t.input,
            cache_creation: t.cache_creation,
            cache_read: t.cache_read,
            output: t.output,
            cache_creation_1h: t.cache_creation_1h,
        }
    }
}

impl std::ops::AddAssign for LongPrompt {
    fn add_assign(&mut self, o: Self) {
        self.input += o.input;
        self.cache_creation += o.cache_creation;
        self.cache_read += o.cache_read;
        self.output += o.output;
        self.cache_creation_1h += o.cache_creation_1h;
    }
}

impl std::ops::AddAssign for TokenCounts {
    fn add_assign(&mut self, o: Self) {
        self.input += o.input;
        self.cache_creation += o.cache_creation;
        self.cache_read += o.cache_read;
        self.output += o.output;
        self.cache_creation_1h += o.cache_creation_1h;
        self.long_prompt += o.long_prompt;
        self.us_inference += o.us_inference;
    }
}

impl TokenCounts {
    /// What `self` holds beyond `before`, field by field and the long-prompt and US-only subsets
    /// with it — the difference between two captures of one monotone fold.
    pub fn saturating_sub(&self, before: &Self) -> Self {
        Self {
            input: self.input.saturating_sub(before.input),
            cache_creation: self.cache_creation.saturating_sub(before.cache_creation),
            cache_read: self.cache_read.saturating_sub(before.cache_read),
            output: self.output.saturating_sub(before.output),
            cache_creation_1h: self
                .cache_creation_1h
                .saturating_sub(before.cache_creation_1h),
            long_prompt: self.long_prompt.saturating_sub(&before.long_prompt),
            us_inference: self.us_inference.saturating_sub(&before.us_inference),
        }
    }

    /// The prompt a request sent, by the context-windows page's own reading (#s47): new input,
    /// cache writes and cache reads all count toward it.
    pub fn prompt(&self) -> u64 {
        self.input + self.cache_creation + self.cache_read
    }

    /// The part of [`cache_creation`](Self::cache_creation) priced at the 5-minute rate.
    fn cache_creation_5m(&self) -> u64 {
        self.cache_creation.saturating_sub(self.cache_creation_1h)
    }

    /// This model context's exact estimated price, or `None` when it isn't priced.
    pub fn price(&self, model: &ModelContext) -> Option<PriceEstimate> {
        self.price_with(&PriceTable::default(), model)
    }

    /// [`price`](Self::price) against host-supplied rates — see [`PriceTable`]. A
    /// [`cache_creation_1h`](Self::cache_creation_1h) token costs 2x the input rate, and the rest
    /// of `cache_creation` the catalog's 5-minute rate. The [`long_prompt`](Self::long_prompt)
    /// subset is priced at the model's long factors when its catalog policy has a long-context
    /// rule, a 1-hour write taking the input factor since its rate is the input rate; the rest at
    /// the standard rates. The [`us_inference`](Self::us_inference) subset pays the catalog's
    /// data-residency factor on top of all of that, where the rule lists the model (#s883).
    pub fn price_with(&self, prices: &PriceTable, model: &ModelContext) -> Option<PriceEstimate> {
        let price = self.price_before_residency(prices, model)?;
        with_residency(prices, model, price, &self.us_inference, |us| {
            us.price_before_residency(prices, model)
        })
    }

    /// [`price_with`](Self::price_with) without the [`us_inference`](Self::us_inference)
    /// surcharge: every token at its class's rate, its long part at the long factors.
    fn price_before_residency(
        &self,
        prices: &PriceTable,
        model: &ModelContext,
    ) -> Option<PriceEstimate> {
        let long = self.long_prompt;
        let factors = (!long.is_empty())
            .then(|| builtin_request_policies().get(&prices.normalizer.normalize(model)))
            .flatten()
            .filter(|policy| policy.long_context)
            .map(RequestPolicy::long_factors);
        let Some(factors) = factors else {
            return standard_price(prices, model, self);
        };
        let standard = standard_price(
            prices,
            model,
            &TokenCounts {
                input: self.input.saturating_sub(long.input),
                cache_creation: self.cache_creation.saturating_sub(long.cache_creation),
                cache_read: self.cache_read.saturating_sub(long.cache_read),
                output: self.output.saturating_sub(long.output),
                cache_creation_1h: self
                    .cache_creation_1h
                    .saturating_sub(long.cache_creation_1h),
                ..Default::default()
            },
        )?;
        let price = prices.resolve(model)?;
        let den = factors.den();
        let numerator = [
            (long.input, price.input(), factors.input, 1),
            (
                long.cache_creation.saturating_sub(long.cache_creation_1h),
                price.cache_write(),
                factors.cache_write,
                1,
            ),
            (
                long.cache_creation_1h,
                price.input(),
                factors.input,
                CACHE_WRITE_1H_INPUT_MULTIPLE,
            ),
            (long.cache_read, price.cache_read(), factors.cache_read, 1),
            (long.output, price.output(), factors.output, 1),
        ]
        .into_iter()
        .try_fold(0u128, |sum, (tokens, rate, [n, d], multiple)| {
            let component = u128::from(tokens)
                .checked_mul(u128::from(rate.amount_micros()))?
                .checked_mul(u128::from(multiple))?
                .checked_mul(u128::from(n * (den / d)))?;
            sum.checked_add(component)
        })?;
        let denominator = u128::from(price.unit().tokens())
            .checked_mul(u128::from(AMOUNT_MICROS_PER_UNIT))?
            .checked_mul(u128::from(den))?;
        standard.checked_add(&PriceEstimate::new(
            numerator,
            denominator,
            price.unit().currency().map(str::to_string),
        ))
    }

    /// Backward-compatible USD projection for callers that still carry only a model name.
    pub fn cost(&self, model: &str) -> Option<UsdCost> {
        self.cost_with(&PriceTable::default(), model)
    }

    /// [`cost`](Self::cost) against host-supplied rates. A rate without an explicit USD currency
    /// is intentionally not projected into this legacy USD-only return type.
    pub fn cost_with(&self, prices: &PriceTable, model: &str) -> Option<UsdCost> {
        self.price_with(prices, &ModelContext::new(model))
            .and_then(|price| price.amount_in("USD"))
    }
}

/// What a usage unit IS (#316) — the unit [`MetricsAccumulator::usage_id`] names — which decides
/// how a consumer merges two readings of one transcript (its rewrite epochs, a copied or diverged
/// file). Constant for an adapter; declared by [`MetricsAccumulator::usage_kind`], so a consumer
/// never has to infer it from an agent's name.
///
/// [`MetricsAccumulator::usage_id`]: crate::adapter::MetricsAccumulator::usage_id
/// [`MetricsAccumulator::usage_kind`]: crate::adapter::MetricsAccumulator::usage_kind
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum UsageKind {
    /// One API call (Claude and the Qoder family: `message.id/requestId`; a compaction's
    /// summarization call, v105, names itself `compact:<record uuid>` — a namespace no
    /// `message.id/requestId` can collide with). Its usage only GROWS across the lines that
    /// carry it within one reading, and a copy keeps it verbatim, so the merge is exact:
    /// within a reading sum each id's deltas; across readings place each call once, taking
    /// its per-field maximum.
    Call,
    /// One reading of a running counter (Codex: the cumulative `total_token_usage`). Its DELTA is
    /// the difference from the reading before it IN THAT FILE, so a rewrite that drops readings
    /// re-differences the counter and the same reading can carry a different delta in two
    /// readings of the file. The id still names the reading, but only a per-bucket maximum across
    /// readings is a safe merge.
    CounterReading,
}

/// One request to a model — one ANSWER — timed from the transcript (#s341), for a consumer that
/// measures how fast a model service writes (agent-metrics' generation speed). Handed out by
/// [`MetricsAccumulator::answer`] once the answer has ended and by
/// [`MetricsAccumulator::open_answer`] while it may still grow.
///
/// Every time is epoch seconds WITH the transcript's sub-second part (a two-second answer needs
/// it), and `None` where the transcript does not tell it — never a guess.
///
/// **Keyed by `id`.** The same answer can be handed out more than once: as `open_answer` at the
/// end of what was read and later as `answer` once it ended, or again after a consumer re-reads a
/// transcript. A consumer keeps one record per `id`, the one with the latest `last`.
///
/// [`MetricsAccumulator::answer`]: crate::adapter::MetricsAccumulator::answer
/// [`MetricsAccumulator::open_answer`]: crate::adapter::MetricsAccumulator::open_answer
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnswerTiming {
    /// The answer's own id where the agent records one (Claude Code: `message.id`, whose prefix
    /// names the service: `msg_01` Anthropic's API or a gateway passing its ids through,
    /// `msg_bdrk_` Bedrock, `msg_vrtx_` Vertex). The Qoder family records the id of whichever
    /// service it routed the answer to (`resp_`, `chatcmpl-`, `msg_`, a UUID), which names none
    /// of its own. Codex's is the counter reading's, as [`MetricsAccumulator::usage_id`] gives
    /// it: every rollout has the reading that counts an answer, and only one from 0.147 on names
    /// the response.
    ///
    /// [`MetricsAccumulator::usage_id`]: crate::adapter::MetricsAccumulator::usage_id
    pub id: String,
    /// The model that wrote it, as the transcript names it (empty when it names none).
    pub model: String,
    /// The service the agent says it reached the model through, where the transcript records it
    /// (Codex: `session_meta`'s `model_provider`). `None` for Claude Code, whose `id` names it.
    pub provider: Option<String>,
    /// When the request went out: the time of the latest REQUEST line before the answer's first
    /// line (the prompt, or the tool result it answers; for Codex, any line sent to the model,
    /// a compaction's summary included). `None` where none was read or where that line carried
    /// no time.
    ///
    /// Not merely the latest timed line: Claude Code writes some records out of time order (its
    /// attachments, its log of API calls, file history), and in 40 transcripts (2026-10-30) the
    /// latest timed line came AFTER the answer's own first line for 15,615 of 65,759 answers of
    /// 200 tokens or more; the latest prompt or tool result never did, and output tokens over
    /// `last - sent` ran at 41, 73 and 104 a second at the 10th, 50th and 90th percentile.
    pub sent: Option<f64>,
    /// The time of the answer's first line. `None` where the answer may have begun before what
    /// was read (a resumed fold's cursor, a line the consumer could not read).
    ///
    /// Claude Code writes a line when its content block ENDS, so this is the end of the first
    /// block (often the whole thinking), not the first token: tokens over `last - first` overstate
    /// the speed many times (a median of 1,394 a second, measured as above), while `last - sent`
    /// holds. Codex writes each item (reasoning, message, call) when it ends, and where the
    /// adapter leaves call transport out the first item read may follow a call never read; the
    /// Qoder family writes every part of an answer at once, when it ended.
    pub first: Option<f64>,
    /// The time of the answer's last line read so far. Codex uses the recorded response end, or
    /// its last item where every item is read, not the reading after tools ran. With no reliable
    /// answer to match, only the reading's time is returned and `sent`/`first` stay unknown.
    pub last: Option<f64>,
    /// How many lines carried it: its parts, or Codex's items (1 for a reading with none read
    /// before it).
    pub lines: u32,
    /// The tokens the model wrote, thinking and reasoning included: the highest count any of its
    /// lines reported (Claude Code repeats the answer's count on each line, and a streamed one
    /// grows). `None` when no line carried a count.
    pub output_tokens: Option<u64>,
}

/// What one line is to the answers, as an adapter reads it, for [`AnswerClock::line`].
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerLine {
    /// A line of the answer `id`.
    Part {
        id: String,
        model: String,
        output_tokens: Option<u64>,
    },
    /// A line that sends the model a request: a prompt, or a tool result.
    Request,
    /// Anything else.
    Other,
}

/// Times answers from the lines an adapter pushes (#s341): the agent-neutral half of
/// [`AnswerTiming`], embedded in an accumulator whose agent writes an answer as one or more lines
/// sharing an id (Claude Code and the Qoder family), and carried in its
/// [`state`](crate::adapter::MetricsAccumulator::state).
///
/// An answer ends when a line of ANOTHER answer arrives, never at a line of another kind:
/// Claude Code runs a tool while the answer that called it is still being written, so a tool
/// result sits between two lines of one answer (6,584 of 80,752 answers in 40 transcripts,
/// 2026-10-30), and no answer's id was seen again once another had begun.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AnswerClock {
    /// The time of the latest request line read (`None` if it carried none): the next answer's
    /// `sent`.
    #[serde(default)]
    prev: Option<f64>,
    /// The answer whose lines are still arriving.
    #[serde(default)]
    open: Option<AnswerTiming>,
    /// The answer whose line comes next may have begun before what was read (a fold resumed from
    /// a state that held no clock, or a line that could not be read): its `sent` and `first` are
    /// not known.
    #[serde(default)]
    blind: bool,
    /// The answer the latest line ended. Transient: never in the state.
    #[serde(skip)]
    ended: Option<AnswerTiming>,
}

impl AnswerClock {
    /// A clock for a fold resumed from a state written before it existed: see `blind`.
    pub fn resumed_blind() -> Self {
        Self {
            blind: true,
            ..Self::default()
        }
    }

    /// Fold one line: its time, and what it is to the answers.
    pub fn line(&mut self, ts: Option<f64>, line: AnswerLine) {
        self.ended = None;
        match line {
            AnswerLine::Part {
                id,
                model,
                output_tokens,
            } => match &mut self.open {
                Some(open) if open.id == id => {
                    open.last = ts.or(open.last);
                    open.lines += 1;
                    open.output_tokens = open.output_tokens.max(output_tokens);
                }
                _ => {
                    let blind = std::mem::take(&mut self.blind);
                    let started = AnswerTiming {
                        id,
                        model,
                        provider: None,
                        sent: if blind { None } else { self.prev },
                        first: if blind { None } else { ts },
                        last: ts,
                        lines: 1,
                        output_tokens,
                    };
                    self.ended = self.open.replace(started);
                }
            },
            AnswerLine::Request => self.prev = ts,
            AnswerLine::Other => {}
        }
    }

    /// A line that could not be read: it may have been the request the next answer answers, or
    /// that answer's first line, so neither its `sent` nor its `first` is known.
    pub fn unread(&mut self) {
        self.ended = None;
        self.prev = None;
        self.blind = true;
    }

    /// The answer the latest [`line`](Self::line) ended.
    pub fn ended(&self) -> Option<&AnswerTiming> {
        self.ended.as_ref()
    }

    /// The answer whose lines are still arriving.
    pub fn open(&self) -> Option<&AnswerTiming> {
        self.open.as_ref()
    }
}

/// Billing evidence for one request. Missing evidence is never a standard-tier assertion.
#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct RequestPricing {
    pub tier: ServiceTier,
    pub long_context: Option<bool>,
    /// False for a client setting rather than the tier returned by the provider.
    pub tier_confirmed: bool,
}

#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ServiceTier {
    #[default]
    Unknown,
    Standard,
    Fast,
    Ultrafast,
    Flex,
    Batch,
}

impl ServiceTier {
    /// Closed vocabulary: never persist arbitrary transcript text as a billing dimension.
    pub fn from_recorded(value: &str) -> Self {
        match value {
            "default" | "standard" => Self::Standard,
            "priority" | "fast" => Self::Fast,
            "ultrafast" => Self::Ultrafast,
            "flex" => Self::Flex,
            "batch" => Self::Batch,
            _ => Self::Unknown,
        }
    }
}

/// One billing class within a model's token bucket. Classes can be merged without
/// losing the original token counts or committing to today's prices.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PricedTokens {
    pub context: RequestPricing,
    pub tokens: TokenCounts,
}

impl RequestPricing {
    /// Compatibility projection for callers that display USD. Keep `price_with`
    /// exact while combining classes and project only after the final sum.
    pub fn cost_with(
        &self,
        prices: &PriceTable,
        model: &str,
        tokens: TokenCounts,
    ) -> (Option<UsdCost>, bool) {
        let (price, estimated) = self.price_with(prices, model, tokens);
        (price.and_then(|p| p.amount_in("USD")), estimated)
    }

    /// Model-specific request pricing from the catalog; absent rules remain estimates.
    /// Standard short-context catalog rates are the base, including host overrides.
    /// Source (2026-09-28): <https://developers.openai.com/api/docs/pricing> and
    /// <https://developers.openai.com/api/docs/models/gpt-6-astra>. Ultrafast (2026-10-04, the
    /// page's Ultrafast tab read raw, and
    /// <https://developers.openai.com/api/docs/guides/ultrafast-mode>): a request selects it with
    /// `service_tier` "ultrafast"; listed for gpt-6-astra and, since 2026-10-08, gpt-6.1-sol, 6x
    /// Standard short and long, and since 2026-11-18 (#s572) for gpt-6.2-astra and gpt-6.2-sol, 3x
    /// through 2027-02-28 and 6x from 2027-03-01 (the catalog carries the 3x until it is re-read).
    /// A 1-hour cache write costs 2x the input rate (#s359), taking the input's long factor and
    /// the tier's multiplier as the input does.
    /// The boolean marks an estimate with incomplete billing evidence, not a lower bound.
    pub fn price_with(
        &self,
        prices: &PriceTable,
        model: &str,
        tokens: TokenCounts,
    ) -> (Option<PriceEstimate>, bool) {
        let normalized = prices.normalizer.normalize(&ModelContext::new(model));
        let policy = builtin_request_policies().get(&normalized);
        let Some(base) = prices.resolve(&ModelContext::new(model)) else {
            return (None, true);
        };
        let long = policy.is_some_and(|p| p.long_context) && self.long_context == Some(true);
        let factor = policy.and_then(|p| match self.tier {
            ServiceTier::Fast if long => p.fast_long,
            ServiceTier::Fast => p.fast,
            ServiceTier::Ultrafast if long => p.ultrafast_long,
            ServiceTier::Ultrafast => p.ultrafast,
            ServiceTier::Flex => p.flex,
            ServiceTier::Batch => p.batch,
            _ => Some([1, 1]),
        });
        let [tier_num, tier_den] = factor.unwrap_or([1, 1]).map(u128::from);
        // Every class over one common denominator, so the price stays one exact fraction.
        let factors = policy.map_or(OPENAI_LONG_FACTORS, RequestPolicy::long_factors);
        let den = factors.den();
        let class_price = |tokens: &TokenCounts| {
            let mut numerator = 0u128;
            for (count, rate, [n, d], multiple) in [
                (tokens.input, base.input(), factors.input, 1),
                (
                    tokens.cache_creation_5m(),
                    base.cache_write(),
                    factors.cache_write,
                    1,
                ),
                (
                    tokens.cache_creation_1h,
                    base.input(),
                    factors.input,
                    CACHE_WRITE_1H_INPUT_MULTIPLE,
                ),
                (tokens.cache_read, base.cache_read(), factors.cache_read, 1),
                (tokens.output, base.output(), factors.output, 1),
            ] {
                let context_num = if long { n * (den / d) } else { den };
                numerator = u128::from(count)
                    .checked_mul(u128::from(rate.amount_micros()))
                    .and_then(|n| n.checked_mul(u128::from(multiple)))
                    .and_then(|n| n.checked_mul(tier_num))
                    .and_then(|n| n.checked_mul(u128::from(context_num)))
                    .and_then(|n| numerator.checked_add(n))?;
            }
            let denominator = u128::from(base.unit().tokens())
                * u128::from(AMOUNT_MICROS_PER_UNIT)
                * tier_den
                * u128::from(den);
            Some(PriceEstimate::new(
                numerator,
                denominator,
                base.unit().currency().map(str::to_string),
            ))
        };
        // The request's US-only part (#s883) pays the residency factor on top of its class: the
        // page applies it on top of fast mode, the caching multipliers and the long rates alike.
        let price = class_price(&tokens).and_then(|price| {
            with_residency(
                prices,
                &ModelContext::new(model),
                price,
                &tokens.us_inference,
                |us| class_price(&us),
            )
        });
        let Some(price) = price else {
            return (None, true);
        };
        (
            Some(price),
            policy.is_some_and(|p| {
                self.tier == ServiceTier::Unknown
                    || !self.tier_confirmed
                    || (p.long_context && self.long_context.is_none())
                    || factor.is_none()
            }) || (policy.is_none() && normalized.starts_with("gpt-")),
        )
    }
}

/// The resumable form of any agent's metrics accumulator (#96 §7): per-model token totals, the
/// agent-specific counter bag, and the observed time span. Named because it crosses the seam in
/// both directions and an anonymous tuple there reads as noise.
pub type MetricsTotals = (
    BTreeMap<String, TokenCounts>,
    BTreeMap<String, u64>,
    Option<(crate::model::EpochSeconds, crate::model::EpochSeconds)>,
);

/// Sum the per-model costs, and say whether the sum covers **every** model that produced
/// tokens (the returned flag is `true` when some model was OMITTED).
///
/// The flag is not decoration. Pricing is exact-name matched, so a model the catalog does not
/// know contributes **nothing** — and per-model attribution makes that visible where a single
/// flat counter hid it. Reporting a partially covered sum as "the cost" would be worse than the
/// omission; reporting it as a LOWER BOUND is honest.
pub fn total_cost(per_model: &BTreeMap<String, TokenCounts>) -> (Option<UsdCost>, bool) {
    total_cost_with(&PriceTable::default(), per_model)
}

/// [`total_cost`] against host-supplied rates — see [`PriceTable`]. An override narrows the gap
/// the flag reports: a model the built-in table misses but the host names is now covered, and
/// counts towards the sum rather than towards the `≥`.
pub fn total_cost_with(
    prices: &PriceTable,
    per_model: &BTreeMap<String, TokenCounts>,
) -> (Option<UsdCost>, bool) {
    let (mut total, mut partial): (Option<PriceEstimate>, bool) = (None, false);
    for (name, counts) in per_model {
        // Adapters may open a model bucket before its first nonzero usage delta. It is not usage
        // and must not turn the absent cost state into a misleading priced zero.
        if *counts == TokenCounts::default() {
            continue;
        }
        let context = ModelContext::new(name);
        match counts.price_with(prices, &context) {
            Some(price) if price.is_currency("USD") => match total.as_ref() {
                Some(current) => match current.checked_add(&price) {
                    Some(sum) => total = Some(sum),
                    // Preserve the known subtotal. Dropping it would make a later priced model
                    // silently restart the sum rather than extend an honest lower bound.
                    None => partial = true,
                },
                None => total = Some(price),
            },
            Some(_) | None => partial = true,
        }
    }
    (total.and_then(|price| price.amount_in("USD")), partial)
}

/// USD per Qoder **credit** — the published subscription rate, checked 2026-08-27 against
/// <https://docs.qoder.com/account/pricing>: Pro $20/2,000 · Pro+ $60/6,000 · Ultra
/// $200/20,000. Three plans, one rate, so this is an anchor rather than a guess.
///
/// Prepaid Credit Packs ($20/1,500 ≈ $0.0133) are deliberately NOT modelled: a transcript
/// records no purchase provenance, so which credits a line drew on is unknowable from disk
/// (design/qoder-credits-usd.md NG-1). Same argument as `price()` for why the number lives
/// in code with a dated citation and a pinning test, not in configuration.
pub const USD_PER_CREDIT: f64 = 0.01;

/// The USD a credit-billed agent's own figure implies, or `None` when it reported none.
///
/// The complement to [`total_cost`]: that one *estimates* from tokens at list price, this one
/// *converts* what the agent says it actually deducted. A credit-billed agent zeroes its token
/// counts and names an opaque model alias, so the token estimate is `None` for exactly the
/// sessions this covers — the two never both answer for real data, and where they could, the
/// measured figure wins (design/qoder-credits-usd.md INV-3).
pub fn credits_cost(extra: &BTreeMap<String, u64>) -> Option<UsdCost> {
    match extra.get("credits_micro") {
        Some(&micro) if micro > 0 => Some(micro as f64 / 1e6 * USD_PER_CREDIT),
        _ => None,
    }
}

/// The USD an agent says its calls cost, in its own figure (#s662: the Qwenwork opencode
/// engine's, from its model's configured rates), or `None` when it reported none. Kept in
/// micro-dollars under the reserved `cost_usd_micro` key, so the u64 bag carries a fraction.
/// It is the agent's figure, not a deduction: a session whose model the catalog cannot price
/// keeps its `≥`, since a step that reported no figure is not counted.
pub fn stated_cost(extra: &BTreeMap<String, u64>) -> Option<UsdCost> {
    match extra.get("cost_usd_micro") {
        Some(&micro) if micro > 0 => Some(micro as f64 / 1e6),
        _ => None,
    }
}

/// Parse an RFC3339-ish timestamp ("2026-06-28T13:54:10.106Z") to unix seconds
/// (integer — sub-second precision is dropped, matching the old byte-offset parser).
/// Shares the one epoch-seconds converter with the parse layer (`engine::time`).
pub fn parse_ts(s: &str) -> Option<i64> {
    crate::engine::time::epoch_secs(s).map(|secs| secs as i64)
}

/// Running min/max of observed epoch-second timestamps → a session duration. Both agents'
/// metrics accumulators fold their per-line timestamps through this (each parses the raw
/// timestamp its own way, then `observe`s the seconds).
#[derive(Default, Clone)]
pub struct TimeSpan {
    min: Option<i64>,
    max: Option<i64>,
}
impl TimeSpan {
    pub fn observe(&mut self, secs: i64) {
        self.min = Some(self.min.map_or(secs, |a| a.min(secs)));
        self.max = Some(self.max.map_or(secs, |a| a.max(secs)));
    }
    /// Elapsed wall-clock seconds (clamped to ≥ 0); `0` if fewer than two timestamps seen.
    /// The observed endpoints (#96 §7): a resumed accumulator needs these, where the collapsed
    /// `duration_secs` has already thrown them away.
    pub fn endpoints(&self) -> Option<(i64, i64)> {
        self.min.zip(self.max)
    }
    /// Re-seed from endpoints a resume restored.
    pub fn set_endpoints(&mut self, e: Option<(i64, i64)>) {
        (self.min, self.max) = e.map_or((None, None), |(a, b)| (Some(a), Some(b)));
    }

    pub fn duration_secs(&self) -> i64 {
        match (self.min, self.max) {
            (Some(a), Some(b)) => (b - a).max(0),
            _ => 0,
        }
    }
}

const AMOUNT_MICROS_PER_UNIT: u64 = 1_000_000;

/// Context used to resolve a model's price.
///
/// The field is deliberately private: callers construct a context from a model name today, while
/// future billing dimensions can be added without changing every pricing API signature.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelContext {
    name: String,
}

impl ModelContext {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl From<&str> for ModelContext {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

/// Host-supplied explicit alias policy for turning a recorded model context into a catalog key.
/// Implementations are responsible for mapping only aliases whose identity the host can establish;
/// the built-in policy remains exact and does not guess families or snapshots.
pub trait ModelNormalizer: Send + Sync {
    fn normalize(&self, context: &ModelContext) -> String;
}

/// The built-in conservative normalizer changes only case and separator spelling. It does not
/// remove snapshot dates or perform family, prefix, or substring matching.
#[derive(Debug, Default)]
pub struct DefaultModelNormalizer;

impl ModelNormalizer for DefaultModelNormalizer {
    fn normalize(&self, context: &ModelContext) -> String {
        normalize_model_name(context.name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RateError {
    ZeroTokenUnit,
    EmptyCurrency,
    InvalidDecimal,
    TooManyDecimalPlaces,
    Overflow,
    MismatchedUnits,
}

impl fmt::Display for RateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::ZeroTokenUnit => "a token-rate unit must cover at least one token",
            Self::EmptyCurrency => "currency must be omitted or non-empty",
            Self::InvalidDecimal => "rate must be a non-negative plain decimal",
            Self::TooManyDecimalPlaces => "rate supports at most six decimal places",
            Self::Overflow => "rate is too large",
            Self::MismatchedUnits => "all four model rates must use the same unit",
        };
        f.write_str(message)
    }
}

impl std::error::Error for RateError {}

/// The denominator and optional currency attached to a token rate.
///
/// `tokens` is mandatory. `currency` is optional so the pricing core can represent non-monetary
/// or not-yet-classified rates without pretending they are dollars. Amounts are stored as integer
/// millionths of the unit named here.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TokenRateUnit {
    tokens: u64,
    currency: Option<String>,
}

impl TokenRateUnit {
    pub fn new(tokens: u64, currency: Option<String>) -> Result<Self, RateError> {
        if tokens == 0 {
            return Err(RateError::ZeroTokenUnit);
        }
        let currency = currency
            .map(|value| {
                let value = value.trim().to_ascii_uppercase();
                (!value.is_empty() && !value.chars().any(char::is_whitespace))
                    .then_some(value)
                    .ok_or(RateError::EmptyCurrency)
            })
            .transpose()?;
        Ok(Self { tokens, currency })
    }

    pub fn usd_per_million_tokens() -> Self {
        Self {
            tokens: 1_000_000,
            currency: Some("USD".to_string()),
        }
    }

    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    pub fn currency(&self) -> Option<&str> {
        self.currency.as_deref()
    }
}

/// An exact amount per [`TokenRateUnit`], stored in millionths rather than binary floating point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRate {
    amount_micros: u64,
    unit: TokenRateUnit,
}

impl TokenRate {
    pub fn from_micros(amount_micros: u64, unit: TokenRateUnit) -> Self {
        Self {
            amount_micros,
            unit,
        }
    }

    pub fn from_decimal(value: &str, unit: TokenRateUnit) -> Result<Self, RateError> {
        if value.is_empty() || value.starts_with(['-', '+']) {
            return Err(RateError::InvalidDecimal);
        }
        let mut parts = value.split('.');
        let whole = parts.next().ok_or(RateError::InvalidDecimal)?;
        let fraction = parts.next().unwrap_or("");
        if parts.next().is_some()
            || whole.is_empty()
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(RateError::InvalidDecimal);
        }
        if fraction.len() > 6 {
            return Err(RateError::TooManyDecimalPlaces);
        }
        let whole = whole.parse::<u64>().map_err(|_| RateError::Overflow)?;
        let fraction = if fraction.is_empty() {
            0
        } else {
            fraction
                .parse::<u64>()
                .map_err(|_| RateError::Overflow)?
                .checked_mul(10u64.pow((6 - fraction.len()) as u32))
                .ok_or(RateError::Overflow)?
        };
        let amount_micros = whole
            .checked_mul(AMOUNT_MICROS_PER_UNIT)
            .and_then(|value| value.checked_add(fraction))
            .ok_or(RateError::Overflow)?;
        Ok(Self::from_micros(amount_micros, unit))
    }

    pub fn amount_micros(&self) -> u64 {
        self.amount_micros
    }

    pub fn unit(&self) -> &TokenRateUnit {
        &self.unit
    }
}

/// One model's complete four-tier price estimate.
///
/// `cache_write` is the 5-minute prompt-cache write rate. A 1-hour write has no rate here: it costs
/// 2x `input` (#s359), which [`TokenCounts::price_with`] applies to
/// [`TokenCounts::cache_creation_1h`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPrice {
    input: TokenRate,
    cache_write: TokenRate,
    cache_read: TokenRate,
    output: TokenRate,
}

impl ModelPrice {
    pub fn new(
        input: TokenRate,
        cache_write: TokenRate,
        cache_read: TokenRate,
        output: TokenRate,
    ) -> Result<Self, RateError> {
        if [cache_write.unit(), cache_read.unit(), output.unit()]
            .into_iter()
            .any(|unit| unit != input.unit())
        {
            return Err(RateError::MismatchedUnits);
        }
        Ok(Self {
            input,
            cache_write,
            cache_read,
            output,
        })
    }

    pub fn from_micros(unit: TokenRateUnit, amounts: [u64; 4]) -> Self {
        Self {
            input: TokenRate::from_micros(amounts[0], unit.clone()),
            cache_write: TokenRate::from_micros(amounts[1], unit.clone()),
            cache_read: TokenRate::from_micros(amounts[2], unit.clone()),
            output: TokenRate::from_micros(amounts[3], unit),
        }
    }

    pub fn input(&self) -> &TokenRate {
        &self.input
    }

    pub fn cache_write(&self) -> &TokenRate {
        &self.cache_write
    }

    pub fn cache_read(&self) -> &TokenRate {
        &self.cache_read
    }

    pub fn output(&self) -> &TokenRate {
        &self.output
    }

    pub fn unit(&self) -> &TokenRateUnit {
        self.input.unit()
    }
}

/// An exact rational price accumulated from token counts. Floating point is used only when a
/// presentation-facing compatibility API requests a decimal value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceEstimate {
    numerator: u128,
    denominator: u128,
    currency: Option<String>,
}

impl PriceEstimate {
    fn new(numerator: u128, denominator: u128, currency: Option<String>) -> Self {
        Self {
            numerator,
            denominator,
            currency,
        }
    }

    pub fn currency(&self) -> Option<&str> {
        self.currency.as_deref()
    }

    pub fn is_currency(&self, currency: &str) -> bool {
        self.currency()
            .is_some_and(|value| value.eq_ignore_ascii_case(currency))
    }

    pub fn amount(&self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }

    pub fn amount_in(&self, currency: &str) -> Option<f64> {
        self.is_currency(currency).then(|| self.amount())
    }

    pub fn checked_add(&self, other: &Self) -> Option<Self> {
        if self.currency != other.currency {
            return None;
        }
        let divisor = gcd(self.denominator, other.denominator);
        let left_factor = other.denominator / divisor;
        let right_factor = self.denominator / divisor;
        let numerator = self
            .numerator
            .checked_mul(left_factor)?
            .checked_add(other.numerator.checked_mul(right_factor)?)?;
        let denominator = self.denominator.checked_mul(left_factor)?;
        Some(Self::new(numerator, denominator, self.currency.clone()))
    }

    /// This price times `num / den`, exactly.
    fn checked_scale(&self, num: u64, den: u64) -> Option<Self> {
        Some(Self::new(
            self.numerator.checked_mul(u128::from(num))?,
            self.denominator.checked_mul(u128::from(den))?,
            self.currency.clone(),
        ))
    }
}

fn gcd(mut left: u128, mut right: u128) -> u128 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

/// Per-model overrides plus the replaceable normalization policy used for built-in lookup.
///
/// Overrides match the complete raw recorded name before normalization, folding ASCII case only.
/// This lets a host override one snapshot without accidentally repricing every alias that
/// normalizes to the same catalog key.
#[derive(Clone)]
pub struct PriceTable {
    rates: BTreeMap<String, ModelPrice>,
    normalizer: Arc<dyn ModelNormalizer>,
}

impl fmt::Debug for PriceTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PriceTable")
            .field("rates", &self.rates)
            .finish_non_exhaustive()
    }
}

impl Default for PriceTable {
    fn default() -> Self {
        Self {
            rates: BTreeMap::new(),
            normalizer: Arc::new(DefaultModelNormalizer),
        }
    }
}

impl PriceTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_normalizer(normalizer: impl ModelNormalizer + 'static) -> Self {
        Self {
            rates: BTreeMap::new(),
            normalizer: Arc::new(normalizer),
        }
    }

    /// Record one context's complete rates under the normalizer's key, returning the replaced
    /// value when present.
    ///
    /// Keyed through the SAME normalizer the catalog lookup uses, so an override and the catalog
    /// agree on what counts as one model. Keying overrides on the raw name instead made a legal
    /// spelling a silent no-op: `normalize_model_name` folds `.` to `-`, every id in
    /// `pricing.json` is dashed, and providers record the dotted form — so an override copied
    /// from the catalog missed the model it named, fell through to the catalog, and produced a
    /// plausible built-in price with no error.
    ///
    /// A non-`None` return therefore means the new entry REPLACED one the table considers the
    /// same model. Callers that accept overrides from a human should treat that as a duplicate
    /// worth reporting rather than silently keeping the last one — it is the table's own notion
    /// of identity, so it cannot drift from a caller's separate guess at one.
    pub fn set(&mut self, context: &ModelContext, price: ModelPrice) -> Option<ModelPrice> {
        self.rates.insert(self.normalizer.normalize(context), price)
    }

    /// Resolve a context through complete-name overrides, then the embedded catalog — both keyed
    /// by the configured normalizer, so any spelling the catalog accepts an override accepts too.
    /// No family fallback is performed.
    pub fn resolve(&self, context: &ModelContext) -> Option<ModelPrice> {
        let normalized = self.normalizer.normalize(context);
        self.rates
            .get(&normalized)
            .cloned()
            .or_else(|| builtin_prices().get(&normalized).cloned())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PricingCatalog {
    schema_version: u64,
    cache_write_basis: String,
    sources: BTreeMap<String, PricingSource>,
    units: BTreeMap<String, PricingUnit>,
    /// The data-residency surcharge (#s883), where the catalog states one.
    #[serde(default)]
    data_residency: Option<ResidencyRule>,
    models: Vec<PricingEntry>,
}

/// What a request that names a region pays on top of its other rates (#s883): `factor` on every
/// token class, for the listed model ids only. The fold records one region, `us`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ResidencyRule {
    inference_geo: String,
    factor: [u64; 2],
    source: String,
    note: String,
    ids: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PricingSource {
    url: String,
    queried_at: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PricingUnit {
    tokens: u64,
    #[serde(default)]
    currency: Option<String>,
}

impl PricingUnit {
    fn rate_unit(&self) -> Result<TokenRateUnit, RateError> {
        TokenRateUnit::new(self.tokens, self.currency.clone())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PricingEvidence {
    id: String,
    source: String,
    note: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PricingEntry {
    ids: Vec<String>,
    source: String,
    unit: String,
    input_micros: u64,
    cache_write_micros: u64,
    cache_read_micros: u64,
    output_micros: u64,
    #[serde(default)]
    evidence: Vec<PricingEvidence>,
    #[serde(default)]
    request_pricing: Option<RequestPolicy>,
}

/// Rational multipliers relative to standard catalog rates. None is unsupported
/// or unverified, never an assertion that the standard rate was billed.
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestPolicy {
    long_context: bool,
    /// The prompt size over which a request is long (#s47), when the CATALOG decides it: a
    /// request whose [`TokenCounts::prompt`] is strictly over this. `None` where the adapter
    /// decides it from its own record (the Codex adapter's 272K for OpenAI).
    #[serde(default)]
    long_prompt_over: Option<u64>,
    /// What a long request pays per class, relative to the standard rates. `None` is OpenAI's
    /// rule, [`OPENAI_LONG_FACTORS`].
    #[serde(default)]
    long_factors: Option<LongFactors>,
    fast: Option<[u64; 2]>,
    fast_long: Option<[u64; 2]>,
    ultrafast: Option<[u64; 2]>,
    ultrafast_long: Option<[u64; 2]>,
    flex: Option<[u64; 2]>,
    batch: Option<[u64; 2]>,
}

impl RequestPolicy {
    fn long_factors(&self) -> LongFactors {
        self.long_factors.unwrap_or(OPENAI_LONG_FACTORS)
    }
}

/// A long request's rational multiplier on each class's standard rate.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LongFactors {
    input: [u64; 2],
    cache_write: [u64; 2],
    cache_read: [u64; 2],
    output: [u64; 2],
}

impl LongFactors {
    fn classes(&self) -> [[u64; 2]; 4] {
        [self.input, self.cache_write, self.cache_read, self.output]
    }

    /// The least common multiple of the four denominators: what a price over all four classes
    /// is kept over, so it stays one exact fraction.
    fn den(&self) -> u64 {
        self.classes().iter().fold(1, |l, [_, d]| {
            let (mut a, mut b) = (l, *d);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            l / a * d
        })
    }
}

/// OpenAI's long-context rule (2026-09-28, <https://developers.openai.com/api/docs/pricing>):
/// 2x input and cache, 1.5x output. What a policy without `long_factors` follows.
const OPENAI_LONG_FACTORS: LongFactors = LongFactors {
    input: [2, 1],
    cache_write: [2, 1],
    cache_read: [2, 1],
    output: [3, 2],
};

/// The prompt size over which `model`'s requests bill at its long factors (#s47), when the
/// catalog states one: [`TokenCounts::prompt`] strictly over it. `None` for a model with no such
/// rule, and for one whose adapter judges a long request itself (OpenAI's 272K, read by the Codex
/// adapter). An adapter that records usage per request puts the tokens of such a request in
/// [`TokenCounts::long_prompt`] as well. Read through the built-in normalizer, as the catalog is.
pub fn long_prompt_over(model: &str) -> Option<u64> {
    builtin_request_policies()
        .get(&normalize_model_name(model))
        .filter(|policy| policy.long_context)
        .and_then(|policy| policy.long_prompt_over)
}

/// Does the catalog price a Fast request of this model at its own rate (#s78)? An adapter whose
/// client records the speed per request (Claude Code's `usage.speed`) asks it, so a request is
/// classed Fast only where Fast changes the price.
pub fn prices_fast(model: &str) -> bool {
    builtin_request_policies()
        .get(&normalize_model_name(model))
        .is_some_and(|policy| policy.fast.is_some())
}

/// The catalog's data-residency rule (#s883): the factor a US-only answer pays on every token
/// class, by the model ids it lists. Anthropic's pricing page ("Data residency pricing", read raw
/// 2026-12-06): for Claude 4.6 and later models, `inference_geo` "us" is 1.1x on input, output,
/// cache writes and cache reads, on Claude Haiku 5.5's over-100,000 prices too, on top of fast
/// mode and the caching multipliers; earlier models refuse the parameter and always bill standard.
fn builtin_residency() -> &'static BTreeMap<String, [u64; 2]> {
    static RESIDENCY: OnceLock<BTreeMap<String, [u64; 2]>> = OnceLock::new();
    RESIDENCY.get_or_init(|| {
        builtin_prices();
        let catalog: PricingCatalog = serde_json::from_str(PRICING_JSON).unwrap();
        catalog
            .data_residency
            .map(|rule| rule.ids.into_iter().map(|id| (id, rule.factor)).collect())
            .unwrap_or_default()
    })
}

/// `price` with the surcharge the US-only part `us` owes on top of it (#s883): `part` prices that
/// part at the rates `price` was priced at, and the residency factor less one of it is added. A
/// model the rule does not list, or no US-only part, leaves `price` as it is.
fn with_residency(
    prices: &PriceTable,
    model: &ModelContext,
    price: PriceEstimate,
    us: &UsInference,
    part: impl FnOnce(TokenCounts) -> Option<PriceEstimate>,
) -> Option<PriceEstimate> {
    if us.is_empty() {
        return Some(price);
    }
    let Some(&[num, den]) = builtin_residency().get(&prices.normalizer.normalize(model)) else {
        return Some(price);
    };
    let surcharge = part(us.counts())?.checked_scale(num.checked_sub(den)?, den)?;
    price.checked_add(&surcharge)
}

fn builtin_request_policies() -> &'static BTreeMap<String, RequestPolicy> {
    static POLICIES: OnceLock<BTreeMap<String, RequestPolicy>> = OnceLock::new();
    POLICIES.get_or_init(|| {
        // Validate policies along with prices, including nonzero denominators.
        builtin_prices();
        let catalog: PricingCatalog = serde_json::from_str(PRICING_JSON).unwrap();
        catalog
            .models
            .into_iter()
            .flat_map(|entry| {
                entry
                    .ids
                    .into_iter()
                    .filter_map(move |id| entry.request_pricing.clone().map(|policy| (id, policy)))
            })
            .collect()
    })
}

impl PricingEntry {
    fn price(&self, unit: TokenRateUnit) -> ModelPrice {
        ModelPrice::from_micros(
            unit,
            [
                self.input_micros,
                self.cache_write_micros,
                self.cache_read_micros,
                self.output_micros,
            ],
        )
    }
}

fn parse_pricing_catalog(json: &str) -> Result<BTreeMap<String, ModelPrice>, String> {
    let catalog: PricingCatalog = serde_json::from_str(json)
        .map_err(|error| format!("pricing catalog must parse: {error}"))?;
    if catalog.schema_version != 3 {
        return Err(format!(
            "unsupported pricing schema {}",
            catalog.schema_version
        ));
    }
    if catalog.cache_write_basis != "5m" {
        return Err("cache_write must be the documented 5m rate".into());
    }
    if catalog.sources.is_empty() {
        return Err("pricing catalog needs sources".into());
    }
    for (name, source) in &catalog.sources {
        if !source.url.starts_with("https://") {
            return Err(format!("pricing source {name} needs an HTTPS URL"));
        }
        if parse_ts(&source.queried_at).is_none() {
            return Err(format!("pricing source {name} needs an RFC3339 queried_at"));
        }
    }

    let mut prices = BTreeMap::new();
    for entry in catalog.models {
        if entry.ids.is_empty() {
            return Err("pricing entry must name a model".into());
        }
        if !catalog.sources.contains_key(&entry.source) {
            return Err(format!(
                "pricing entry references unknown source {}",
                entry.source
            ));
        }
        let unit = catalog
            .units
            .get(&entry.unit)
            .ok_or_else(|| format!("pricing entry references unknown unit {}", entry.unit))?
            .rate_unit()
            .map_err(|error| format!("pricing unit {} is invalid: {error}", entry.unit))?;
        let mut evidenced = std::collections::BTreeSet::new();
        for evidence in &entry.evidence {
            if !entry.ids.contains(&evidence.id) {
                return Err(format!(
                    "pricing evidence id {} is not listed in its entry",
                    evidence.id
                ));
            }
            if !catalog.sources.contains_key(&evidence.source) {
                return Err(format!(
                    "pricing evidence for {} references unknown source {}",
                    evidence.id, evidence.source
                ));
            }
            if evidence.note.trim().is_empty() {
                return Err(format!("pricing evidence for {} needs a note", evidence.id));
            }
            if !evidenced.insert(evidence.id.clone()) {
                return Err(format!("duplicate pricing evidence for {}", evidence.id));
            }
        }
        if let Some(policy) = &entry.request_pricing {
            for factor in [
                policy.fast,
                policy.fast_long,
                policy.ultrafast,
                policy.ultrafast_long,
                policy.flex,
                policy.batch,
            ]
            .into_iter()
            .flatten()
            .chain(policy.long_factors.iter().flat_map(LongFactors::classes))
            {
                if factor[0] == 0 || factor[1] == 0 || factor[0] > 100 || factor[1] > 100 {
                    return Err("request pricing factors must be in 1..=100".into());
                }
            }
            let rule = policy.long_prompt_over.is_some() || policy.long_factors.is_some();
            if rule && !policy.long_context {
                return Err("a long-prompt rule needs long_context".into());
            }
            if policy.long_prompt_over == Some(0) {
                return Err("long_prompt_over must be a positive token count".into());
            }
        }
        let price = entry.price(unit);
        for id in entry.ids {
            let normalized = normalize_model_name(&id);
            if id != normalized {
                return Err(format!("pricing id {id} must already be normalized"));
            }
            if prices.insert(id.clone(), price.clone()).is_some() {
                return Err(format!("duplicate pricing id {id}"));
            }
        }
    }
    if let Some(rule) = &catalog.data_residency {
        // The fold carries one region's tokens apart (`TokenCounts::us_inference`), so a rule for
        // any other would price nothing.
        if rule.inference_geo != "us" {
            return Err(format!(
                "data residency for {} has no tokens to price: only us is recorded",
                rule.inference_geo
            ));
        }
        let [num, den] = rule.factor;
        if num == 0 || den == 0 || num > 100 || den > 100 || num <= den {
            return Err("a data residency factor must be over 1, its terms in 1..=100".into());
        }
        if !catalog.sources.contains_key(&rule.source) {
            return Err(format!(
                "data residency references unknown source {}",
                rule.source
            ));
        }
        if rule.note.trim().is_empty() {
            return Err("data residency needs a note".into());
        }
        if rule.ids.is_empty() {
            return Err("data residency must name a model".into());
        }
        let mut listed = std::collections::BTreeSet::new();
        for id in &rule.ids {
            if !prices.contains_key(id) {
                return Err(format!("data residency names {id}, which no entry prices"));
            }
            if !listed.insert(id) {
                return Err(format!("data residency names {id} twice"));
            }
        }
    }
    Ok(prices)
}

/// The embedded catalog's text — what [`builtin_prices`] parses and [`PRICING_FINGERPRINT`] hashes.
const PRICING_JSON: &str = include_str!("../pricing.json");

/// A fingerprint of the embedded price catalog: FNV-1a over its bytes. A cache that persists
/// PRICED state — dollars, not tokens — carries it in its version, so a price added or changed in
/// `pricing.json` re-prices every entry instead of serving the old figure forever (#278: the
/// monitor's cost ledger kept Opus 5.5 sessions at a lower bound after the model was priced).
pub const PRICING_FINGERPRINT: u32 = fnv1a32(PRICING_JSON.as_bytes());

const fn fnv1a32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
}

/// Parse and validate the repository-owned default catalog once. Keeping the data in JSON makes
/// adding a model a table edit; code owns only exact arithmetic, validation, and lookup semantics.
fn builtin_prices() -> &'static BTreeMap<String, ModelPrice> {
    static PRICES: OnceLock<BTreeMap<String, ModelPrice>> = OnceLock::new();
    PRICES.get_or_init(|| {
        parse_pricing_catalog(PRICING_JSON).expect("embedded pricing.json must be valid")
    })
}

/// The model keys the embedded catalog prices, sorted: every id `pricing.json` lists, each alias
/// and dated id apart, already in the spelling a lookup compares (lower case, dots as dashes).
/// Each one prices through [`PriceTable::resolve`] on [`PriceTable::default()`] as the catalog
/// does.
///
/// The built-in catalog only: a [`PriceTable`]'s own rates ([`PriceTable::set`]) are not in it.
/// A consumer that hashes the rates it prices with can list the catalog from here rather than
/// keep a copy of its ids (#s1149, for agent-metrics#s2602); [`PRICING_FINGERPRINT`] still says
/// when the catalog changed.
pub fn builtin_model_keys() -> impl ExactSizeIterator<Item = &'static str> + Clone {
    builtin_prices().keys().map(String::as_str)
}

/// Normalize only ASCII spelling that cannot change model identity. Snapshot suffixes are not
/// removed, and Unicode lookalikes are not folded: every dated model ID and alias must be listed
/// explicitly in `pricing.json`, so an unknown name can never borrow another model's price.
fn normalize_model_name(model: &str) -> String {
    model.to_ascii_lowercase().replace('.', "-")
}

/// Exact best-effort price for a model context and its four recorded token tiers.
pub fn estimate_price(
    model: &ModelContext,
    input: u64,
    cache_creation: u64,
    cache_read: u64,
    output: u64,
) -> Option<PriceEstimate> {
    estimate_price_with(
        &PriceTable::default(),
        model,
        input,
        cache_creation,
        cache_read,
        output,
    )
}

/// [`estimate_price`] against host-supplied rates. Each tier uses its explicit exact rate; these
/// counts name no cache duration, so `cache_creation` is priced at the catalog's documented
/// 5-minute rate. A count that knows its 1-hour writes goes through [`TokenCounts::price_with`].
pub fn estimate_price_with(
    prices: &PriceTable,
    model: &ModelContext,
    input: u64,
    cache_creation: u64,
    cache_read: u64,
    output: u64,
) -> Option<PriceEstimate> {
    standard_price(
        prices,
        model,
        &TokenCounts {
            input,
            cache_creation,
            cache_read,
            output,
            ..TokenCounts::default()
        },
    )
}

/// `tokens` at the model's standard rates, its 1-hour writes at theirs. Its
/// [`long_prompt`](TokenCounts::long_prompt) subset is not read: that is the caller's.
fn standard_price(
    prices: &PriceTable,
    model: &ModelContext,
    tokens: &TokenCounts,
) -> Option<PriceEstimate> {
    let price = prices.resolve(model)?;
    let numerator = [
        (tokens.input, price.input(), 1),
        (tokens.cache_creation_5m(), price.cache_write(), 1),
        (
            tokens.cache_creation_1h,
            price.input(),
            CACHE_WRITE_1H_INPUT_MULTIPLE,
        ),
        (tokens.cache_read, price.cache_read(), 1),
        (tokens.output, price.output(), 1),
    ]
    .into_iter()
    .try_fold(0u128, |sum, (tokens, rate, multiple)| {
        let component = u128::from(tokens)
            .checked_mul(u128::from(rate.amount_micros()))?
            .checked_mul(u128::from(multiple))?;
        sum.checked_add(component)
    })?;
    let denominator =
        u128::from(price.unit().tokens()).checked_mul(u128::from(AMOUNT_MICROS_PER_UNIT))?;
    Some(PriceEstimate::new(
        numerator,
        denominator,
        price.unit().currency().map(str::to_string),
    ))
}

/// Backward-compatible USD projection from a model name. New code should use [`estimate_price`]
/// with [`ModelContext`] and keep the exact [`PriceEstimate`] until presentation.
pub fn estimate_cost(
    model: &str,
    input: u64,
    cache_creation: u64,
    cache_read: u64,
    output: u64,
) -> Option<UsdCost> {
    estimate_cost_with(
        &PriceTable::default(),
        model,
        input,
        cache_creation,
        cache_read,
        output,
    )
}

/// [`estimate_cost`] against host-supplied rates. Rates without explicit USD currency are not
/// projected into this USD-only compatibility API.
pub fn estimate_cost_with(
    prices: &PriceTable,
    model: &str,
    input: u64,
    cache_creation: u64,
    cache_read: u64,
    output: u64,
) -> Option<UsdCost> {
    estimate_price_with(
        prices,
        &ModelContext::new(model),
        input,
        cache_creation,
        cache_read,
        output,
    )
    .and_then(|price| price.amount_in("USD"))
}

/// Metrics via the reader through `adapter` — the engine-side form (the facade's
/// `parse_reader_for(agent, …)` resolves the adapter and calls this); the returned
/// [`Metrics`] shape is shared across agents.
pub fn parse_reader_with<R: std::io::BufRead>(
    adapter: &dyn crate::adapter::TranscriptAdapter,
    mut reader: R,
) -> Metrics {
    adapter.parse_reader(&mut reader)
}

pub fn human_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.1}B", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

fn human_dur(secs: i64) -> String {
    if secs <= 0 {
        return "—".into();
    }
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    if h > 0 {
        format!("{h}h{m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{secs}s")
    }
}

/// "claude-opus-4-8" -> "opus4.8". Non-Claude models (e.g. Codex "gpt-5.6") are
/// shown verbatim.
pub fn short_model(model: &str) -> String {
    if !model.starts_with("claude-") {
        return model.to_string();
    }
    let model = model.split('[').next().unwrap_or(model);
    let model = match model.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|c| c.is_ascii_digit()) => base,
        _ => model,
    };
    footer_short_model(model)
}

// Preserve the TUI footer's established text while answer-speed rows merge model variants.
fn footer_short_model(model: &str) -> String {
    if !model.starts_with("claude-") {
        return model.to_string();
    }
    let m = model.strip_prefix("claude-").unwrap_or(model);
    let mut parts = m.split('-');
    let name = parts.next().unwrap_or(m);
    let ver: Vec<&str> = parts
        .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
        .collect();
    if ver.is_empty() {
        name.to_string()
    } else {
        format!("{name}{}", ver.join("."))
    }
}

fn rate_limit_label(window: &RateLimitWindow) -> String {
    let span = match window.window_minutes {
        minutes if minutes % 10_080 == 0 => format!("{}w", minutes / 10_080),
        minutes if minutes % 1_440 == 0 => format!("{}d", minutes / 1_440),
        minutes if minutes % 60 == 0 => format!("{}h", minutes / 60),
        minutes => format!("{minutes}m"),
    };
    format!("{span} {:.0}% used", window.used_percent)
}

impl Metrics {
    /// Compact one-line footer text.
    /// Footer metric parts as `(text, shed_priority)` — the viewer's fit-and-shed drops
    /// the highest priority first when the footer can't fit its width. Order matches the
    /// spec: cached(1) → model(3) → in(4) → out(5) → duration(6) → cost(7). (`%`, at
    /// priority 2, is scroll-derived and added by the view.)
    pub fn footer_segments(&self) -> Vec<(String, u8)> {
        let mut segs = Vec::new();
        // Compactions shed FIRST — the newest and most niche segment, so a narrow terminal
        // loses it before anything that was already there. (`min_by_key` picks the first
        // segment at the lowest priority, so sharing `1` with `cached` and sitting ahead of
        // it in the vec is what puts it first in line.)
        if let Some(seg) = self.compaction_label() {
            segs.push((seg, 1));
        }
        if let Some(left) = self.context_left_percent() {
            segs.push((format!("{left}% context left"), 2));
        }
        let cached = self.cache_creation_tokens + self.cache_read_tokens;
        if cached > 0 {
            segs.push((format!("{} cached", human_tokens(cached)), 1));
        }
        if !self.model.is_empty() {
            segs.push((self.model_label(), 3));
        }
        if let Some(effort) = &self.runtime.reasoning_effort {
            segs.push((format!("{effort} effort"), 3));
        }
        segs.push((format!("{} in", human_tokens(self.input_tokens)), 4));
        segs.push((format!("{} out", human_tokens(self.output_tokens)), 5));
        if self.duration_secs > 0 {
            segs.push((human_dur(self.duration_secs), 6));
        }
        if let Some(label) = self.cost_display_label() {
            segs.push((label, 7));
        }
        if let Some(label) = self.credits_label() {
            segs.push((label, 7));
        }
        if let Some(primary) = self
            .runtime
            .rate_limits
            .as_ref()
            .and_then(|limits| limits.primary.as_ref())
        {
            segs.push((rate_limit_label(primary), 8));
        }
        segs
    }

    /// Percentage of the recorded model context still available at the latest usage snapshot:
    /// from the window and the tokens used where both are recorded, else from the share in use
    /// where the transcript records that instead (#s950), rounded as the token path rounds (the
    /// used percent down, so the left percent up).
    pub fn context_left_percent(&self) -> Option<u64> {
        let tokens = (|| {
            let window = self.runtime.context_window_tokens?;
            let used = self.runtime.context_used_tokens?;
            (window > 0).then(|| {
                100_u64
                    .saturating_sub(used.saturating_mul(100) / window)
                    .min(100)
            })
        })();
        tokens.or_else(|| {
            let ratio = self.runtime.context_used_ratio?;
            if !ratio.is_finite() {
                return None;
            }
            // A hair above the floor, so a share stored as 0.29 (28.999… in binary) reads 29%
            // used, as 29 tokens of 100 do.
            let used = (ratio.clamp(0.0, 1.0) * 100.0 + 1e-9).floor() as u64;
            Some(100_u64.saturating_sub(used))
        })
    }

    /// The model for a ONE-LINE footer. With several models in play a single name beside a
    /// summed cost would misread as "this cost, at this rate", so a `+N` says how many others
    /// contributed (#104). Neither surface has room for a per-model breakdown; this is the
    /// smallest honest signal.
    /// `~$x` when every model that produced tokens is priced; `≥$x` when some is not, so an
    /// estimate covering part of a session never reads as the whole of it. One character.
    pub fn cost_label(&self, c: UsdCost) -> String {
        if self.cost_partial {
            format!("≥${c:.2}")
        } else {
            format!("~${c:.2}")
        }
    }

    fn cost_display_label(&self) -> Option<String> {
        self.cost_usd
            .map(|cost| self.cost_label(cost))
            .or_else(|| self.cost_partial.then(|| "unpriced".to_string()))
    }

    /// How many times this session's context was compacted, and how many tokens that
    /// dropped in total — read from the [`extra`](Self::extra) bag an adapter folded (#108).
    /// `(0, 0)` for an agent that reports none, or a session that never compacted.
    pub fn compactions(&self) -> (u64, u64) {
        let get = |k: &str| self.extra.get(k).copied().unwrap_or(0);
        (get("compactions"), get("compact_dropped"))
    }

    /// Credits this session consumed, from the reserved `credits_micro` extra key
    /// (micro-credits, so the u64 bag can carry a fractional figure exactly enough).
    /// `None` for an agent that bills in tokens/USD instead — the footer then keeps
    /// its existing shape. Qoder's accumulator is the first writer: its usage carries
    /// `credits` while its token counts are zero, so credits are the NATIVE cost figure
    /// — [`cost_usd`](Self::cost_usd) is derived from them at [`USD_PER_CREDIT`], and the
    /// footer shows both (`~$0.02 · ~2.00 credits`) rather than asking a reader to trust
    /// the conversion blind.
    pub fn credits(&self) -> Option<f64> {
        self.extra.get("credits_micro").map(|&c| c as f64 / 1e6)
    }

    /// The footer's credits segment (`~12.16 credits`), or `None` when the agent
    /// reports none. `~` because per-line rounding to micro-credits makes it an
    /// estimate, exactly like the USD figure it stands in for.
    pub fn credits_label(&self) -> Option<String> {
        self.credits().map(|c| format!("~{c:.2} credits"))
    }

    /// The footer's compaction segment (`3× compacted, 1.3M dropped`), or `None` when the
    /// session never compacted. Long sessions are *defined* by their compactions — without
    /// this the footer's token totals look inexplicably large beside a short-looking replay.
    pub fn compaction_label(&self) -> Option<String> {
        let (n, dropped) = self.compactions();
        if n == 0 {
            return None;
        }
        Some(if dropped > 0 {
            format!("{n}× compacted, {} dropped", human_tokens(dropped))
        } else {
            format!("{n}× compacted")
        })
    }

    pub fn model_label(&self) -> String {
        let short = footer_short_model(&self.model);
        match self.per_model.len() {
            0 | 1 => short,
            n => format!("{short}+{}", n - 1),
        }
    }

    pub fn footer(&self) -> String {
        let model = if self.model.is_empty() {
            String::new()
        } else {
            format!("{} · ", self.model_label())
        };
        let cost = self
            .cost_display_label()
            .map(|label| format!(" · {label}"))
            .unwrap_or_default();
        let credits = self
            .credits_label()
            .map(|label| format!(" · {label}"))
            .unwrap_or_default();
        // Show the cache tier only when there is one — cache-less transcripts keep
        // the plain "in / out" shape.
        let cached = self.cache_creation_tokens + self.cache_read_tokens;
        let cached = if cached > 0 {
            format!("{} cached · ", human_tokens(cached))
        } else {
            String::new()
        };
        // Only sessions that actually compacted carry the segment, so an ordinary footer
        // keeps its existing shape exactly.
        let compacted = self
            .compaction_label()
            .map(|s| format!(" · {s}"))
            .unwrap_or_default();
        let diagnostics = self
            .diagnostics_label()
            .map(|label| format!(" · {label}"))
            .unwrap_or_default();
        format!(
            "{model}{} in · {cached}{} out · {}{cost}{credits}{compacted}{diagnostics}",
            human_tokens(self.input_tokens),
            human_tokens(self.output_tokens),
            human_dur(self.duration_secs),
        )
    }

    fn diagnostics_label(&self) -> Option<String> {
        let skipped = self.extra.get("malformed_lines").copied().unwrap_or(0)
            + self.extra.get("unsupported_items").copied().unwrap_or(0);
        (skipped > 0).then(|| format!("⚠ {skipped} skipped"))
    }
}

#[cfg(test)]
mod price_tests {
    use super::*;

    fn p(input: &str, cache_write: &str, cache_read: &str, output: &str) -> ModelPrice {
        let unit = TokenRateUnit::usd_per_million_tokens();
        ModelPrice::new(
            TokenRate::from_decimal(input, unit.clone()).unwrap(),
            TokenRate::from_decimal(cache_write, unit.clone()).unwrap(),
            TokenRate::from_decimal(cache_read, unit.clone()).unwrap(),
            TokenRate::from_decimal(output, unit).unwrap(),
        )
        .unwrap()
    }

    fn resolve(table: &PriceTable, model: &str) -> Option<ModelPrice> {
        table.resolve(&ModelContext::new(model))
    }

    fn mutated_gpt_alias_evidence(mutate: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut document: serde_json::Value =
            serde_json::from_str(include_str!("../pricing.json")).unwrap();
        let row = document["models"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| {
                row["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|id| id == "gpt-5-6")
            })
            .unwrap();
        mutate(&mut row["evidence"]);
        serde_json::to_string(&document).unwrap()
    }

    #[test]
    fn catalog_records_exact_alias_evidence() {
        let catalog: PricingCatalog =
            serde_json::from_str(include_str!("../pricing.json")).unwrap();
        let evidence_for = |id: &str| {
            catalog
                .models
                .iter()
                .flat_map(|entry| &entry.evidence)
                .find(|evidence| evidence.id == id)
                .map(|evidence| evidence.source.as_str())
        };
        assert_eq!(evidence_for("gpt-5-6"), Some("openai_gpt_5_6_sol_alias"));
        assert_eq!(evidence_for("gpt-daybreak-blue-latest"), Some("openai"));
        assert_eq!(evidence_for("gpt-daybreak-red-latest"), Some("openai"));
        assert_eq!(
            evidence_for("us-anthropic-claude-opus-4-20250514-v1:0"),
            Some("aws_bedrock_opus_4_snapshot")
        );
    }

    #[test]
    fn evidence_for_an_unlisted_alias_is_rejected() {
        let json = mutated_gpt_alias_evidence(|evidence| {
            evidence[0]["id"] = serde_json::json!("gpt-5-6-codex");
        });
        assert!(parse_pricing_catalog(&json)
            .unwrap_err()
            .contains("is not listed in its entry"));
    }

    #[test]
    fn evidence_with_an_unknown_source_is_rejected() {
        let json = mutated_gpt_alias_evidence(|evidence| {
            evidence[0]["source"] = serde_json::json!("missing-source");
        });
        assert!(parse_pricing_catalog(&json)
            .unwrap_err()
            .contains("references unknown source"));
    }

    #[test]
    fn evidence_without_a_rationale_is_rejected() {
        let json = mutated_gpt_alias_evidence(|evidence| {
            evidence[0]["note"] = serde_json::json!("  ");
        });
        assert!(parse_pricing_catalog(&json)
            .unwrap_err()
            .contains("needs a note"));
    }

    #[test]
    fn duplicate_evidence_for_one_alias_is_rejected() {
        let json = mutated_gpt_alias_evidence(|evidence| {
            let duplicate = evidence[0].clone();
            evidence.as_array_mut().unwrap().push(duplicate);
        });
        assert!(parse_pricing_catalog(&json)
            .unwrap_err()
            .contains("duplicate pricing evidence"));
    }

    /// Pins all four billing tiers where vendor/model families differ. Anthropic's and OpenAI's
    /// tables were queried 2026-09-09 and re-read since (OpenAI's on 2026-09-25, #279, when its
    /// flagship table began publishing cache-WRITE rates above input), Google's on 2026-11-25
    /// (#s713) and again on 2026-11-27 (#s739); `pricing.json` records the exact query timestamps
    /// and source URLs.
    #[test]
    fn prices_match_the_published_tables() {
        for (model, want) in [
            ("claude-fable-5-2", p("8", "10", "0.2", "40")),
            ("claude-mythos-5-2", p("8", "10", "0.2", "40")),
            ("claude-fable-5-1", p("10", "12.5", "0.25", "50")),
            ("claude-mythos-5", p("10", "12.5", "1", "50")),
            ("claude-opus-5-6", p("4", "5", "0.2", "20")),
            ("claude-opus-5.6", p("4", "5", "0.2", "20")),
            ("claude-opus-5-5", p("4", "5", "0.2", "20")),
            ("claude-opus-5.5", p("4", "5", "0.2", "20")),
            ("claude-opus-5", p("5", "6.25", "0.5", "25")),
            ("claude-opus-4-8", p("5", "6.25", "0.5", "25")),
            ("claude-opus-4-1-20250805", p("15", "18.75", "1.5", "75")),
            (
                "us.anthropic.claude-opus-4-20250514-v1:0",
                p("15", "18.75", "1.5", "75"),
            ),
            ("claude-sonnet-5", p("2", "2.5", "0.2", "10")),
            ("claude-sonnet-5-6", p("2", "2.5", "0.1", "10")),
            ("claude-sonnet-5.6", p("2", "2.5", "0.1", "10")),
            ("claude-sonnet-5-5", p("2", "2.5", "0.1", "10")),
            ("claude-sonnet-5.5", p("2", "2.5", "0.1", "10")),
            // The standard rates; over 100,000 prompt tokens 5x (#s47, `long_prompt_tests`).
            ("claude-haiku-5-5", p("0.1", "0.125", "0.01", "0.5")),
            ("claude-haiku-5.5", p("0.1", "0.125", "0.01", "0.5")),
            ("claude-sonnet-4-6", p("3", "3.75", "0.3", "15")),
            ("claude-3-7-sonnet-20250219", p("3", "3.75", "0.3", "15")),
            ("claude-haiku-4-5-20251001", p("1", "1.25", "0.1", "5")),
            ("claude-haiku-3-5", p("0.8", "1", "0.08", "4")),
            ("claude-3-5-haiku-20241022", p("0.8", "1", "0.08", "4")),
            ("claude-3-haiku-20240307", p("0.25", "0.3", "0.03", "1.25")),
            // #s713: the 2026 rate (it doubles from 2027-01-01); a thinking level is the model's.
            ("gemini-3.8-flash", p("0.75", "0.75", "0.075", "3.75")),
            (
                "gemini-3.8-flash-medium",
                p("0.75", "0.75", "0.075", "3.75"),
            ),
            ("gemini-3.8-flash-high", p("0.75", "0.75", "0.075", "3.75")),
            ("gemini-4-neon-high", p("3", "3", "0.15", "15")),
            ("gemini-4-neon-xhigh", p("3", "3", "0.15", "15")),
            ("gemini-4-hydrogen-low", p("1.5", "1.5", "0.075", "7.5")),
            // #s729: Carbon and Argon at the rate the page prints from 2026-12-01.
            ("gemini-4-carbon-medium", p("4", "4", "0.2", "20")),
            ("gemini-4-argon-high", p("4", "4", "0.2", "20")),
            // #s739: Gemini 3.6 Flash at 3.8 Flash's 2026 rate; Gemini 3.1 Pro (High) by name at
            // the preview's rate under 200,000 prompt tokens (`long_prompt_over`, below).
            ("gemini-3.6-flash", p("0.75", "0.75", "0.075", "3.75")),
            (
                "gemini-3.6-flash-medium",
                p("0.75", "0.75", "0.075", "3.75"),
            ),
            ("gemini-3.6-flash-high", p("0.75", "0.75", "0.075", "3.75")),
            ("gemini-3.1-pro-preview", p("2", "2", "0.2", "12")),
            ("gemini-3.1-pro-high", p("2", "2", "0.2", "12")),
            ("gpt-6-astra", p("10", "12.5", "1", "50")),
            ("gpt-6-sol", p("2", "2.5", "0.2", "10")),
            ("gpt-6.1-sol", p("2", "2.5", "0.1", "10")),
            ("gpt-6.1-terra", p("1", "1.25", "0.05", "5")),
            ("gpt-6-1-terra", p("1", "1.25", "0.05", "5")),
            // Priced before first use (#s572, the page's props read raw 2026-11-18).
            ("gpt-6.2-astra", p("8", "10", "0.4", "40")),
            ("gpt-6-2-sol", p("2", "2.5", "0.1", "10")),
            ("gpt-6-luna", p("0.1", "0.125", "0.01", "0.5")),
            // The promotion ended 2026-11-30 (#s721, the pages read 2026-12-01).
            ("gpt-5.6-sol", p("5", "6.25", "0.5", "30")),
            ("gpt-5.6", p("5", "6.25", "0.5", "30")),
            ("gpt-daybreak-blue-latest", p("5", "6.25", "0.5", "30")),
            ("gpt-5-6-terra", p("2", "2.5", "0.2", "12")),
            ("gpt-5.6-luna", p("0.2", "0.25", "0.02", "1.2")),
            // Priced before first use (#s379): the Cyber table's 30m write is the write rate.
            ("gpt-6-cyber", p("20", "25", "2", "100")),
            // Priced before first use (#s1166), as Codex writes the id and as the catalog does.
            ("gpt-6.2-cyber", p("40", "50", "2", "200")),
            ("gpt-6-2-cyber", p("40", "50", "2", "200")),
            ("gpt-5.6-cyber", p("12.5", "15.625", "1.25", "75")),
            ("gpt-daybreak-red-latest", p("12.5", "15.625", "1.25", "75")),
            // Listed with no cache-write rate, so it no longer shares gpt-5.6-cyber's row. The
            // page prints it as gpt-5.5-cyber-preview since at least 2026-11-10 (#s453); the old
            // name keeps its rates.
            ("gpt-5.5-cyber-preview", p("12.5", "12.5", "1.25", "75")),
            ("gpt-5.5-cyber", p("12.5", "12.5", "1.25", "75")),
            // Delisted by 2026-09-25, kept at the rate listed when the catalog was built.
            ("gpt-5.1-codex-max", p("1.25", "1.25", "0.125", "10")),
            ("gpt-5.5", p("5", "5", "0.5", "30")),
            ("gpt-5.4-mini", p("0.75", "0.75", "0.075", "4.5")),
            ("gpt-5.3-codex", p("1.75", "1.75", "0.175", "14")),
            ("gpt-5.2", p("1.75", "1.75", "0.175", "14")),
            ("gpt-5-2025-08-07", p("1.25", "1.25", "0.125", "10")),
            ("gpt-5-mini", p("0.25", "0.25", "0.025", "2")),
            ("gpt-5.1-codex-mini", p("0.25", "0.25", "0.025", "2")),
            ("gpt-5-nano", p("0.05", "0.05", "0.005", "0.4")),
            // Model Studio's Beijing / global tier, published in USD (read raw 2026-11-23).
            ("qwen4-max", p("1.413", "1.767", "0.071", "4.24")),
        ] {
            assert_eq!(resolve(&PriceTable::new(), model), Some(want), "{model}");
        }
    }

    /// Lookup normalizes only case and separator spelling. It never removes snapshot dates or lets
    /// an unlisted family member borrow a plausible sibling's price.
    #[test]
    fn lookup_is_normalized_but_exact() {
        assert_eq!(
            resolve(&PriceTable::new(), "GPT-5.6-SOL"),
            Some(p("5", "6.25", "0.5", "30"))
        );
        for model in [
            "some-unknown-model",
            "gpt-5.4-cyber",
            "gpt-5.6-mini",
            "gpt-5.6-codex",
            "gpt-5.5-pro",
            "gpt-5.4-pro",
            "gpt-5.2-pro",
            "gpt-5-pro",
            "codex",
            "gpt-7-astra",
            "gpt-5.4-sol",
            "gpt-5.6-sol-preview",
            "gpt-6-some-unannounced-tier",
            "GPT-5.6-SOL-20260908",
            "gpt-5.6-sol-2026-09-08",
            "gpt-5-2099-01-01",
            "claude-haiKu-4-5",
            "gpt-5.6-sol-99999999",
            "gpt-5.6-sol-20260230",
            "gpt-5.6-sol-2026-13-01",
            "us.anthropic.claude-opus-6-20260901-v1:0",
            "gemini-4-argon-low",
            "gemini-4-carbon-xhigh",
            // #s739, unpriced by decision. Gemini 3.7 Flash has no published price (Google's
            // pricing page and model list name no 3.7 model). The deprecations page (read raw
            // 2026-12-18T03:04Z, #s1110) does list gemini-3.7-flash: released August 13, 2026, no
            // longer in AI Studio, its endpoint routing API requests to gemini-3.8-flash. Routing
            // without a stated rate does not settle the price: the same page names the rate a
            // routed request bills at where it means one (gemini-4-argon at Gemini 4 Carbon rates,
            // gemini-2.5-pro at Gemini 3.8 Flash rates, gemini-2.5-flash at Gemini 3.5 Flash-Lite
            // rates) and names none for gemini-3.7-flash, nor for gemini-3.5-flash, which it routes
            // to gemini-3.6-flash the same way, so a lower bound stays more honest than a guess.
            // Orchestrator pairs a planner with
            // an executor inside one response (Antigravity's models page), so no single rate is
            // right, and no transcript yet shows what a step under it records. The two -low ids
            // are in the CLI's binary, not in `agy models`, as Argon's -low is.
            "gemini-3.7-flash-high",
            "gemini-3.7-flash-medium",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator-argon",
            "gemini-3.6-flash-low",
            "gemini-3.1-pro-low",
        ] {
            assert_eq!(resolve(&PriceTable::new(), model), None, "{model}");
        }
    }

    /// #s1031: gpt-6.3-astra, priced before first use from the pricing page's props and its model
    /// page (read raw 2026-12-12T17:47Z). Codex records the request id with dots, which lookup
    /// spells as the catalog's dashes, and it reaches a row of its own: Standard $8 / $10 30m
    /// write / $0.40 cached / $40, over 272K the page's long rule, Fast 2x and Batch half. The
    /// page prints no Flex row (the model does not support Flex processing) and no Ultrafast row
    /// (its model page says it does not support Ultrafast mode), so either prices at Standard as
    /// an estimate. It cannot share gpt-6-2-astra's row, whose rates match but which carries
    /// Ultrafast at 3x.
    #[test]
    fn gpt_6_3_astra_prices_through_its_own_row_as_codex_writes_it() {
        let table = PriceTable::new();
        assert_eq!(
            resolve(&table, "gpt-6.3-astra"),
            Some(p("8", "10", "0.4", "40"))
        );
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let short = 8.0 + 10.0 + 0.4 + 40.0;
        let long = 16.0 + 20.0 + 0.8 + 60.0;
        for (is_long, standard) in [(false, short), (true, long)] {
            for (tier, factor, estimate) in [
                (ServiceTier::Standard, 1.0, false),
                (ServiceTier::Fast, 2.0, false),
                (ServiceTier::Batch, 0.5, false),
                (ServiceTier::Flex, 1.0, true),
                (ServiceTier::from_recorded("ultrafast"), 1.0, true),
            ] {
                let context = RequestPricing {
                    tier,
                    long_context: Some(is_long),
                    tier_confirmed: true,
                };
                let (cost, estimated) = context.cost_with(&table, "gpt-6.3-astra", tokens);
                assert!(
                    (cost.unwrap() - standard * factor).abs() < 1e-9,
                    "{tier:?} long={is_long}: {cost:?}"
                );
                assert_eq!(estimated, estimate, "{tier:?} long={is_long}");
            }
        }
    }

    /// #s1116: gemini-helium, priced before first use from Google's pricing page (read raw
    /// 2026-12-18T20:10Z, released that day): Standard paid tier $1.50 input, $0.075 context
    /// caching, $7.50 output, no cache-write rate, so writes price at input as on every Gemini
    /// row. The model id and the four thinking levels `agy models` lists all reach it; no other
    /// name does, since lookup is normalized but exact (`lookup_is_normalized_but_exact`).
    #[test]
    fn gemini_helium_prices_by_its_api_id_and_each_agy_thinking_level() {
        let table = PriceTable::new();
        for model in [
            "gemini-helium",
            "gemini-helium-low",
            "gemini-helium-medium",
            "gemini-helium-high",
            "gemini-helium-xhigh",
        ] {
            assert_eq!(
                resolve(&table, model),
                Some(p("1.5", "1.5", "0.075", "7.5")),
                "{model}"
            );
        }
        for model in ["gemini-4-helium", "gemini-helium-max"] {
            assert_eq!(resolve(&table, model), None, "{model}");
        }
    }

    /// #s1156: Claude Opus 5.6 and Claude Sonnet 5.6, priced before first use from the pricing
    /// page (read raw 2026-12-21T21:28Z, its markdown copy and its HTML): Opus 5.6 $4 input / $5
    /// 5m write / $0.20 cache hit / $20 output, Sonnet 5.6 $2 / $2.50 / $0.10 / $10, Batch half on
    /// both. The fast mode table lists Opus 5.6 at $8 / $40, 2x (on Claude Models on Google Cloud,
    /// Anthropic managed), so a fast request on it prices at 2x as Opus 5.5's does. Sonnet 5.6 is
    /// not in that table, so a fast request on it, as a Flex one on either, prices at Standard as
    /// an estimate. Each takes a row of its own: Opus 5.5's fast platforms differ from Opus 5.6's,
    /// and Sonnet 5.5's row has no request rule, so Batch there would be an estimate.
    #[test]
    fn claude_opus_5_6_and_sonnet_5_6_price_at_their_published_rates() {
        let table = PriceTable::new();
        assert_eq!(
            resolve(&table, "claude-opus-5-6"),
            Some(p("4", "5", "0.2", "20"))
        );
        assert_eq!(
            resolve(&table, "claude-sonnet-5-6"),
            Some(p("2", "2.5", "0.1", "10"))
        );
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        for (model, standard, fast) in [
            ("claude-opus-5-6", 4.0 + 5.0 + 0.2 + 20.0, Some(2.0)),
            ("claude-sonnet-5-6", 2.0 + 2.5 + 0.1 + 10.0, None),
        ] {
            for (tier, factor, estimate) in [
                (ServiceTier::Standard, 1.0, false),
                (ServiceTier::Fast, fast.unwrap_or(1.0), fast.is_none()),
                (ServiceTier::Batch, 0.5, false),
                (ServiceTier::Flex, 1.0, true),
            ] {
                let context = RequestPricing {
                    tier,
                    long_context: None,
                    tier_confirmed: true,
                };
                let (cost, estimated) = context.cost_with(&table, model, tokens);
                assert!(
                    (cost.unwrap() - standard * factor).abs() < 1e-9,
                    "{model} {tier:?}: {cost:?}"
                );
                assert_eq!(estimated, estimate, "{model} {tier:?}");
            }
        }
    }

    #[test]
    fn zero_token_model_buckets_have_no_cost_state() {
        let per_model = BTreeMap::from([
            ("gpt-5-6".to_string(), TokenCounts::default()),
            ("unknown-model".to_string(), TokenCounts::default()),
        ]);
        assert_eq!(total_cost(&per_model), (None, false));
    }

    /// The four independent columns must all reach the formula; otherwise Claude's exceptional
    /// Fable/Mythos 5.1 cache-read discount is lost behind a universal multiplier.
    #[test]
    fn cost_uses_each_catalog_rate() {
        assert_eq!(
            estimate_cost(
                "claude-fable-5-1",
                1_000_000,
                1_000_000,
                1_000_000,
                1_000_000
            ),
            Some(72.75)
        );
        // Opus 5.5 (#278): its cache read is 0.05x input ($0.20 against $4), where a derived 0.1x
        // would bill $0.40 — the catalog's explicit column is the one that must reach the formula.
        assert_eq!(
            estimate_cost(
                "claude-opus-5-5",
                1_000_000,
                1_000_000,
                1_000_000,
                1_000_000
            ),
            Some(29.2)
        );
        assert_eq!(
            estimate_cost("claude-opus-5-5", 0, 0, 1_000_000, 0),
            Some(0.2)
        );
    }

    /// The override must be inert until used. This keeps every caller that passes an empty table
    /// on the built-in catalog path.
    #[test]
    fn an_empty_table_is_the_builtin_table() {
        let empty = PriceTable::new();
        assert_eq!(resolve(&empty, "anything"), None);
        for model in ["claude-fable-5", "gpt-6-astra", "gpt-5.4-cyber", "unknown"] {
            assert_eq!(
                estimate_cost_with(&empty, model, 1_000, 2_000, 3_000, 4_000),
                estimate_cost(model, 1_000, 2_000, 3_000, 4_000),
                "{model}"
            );
        }
    }

    #[test]
    fn a_named_model_takes_the_hosts_complete_rate() {
        let custom = p("3", "4", "0.5", "6");
        let mut table = PriceTable::new();
        assert_eq!(
            table.set(&ModelContext::new("gpt-6-astra"), custom.clone()),
            None
        );
        assert_eq!(resolve(&table, "gpt-6-astra"), Some(custom));
        assert_eq!(
            estimate_cost_with(
                &table,
                "gpt-6-astra",
                1_000_000,
                1_000_000,
                1_000_000,
                1_000_000
            ),
            Some(13.5)
        );
        assert_eq!(
            resolve(&table, "gpt-5-mini"),
            Some(p("0.25", "0.25", "0.025", "2"))
        );
    }

    /// An override written in the catalog's own spelling must reach a model recorded with the
    /// other separator.
    ///
    /// `normalize_model_name` folds `.` to `-`, so the catalog treats `gpt-5.6-sol` and
    /// `gpt-5-6-sol` as one model. The override lookup used to fold case only, so the two
    /// spellings were different keys there — and every one of the 55 ids in `pricing.json` is
    /// dashed, while providers record the dotted form. A user copying the id they can actually
    /// see wrote an override that matched nothing, fell through to the catalog, and produced a
    /// plausible built-in price with no error and no warning.
    #[test]
    fn an_override_reaches_a_model_recorded_with_the_other_separator() {
        let custom = p("999", "999", "999", "999");
        let mut table = PriceTable::new();

        // The spelling `pricing.json` holds — the only one a user can copy from the catalog.
        table.set(&ModelContext::new("gpt-5-6-sol"), custom.clone());

        // The spelling the provider actually records.
        assert_eq!(resolve(&table, "gpt-5.6-sol"), Some(custom.clone()));
        // And the spelling as written still resolves to itself.
        assert_eq!(resolve(&table, "gpt-5-6-sol"), Some(custom));
    }

    /// The reverse spelling, so neither direction is the special case.
    #[test]
    fn an_override_written_with_a_dot_reaches_the_dashed_catalog_spelling() {
        let custom = p("777", "777", "777", "777");
        let mut table = PriceTable::new();
        table.set(&ModelContext::new("gpt-5.6-sol"), custom.clone());
        assert_eq!(resolve(&table, "gpt-5-6-sol"), Some(custom.clone()));
        assert_eq!(resolve(&table, "gpt-5.6-sol"), Some(custom));
    }

    #[test]
    fn override_matching_is_exact_but_case_insensitive() {
        let custom = p("99", "98", "97", "96");
        let mut table = PriceTable::new();
        assert_eq!(table.set(&ModelContext::new("GPT-5"), custom.clone()), None);
        assert_eq!(resolve(&table, "gpt-5"), Some(custom.clone()));
        assert_eq!(resolve(&table, "GpT-5"), Some(custom));
        assert_eq!(
            resolve(&table, "gpt-5-mini"),
            Some(p("0.25", "0.25", "0.025", "2"))
        );
    }

    /// Pricing a model the built-in catalog misses both adds it to the sum and clears the `≥`.
    #[test]
    fn an_override_can_close_the_lower_bound_gap() {
        let tokens = TokenCounts {
            input: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let per_model = BTreeMap::from([("gpt-5.4-cyber".to_string(), tokens)]);
        assert_eq!(total_cost(&per_model), (None, true));

        let mut table = PriceTable::new();
        assert_eq!(
            table.set(
                &ModelContext::new("gpt-5.4-cyber"),
                p("12.5", "12.5", "1.25", "75")
            ),
            None
        );
        assert_eq!(total_cost_with(&table, &per_model), (Some(87.5), false));
        assert_eq!(tokens.cost_with(&table, "gpt-5.4-cyber"), Some(87.5));
    }

    #[test]
    fn sum_overflow_preserves_the_known_lower_bound() {
        let unit = TokenRateUnit::new(1, Some("USD".into())).unwrap();
        let price = ModelPrice::from_micros(unit, [u64::MAX, 0, 0, 0]);
        let mut table = PriceTable::new();
        for model in ["overflow-a", "overflow-b"] {
            table.set(&ModelContext::new(model), price.clone());
        }
        let tokens = TokenCounts {
            input: u64::MAX,
            ..Default::default()
        };
        let per_model = BTreeMap::from([
            ("overflow-a".to_string(), tokens),
            ("overflow-b".to_string(), tokens),
        ]);

        let one_known = (u128::from(u64::MAX) * u128::from(u64::MAX)) as f64 / 1_000_000.0;
        assert_eq!(total_cost_with(&table, &per_model), (Some(one_known), true));
    }

    #[test]
    fn decimals_are_exact_and_invalid_values_are_rejected() {
        let unit = TokenRateUnit::usd_per_million_tokens();
        for (value, micros) in [("0.075", 75_000), ("0.025", 25_000), ("0.005", 5_000)] {
            assert_eq!(
                TokenRate::from_decimal(value, unit.clone())
                    .unwrap()
                    .amount_micros(),
                micros,
                "{value}"
            );
        }
        for value in ["-1", "+1", "1e-3", "", ".5", "1.2.3"] {
            assert_eq!(
                TokenRate::from_decimal(value, unit.clone()),
                Err(RateError::InvalidDecimal),
                "{value}"
            );
        }
        assert_eq!(
            TokenRate::from_decimal("0.0000001", unit),
            Err(RateError::TooManyDecimalPlaces)
        );
    }

    #[test]
    fn units_are_required_and_four_tiers_must_agree() {
        assert_eq!(
            TokenRateUnit::new(0, Some("USD".into())),
            Err(RateError::ZeroTokenUnit)
        );
        for currency in ["", "   ", "US D"] {
            assert_eq!(
                TokenRateUnit::new(1_000_000, Some(currency.into())),
                Err(RateError::EmptyCurrency),
                "{currency:?}"
            );
        }

        let usd = TokenRateUnit::usd_per_million_tokens();
        let credits = TokenRateUnit::new(1_000_000, None).unwrap();
        assert_eq!(
            ModelPrice::new(
                TokenRate::from_micros(1, usd.clone()),
                TokenRate::from_micros(1, usd.clone()),
                TokenRate::from_micros(1, credits),
                TokenRate::from_micros(1, usd),
            ),
            Err(RateError::MismatchedUnits)
        );
    }

    #[test]
    fn currency_is_optional_but_legacy_cost_is_usd_only() {
        let unit = TokenRateUnit::new(1_000, None).unwrap();
        let price = ModelPrice::from_micros(unit, [250_000, 250_000, 25_000, 2_000_000]);
        let context = ModelContext::new("local-model");
        let mut table = PriceTable::new();
        table.set(&context, price);

        let estimate = estimate_price_with(&table, &context, 1_000, 0, 0, 0).unwrap();
        assert_eq!(estimate.currency(), None);
        assert_eq!(estimate.amount(), 0.25);
        assert_eq!(
            estimate_cost_with(&table, "local-model", 1_000, 0, 0, 0),
            None
        );
        assert_eq!(
            total_cost_with(
                &table,
                &BTreeMap::from([(
                    "local-model".to_string(),
                    TokenCounts {
                        input: 1_000,
                        ..Default::default()
                    }
                )])
            ),
            (None, true)
        );
    }

    #[test]
    fn normalizer_is_replaceable_but_raw_override_wins() {
        struct AliasNormalizer;
        impl ModelNormalizer for AliasNormalizer {
            fn normalize(&self, context: &ModelContext) -> String {
                match context.name() {
                    "internal-astra" => "gpt-6-astra".to_string(),
                    other => other.to_lowercase(),
                }
            }
        }

        let mut table = PriceTable::with_normalizer(AliasNormalizer);
        assert_eq!(
            resolve(&table, "internal-astra"),
            Some(p("10", "12.5", "1", "50"))
        );

        let custom = p("1", "2", "0.1", "3");
        table.set(&ModelContext::new("internal-astra"), custom.clone());
        assert_eq!(resolve(&table, "internal-astra"), Some(custom));
    }

    #[test]
    fn footer_preserves_all_four_cost_states() {
        let mut metrics = Metrics::default();
        assert_eq!(metrics.cost_display_label(), None);
        assert!(!metrics.footer().contains("unpriced"));

        metrics.cost_partial = true;
        assert_eq!(metrics.cost_display_label().as_deref(), Some("unpriced"));
        assert!(metrics.footer().contains(" · unpriced"));
        assert!(metrics
            .footer_segments()
            .iter()
            .any(|(label, priority)| label == "unpriced" && *priority == 7));

        metrics.cost_usd = Some(1.25);
        assert_eq!(metrics.cost_display_label().as_deref(), Some("≥$1.25"));
        metrics.cost_partial = false;
        assert_eq!(metrics.cost_display_label().as_deref(), Some("~$1.25"));
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;

    #[test]
    fn footer_surfaces_skipped_schema_records() {
        let mut metrics = Metrics::default();
        metrics.extra.insert("malformed_lines".into(), 2);
        metrics.extra.insert("unsupported_items".into(), 3);
        assert_eq!(metrics.diagnostics_label().as_deref(), Some("⚠ 5 skipped"));
        assert!(metrics.footer().contains("⚠ 5 skipped"));
    }
}

#[cfg(test)]
mod credits_tests {
    use super::*;

    /// #s14: `RateLimits::observed_at` and `AgentAccount::signed_in_at` are additive — JSON written
    /// before them (a cached fold, a consumer's own store) still reads, with both `None`.
    #[test]
    fn the_s14_fields_read_from_json_written_before_them() {
        let limits: RateLimits = serde_json::from_str(
            r#"{"primary":{"used_percent":1.0,"window_minutes":300,"resets_at":5},"secondary":null,"plan_type":"plus","reached":null}"#,
        )
        .unwrap();
        assert_eq!(limits.observed_at, None);
        assert_eq!(limits.plan_type.as_deref(), Some("plus"));
        let account: AgentAccount =
            serde_json::from_str(r#"{"id":"x","email":null,"name":null,"tier":"team"}"#).unwrap();
        assert_eq!(account.signed_in_at, None);
        assert_eq!(account.tier.as_deref(), Some("team"));
    }

    /// The reserved `credits_micro` key surfaces as a footer segment; agents that never
    /// write it keep their footer byte-identical.
    #[test]
    fn credits_come_from_the_extra_bag() {
        let mut m = Metrics::default();
        assert_eq!(m.credits(), None);
        assert!(!m.footer().contains("credits"), "footer: {}", m.footer());
        assert!(m
            .footer_segments()
            .iter()
            .all(|(s, _)| !s.contains("credits")));

        m.extra.insert("credits_micro".into(), 12_164_261);
        assert_eq!(m.credits_label().as_deref(), Some("~12.16 credits"));
        assert!(
            m.footer().ends_with("~12.16 credits"),
            "footer: {}",
            m.footer()
        );
        assert!(m
            .footer_segments()
            .iter()
            .any(|(s, p)| s == "~12.16 credits" && *p == 7));
    }

    /// The credit rate against the published plan table (checked 2026-08-27,
    /// <https://docs.qoder.com/account/pricing>). Every subscription tier divides to the same
    /// $0.01, which is why one constant is honest; the Credit Pack does NOT (NG-1), and is
    /// pinned here too so a future edit that "corrects" the rate to the pack's has to argue
    /// with the table rather than with a bare number.
    #[test]
    fn the_credit_rate_matches_the_published_plans() {
        for (usd, credits) in [(20.0, 2_000.0), (60.0, 6_000.0), (200.0, 20_000.0)] {
            assert!(
                (usd / credits - USD_PER_CREDIT).abs() < 1e-12,
                "${usd}/{credits} credits"
            );
        }
        assert!(
            (20.0 / 1_500.0_f64 - USD_PER_CREDIT).abs() > 1e-3,
            "the prepaid pack rate is deliberately not the modelled one"
        );
    }

    /// Credits convert to the USD figure every money surface reads, and an agent that reports
    /// none is untouched — the property that keeps Claude/Codex footers byte-identical.
    #[test]
    fn credits_convert_to_usd() {
        let mut extra = BTreeMap::new();
        assert_eq!(credits_cost(&extra), None, "no key ⇒ no cost");
        extra.insert("credits_micro".into(), 0);
        assert_eq!(credits_cost(&extra), None, "zero credits ⇒ no cost");

        extra.insert("credits_micro".into(), 12_164_261);
        let usd = credits_cost(&extra).expect("priced");
        assert!((usd - 0.12164261).abs() < 1e-12, "usd: {usd}");

        let mut m = Metrics::default();
        m.extra = extra;
        m.cost_usd = credits_cost(&m.extra);
        assert!(
            m.footer().contains("~$0.12") && m.footer().contains("~12.16 credits"),
            "both figures, native beside derived: {}",
            m.footer()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_model_formats() {
        assert_eq!(short_model("claude-opus-4-8"), "opus4.8");
        assert_eq!(short_model("claude-sonnet-4-6"), "sonnet4.6");
        assert_eq!(short_model("claude-opus-4-8[1m]"), "opus4.8");
        assert_eq!(short_model("claude-opus-4-8-20261001"), "opus4.8");
        assert_eq!(short_model("gpt-example[1m]"), "gpt-example[1m]");
    }
}

#[cfg(test)]
mod request_pricing_tests {
    use super::*;
    #[test]
    fn every_catalogued_long_context_model_prices_the_whole_request() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        for (model, standard) in [
            ("gpt-6-astra", 122.0),
            ("gpt-6-sol", 24.4),
            ("gpt-6.1-sol", 24.2),
            ("gpt-6.1-terra", 12.1),
            ("gpt-6-luna", 1.22),
            ("gpt-5.6-sol", 68.5),
            ("gpt-5.6", 68.5),
            ("gpt-daybreak-blue-latest", 68.5),
            ("gpt-5.6-terra", 27.4),
            ("gpt-5.6-luna", 2.74),
            ("gpt-5.5", 66.0),
            ("gpt-5.4", 33.0),
        ] {
            for (tier, factor) in [
                (ServiceTier::Standard, 1.0),
                (ServiceTier::Flex, 0.5),
                (ServiceTier::Batch, 0.5),
            ] {
                let context = RequestPricing {
                    tier,
                    long_context: Some(true),
                    tier_confirmed: true,
                };
                let (cost, estimated) = context.cost_with(&table, model, tokens);
                assert!(
                    (cost.unwrap() - standard * factor).abs() < 1e-10,
                    "{model} {tier:?}"
                );
                assert!(!estimated, "{model} {tier:?}");
            }
        }
    }

    /// #s572: gpt-6.2-astra and gpt-6.2-sol, priced before first use (the pricing page read raw
    /// 2026-11-18T04:29Z): on every class, short and over 272K, Fast 2x, Batch half and Ultrafast 3x
    /// (its promotion through 2027-02-28), and no Flex row, so a Flex request prices at Standard as
    /// an estimate.
    #[test]
    fn the_gpt_6_2_models_price_each_tier_the_page_lists() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        // Standard, the four classes summed (input, 30m write, cached, output), short and long.
        for (model, short, long) in [
            (
                "gpt-6.2-astra",
                8.0 + 10.0 + 0.4 + 40.0,
                16.0 + 20.0 + 0.8 + 60.0,
            ),
            (
                "gpt-6.2-sol",
                2.0 + 2.5 + 0.1 + 10.0,
                4.0 + 5.0 + 0.2 + 15.0,
            ),
        ] {
            for (is_long, standard) in [(false, short), (true, long)] {
                for (tier, factor, estimate) in [
                    (ServiceTier::Standard, 1.0, false),
                    (ServiceTier::Fast, 2.0, false),
                    (ServiceTier::Batch, 0.5, false),
                    (ServiceTier::from_recorded("ultrafast"), 3.0, false),
                    (ServiceTier::Flex, 1.0, true),
                ] {
                    let context = RequestPricing {
                        tier,
                        long_context: Some(is_long),
                        tier_confirmed: true,
                    };
                    let (cost, estimated) = context.cost_with(&table, model, tokens);
                    assert!(
                        (cost.unwrap() - standard * factor).abs() < 1e-9,
                        "{model} {tier:?} long={is_long}: {cost:?}"
                    );
                    assert_eq!(estimated, estimate, "{model} {tier:?} long={is_long}");
                }
            }
        }
    }

    /// #s446: gpt-6-cyber's long-context row (the pricing page's Cyber table, read raw
    /// 2026-11-10T04:26Z): over 272K input tokens $40 input, $4 cached, $150 output, against the
    /// short $20 / $2 / $100, the rule every long-context OpenAI row follows. The page leaves its
    /// long cache-write cells blank; the catalog prices a long 30m write at 2x as on every other
    /// long row (1.25x the long input, $50). No tier table lists it, so a Fast, Flex or Batch
    /// request prices at standard, as an estimate.
    #[test]
    fn gpt_6_cyber_prices_a_long_prompt_at_its_long_row() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let class = |tier, long| RequestPricing {
            tier,
            long_context: Some(long),
            tier_confirmed: true,
        };
        let (short, short_est) =
            class(ServiceTier::Standard, false).cost_with(&table, "gpt-6-cyber", tokens);
        assert!((short.unwrap() - (20.0 + 25.0 + 2.0 + 100.0)).abs() < 1e-10);
        assert!(!short_est, "a short request is exact");
        let (long, long_est) =
            class(ServiceTier::Standard, true).cost_with(&table, "gpt-6-cyber", tokens);
        assert!(
            (long.unwrap() - (40.0 + 50.0 + 4.0 + 150.0)).abs() < 1e-10,
            "{long:?}"
        );
        assert!(!long_est, "a long request is exact");
        for tier in [ServiceTier::Fast, ServiceTier::Flex, ServiceTier::Batch] {
            let (cost, estimated) = class(tier, true).cost_with(&table, "gpt-6-cyber", tokens);
            assert!(
                (cost.unwrap() - 244.0).abs() < 1e-10 && estimated,
                "{tier:?}: no tier rule, long standard rates, an estimate"
            );
        }
    }

    /// #s1166: gpt-6.2-cyber, priced before first use from the pricing page's Cyber table and its
    /// model page (both read raw 2026-12-22T03:45Z, and they agree): $40 / $50 30m write / $2
    /// cached / $200, and over 272K input tokens $80 / $100 / $4 / $300, the rule every
    /// long-context OpenAI row follows. A row of its own: its cached input is 0.05x the input
    /// where gpt-6-cyber's is 0.1x. No tier table lists it, so a Fast, Flex, Batch or Ultrafast
    /// request prices at standard, as an estimate.
    #[test]
    fn gpt_6_2_cyber_prices_through_its_own_row() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let short = 40.0 + 50.0 + 2.0 + 200.0;
        let long = 80.0 + 100.0 + 4.0 + 300.0;
        for (is_long, standard) in [(false, short), (true, long)] {
            for (tier, estimate) in [
                (ServiceTier::Standard, false),
                (ServiceTier::Fast, true),
                (ServiceTier::Flex, true),
                (ServiceTier::Batch, true),
                (ServiceTier::Ultrafast, true),
            ] {
                let class = RequestPricing {
                    tier,
                    long_context: Some(is_long),
                    tier_confirmed: true,
                };
                let (cost, estimated) = class.cost_with(&table, "gpt-6.2-cyber", tokens);
                assert!(
                    (cost.unwrap() - standard).abs() < 1e-10,
                    "{tier:?} long={is_long}: {cost:?}"
                );
                assert_eq!(estimated, estimate, "{tier:?} long={is_long}");
            }
        }
    }

    /// #s78, Anthropic fast mode (the pricing page's Fast mode pricing section, read raw
    /// 2026-10-10): Opus 5.5 at $8 / $40 against $4 / $20, Opus 5 and Opus 4.8 at $10 / $50
    /// against $5 / $25, and since #s445 (read 2026-11-10) Fable 5.2 and Mythos 5.2 at $16 / $80
    /// against $8 / $40, and since #s1156 (read 2026-12-21) Opus 5.6 at $8 / $40 against $4 / $20,
    /// the caching multipliers on top — 2x on every class, across the whole context window. Opus
    /// 4.7, 4.6 and 4.5 share Opus 4.8's standard rates but no fast rule, and Sonnet 5.6 has none
    /// either: a Fast request there prices at standard, as an estimate. `prices_fast` says which
    /// is which.
    #[test]
    fn fast_mode_is_twice_standard_where_the_page_offers_it() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let fast = RequestPricing {
            tier: ServiceTier::Fast,
            long_context: None,
            tier_confirmed: true,
        };
        let standard = RequestPricing {
            tier: ServiceTier::Standard,
            ..fast
        };
        for (model, standard_usd) in [
            ("claude-fable-5-2", 8.0 + 10.0 + 0.2 + 40.0),
            ("claude-mythos-5-2", 8.0 + 10.0 + 0.2 + 40.0),
            ("claude-opus-5-6", 4.0 + 5.0 + 0.2 + 20.0),
            ("claude-opus-5-5", 4.0 + 5.0 + 0.2 + 20.0),
            ("claude-opus-5", 5.0 + 6.25 + 0.5 + 25.0),
            ("claude-opus-4-8", 5.0 + 6.25 + 0.5 + 25.0),
        ] {
            assert!(prices_fast(model), "{model}");
            let (s, s_est) = standard.cost_with(&table, model, tokens);
            let (f, f_est) = fast.cost_with(&table, model, tokens);
            assert!(!s_est && !f_est, "{model}: both exact");
            assert!(
                (s.unwrap() - standard_usd).abs() < 1e-9,
                "{model}: standard {s:?}"
            );
            assert!(
                (f.unwrap() - 2.0 * standard_usd).abs() < 1e-9,
                "{model}: fast {f:?}"
            );
        }
        for (model, standard_usd) in [
            ("claude-opus-4-7", 36.75),
            ("claude-opus-4-6", 36.75),
            ("claude-opus-4-5", 36.75),
            ("claude-sonnet-5-6", 2.0 + 2.5 + 0.1 + 10.0),
        ] {
            assert!(!prices_fast(model), "{model}");
            let (f, _) = fast.cost_with(&table, model, tokens);
            assert!(
                (f.unwrap() - standard_usd).abs() < 1e-9,
                "{model}: no fast rule, standard rates"
            );
        }
    }

    #[test]
    fn fast_rules_and_unknown_evidence_are_model_specific() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            ..Default::default()
        };
        for (model, long, expected, estimated) in [
            ("gpt-5.5", false, 12.5, false),
            // No published long-context Fast rate: show standard estimate, not 2.5x.
            ("gpt-5.5", true, 10.0, true),
            ("gpt-5.4", true, 5.0, false),
            ("gpt-5.4", false, 5.0, false),
            ("gpt-6-sol", true, 8.0, false),
            ("gpt-6.1-terra", false, 2.0, false),
            ("gpt-6.1-terra", true, 4.0, false),
            ("gpt-5.6-terra", true, 8.0, false),
            ("gpt-5.4-mini", true, 1.5, false),
            ("gpt-5.3-codex", true, 3.5, false),
            ("gpt-5.2-codex", true, 1.75, true),
        ] {
            let context = RequestPricing {
                tier: ServiceTier::Fast,
                long_context: Some(long),
                tier_confirmed: true,
            };
            assert_eq!(
                context.cost_with(&table, model, tokens),
                (Some(expected), estimated),
                "{model}"
            );
        }
        for model in [
            "gpt-6-sol",
            "gpt-5.6-luna",
            "gpt-5.5",
            "gpt-5.4",
            "gpt-5.2-codex",
        ] {
            assert!(RequestPricing::default().cost_with(&table, model, tokens).1);
        }
        assert_eq!(
            RequestPricing::default().cost_with(&table, "gpt-6-sol-unknown", tokens),
            (None, true)
        );
    }

    /// #s471, the GPT-5 family before 5.3 (the pricing page read raw 2026-11-14T06:17Z, each row
    /// marked deprecated): Fast is 2x Standard for gpt-5.2, gpt-5.1 and gpt-5 and 1.8x for
    /// gpt-5-mini ($0.45 / $0.045 / $3.60 against $0.25 / $0.025 / $2); the Fast tab does not
    /// list gpt-5-nano. Flex and Batch are half Standard for all five. None has a long-context
    /// row. gpt-5-2025-08-07 is gpt-5's snapshot (gpt-5's model page) and takes its rule. The
    /// retired Codex ids, which no page prices a tier for, have no rule: every request on them
    /// is an estimate at Standard rates, as before.
    #[test]
    fn the_gpt_5_family_prices_fast_flex_and_batch_at_the_page_rates() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let class = |tier| RequestPricing {
            tier,
            long_context: Some(false),
            tier_confirmed: true,
        };
        let gpt_5_1 = 1.25 + 1.25 + 0.125 + 10.0;
        for (model, standard, fast) in [
            ("gpt-5.2", 1.75 + 1.75 + 0.175 + 14.0, Some(2.0)),
            ("gpt-5.1", gpt_5_1, Some(2.0)),
            ("gpt-5", gpt_5_1, Some(2.0)),
            ("gpt-5-2025-08-07", gpt_5_1, Some(2.0)),
            ("gpt-5-mini", 0.25 + 0.25 + 0.025 + 2.0, Some(1.8)),
            ("gpt-5-nano", 0.05 + 0.05 + 0.005 + 0.4, None),
        ] {
            let (cost, estimated) = class(ServiceTier::Standard).cost_with(&table, model, tokens);
            assert!(
                (cost.unwrap() - standard).abs() < 1e-9 && !estimated,
                "{model} Standard: {cost:?}, estimate {estimated}"
            );
            // No long-context row: a long prompt pays no surcharge, and one whose length is
            // unknown is not an estimate for want of it.
            for long in [Some(true), None] {
                let context = RequestPricing {
                    long_context: long,
                    ..class(ServiceTier::Standard)
                };
                let (cost, estimated) = context.cost_with(&table, model, tokens);
                assert!(
                    (cost.unwrap() - standard).abs() < 1e-9 && !estimated,
                    "{model} Standard, long {long:?}: {cost:?}, estimate {estimated}"
                );
            }
            let (cost, estimated) = class(ServiceTier::Fast).cost_with(&table, model, tokens);
            let (want, want_estimated) = fast.map_or((standard, true), |f| (f * standard, false));
            assert!(
                (cost.unwrap() - want).abs() < 1e-9 && estimated == want_estimated,
                "{model} Fast: {cost:?}, estimate {estimated}"
            );
            for tier in [ServiceTier::Flex, ServiceTier::Batch] {
                let (cost, estimated) = class(tier).cost_with(&table, model, tokens);
                assert!(
                    (cost.unwrap() - standard / 2.0).abs() < 1e-9 && !estimated,
                    "{model} {tier:?}: {cost:?}, estimate {estimated}"
                );
            }
        }
        for (model, standard) in [
            ("gpt-5-codex", gpt_5_1),
            ("gpt-5.1-codex", gpt_5_1),
            ("gpt-5.1-codex-max", gpt_5_1),
            ("gpt-5.2-codex", 1.75 + 1.75 + 0.175 + 14.0),
            ("gpt-5.1-codex-mini", 0.25 + 0.25 + 0.025 + 2.0),
        ] {
            for tier in [
                ServiceTier::Standard,
                ServiceTier::Fast,
                ServiceTier::Flex,
                ServiceTier::Batch,
            ] {
                let (cost, estimated) = class(tier).cost_with(&table, model, tokens);
                assert!(
                    (cost.unwrap() - standard).abs() < 1e-9 && estimated,
                    "{model} {tier:?}: no request rule, Standard rates as an estimate"
                );
            }
        }
    }

    /// Qwen4-Max (Model Studio, read raw 2026-11-23): one bracket to 1M input tokens, so a long
    /// prompt pays no surcharge and an unknown length is not an estimate for want of one; Batch
    /// is half. No Fast or Flex rate is published for it, so those tiers stay Standard estimates.
    #[test]
    fn qwen4_max_prices_batch_half_and_leaves_unpublished_tiers_estimated() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        let standard = 1.413 + 1.767 + 0.071 + 4.24;
        let class = |tier| RequestPricing {
            tier,
            long_context: Some(false),
            tier_confirmed: true,
        };
        let (cost, estimated) = class(ServiceTier::Standard).cost_with(&table, "qwen4-max", tokens);
        assert!(
            (cost.unwrap() - standard).abs() < 1e-9 && !estimated,
            "Standard: {cost:?}, estimate {estimated}"
        );
        for long in [Some(true), None] {
            let context = RequestPricing {
                long_context: long,
                ..class(ServiceTier::Standard)
            };
            let (cost, estimated) = context.cost_with(&table, "qwen4-max", tokens);
            assert!(
                (cost.unwrap() - standard).abs() < 1e-9 && !estimated,
                "Standard, long {long:?}: {cost:?}, estimate {estimated}"
            );
        }
        let (cost, estimated) = class(ServiceTier::Batch).cost_with(&table, "qwen4-max", tokens);
        assert!(
            (cost.unwrap() - standard / 2.0).abs() < 1e-9 && !estimated,
            "Batch: {cost:?}, estimate {estimated}"
        );
        for tier in [ServiceTier::Fast, ServiceTier::Flex] {
            let (cost, estimated) = class(tier).cost_with(&table, "qwen4-max", tokens);
            assert!(
                (cost.unwrap() - standard).abs() < 1e-9 && estimated,
                "{tier:?}: no published rate, Standard rates as an estimate"
            );
        }
    }

    /// Ultrafast (the pricing page's Ultrafast tab, read raw 2026-10-04 and again 2026-10-09):
    /// gpt-6-astra and, since 2026-10-08, gpt-6.1-sol, each 6x Standard on every token class,
    /// short and long; gpt-6.2-astra and gpt-6.2-sol (read raw 2026-11-18, #s572) 3x through
    /// 2027-02-28, the promotion the page prints, and 6x from 2027-03-01, which the catalog will
    /// take when the page is re-read after that date. A model the tab does not list prices an
    /// ultrafast request at Standard as an estimate, as Fast does without a long-context rate. The
    /// tier is reached through `from_recorded`, where the old code lost it (Unknown: 1x, estimate).
    #[test]
    fn ultrafast_is_the_pages_multiple_of_standard_where_it_lists_the_model() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            ..Default::default()
        };
        assert_ne!(
            ServiceTier::from_recorded("ultrafast"),
            ServiceTier::Unknown
        );
        for (model, long, expected, estimated) in [
            ("gpt-6-astra", false, 60.0, false),
            ("gpt-6-astra", true, 120.0, false),
            ("gpt-6.1-sol", false, 12.0, false),
            ("gpt-6.1-sol", true, 24.0, false),
            ("gpt-6.2-astra", false, 24.0, false),
            ("gpt-6.2-astra", true, 48.0, false),
            ("gpt-6.2-sol", false, 6.0, false),
            ("gpt-6.2-sol", true, 12.0, false),
            // Not on the Ultrafast tab (read raw 2026-10-27): Standard, as an estimate.
            ("gpt-6.1-terra", false, 1.0, true),
            ("gpt-6-sol", false, 2.0, true),
            ("gpt-5.6-sol", true, 10.0, true),
        ] {
            let context = RequestPricing {
                tier: ServiceTier::from_recorded("ultrafast"),
                long_context: Some(long),
                tier_confirmed: true,
            };
            assert_eq!(
                context.cost_with(&table, model, tokens),
                (Some(expected), estimated),
                "{model} long={long}"
            );
        }
    }

    #[test]
    fn request_rules_use_the_hosts_model_normalizer() {
        struct Alias;
        impl ModelNormalizer for Alias {
            fn normalize(&self, _: &ModelContext) -> String {
                "gpt-6-sol".into()
            }
        }
        let table = PriceTable::with_normalizer(Alias);
        let context = RequestPricing {
            tier: ServiceTier::Fast,
            long_context: Some(true),
            tier_confirmed: true,
        };
        assert_eq!(
            context.cost_with(
                &table,
                "custom-alias",
                TokenCounts {
                    input: 1_000_000,
                    ..Default::default()
                }
            ),
            (Some(8.0), false)
        );
    }

    #[test]
    fn catalog_rejects_invalid_request_factors() {
        let mut catalog: serde_json::Value = serde_json::from_str(PRICING_JSON).unwrap();
        let entry = catalog["models"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["ids"][0] == "gpt-6-sol")
            .unwrap();
        entry["request_pricing"]["fast"] = serde_json::json!([2, 0]);
        assert!(parse_pricing_catalog(&catalog.to_string())
            .unwrap_err()
            .contains("factors"));
    }

    #[test]
    fn astra_rates_compose_and_keep_cache_categories_distinct() {
        let table = PriceTable::default();
        let tokens = TokenCounts {
            input: 1_000_000,
            cache_creation: 1_000_000,
            cache_read: 1_000_000,
            output: 1_000_000,
            ..Default::default()
        };
        for (tier, long, expected) in [
            (ServiceTier::Standard, false, 73.5),
            (ServiceTier::Standard, true, 122.0),
            (ServiceTier::Fast, false, 147.0),
            (ServiceTier::Fast, true, 244.0),
            (ServiceTier::Ultrafast, false, 441.0),
            (ServiceTier::Ultrafast, true, 732.0),
            (ServiceTier::Flex, true, 61.0),
        ] {
            let context = RequestPricing {
                tier,
                long_context: Some(long),
                tier_confirmed: true,
            };
            assert_eq!(
                context.cost_with(&table, "GPT-6-ASTRA", tokens),
                (Some(expected), false)
            );
        }
        assert_eq!(
            RequestPricing::default().cost_with(&table, "gpt-6-astra", tokens),
            (Some(73.5), true)
        );
        assert_eq!(
            RequestPricing::default().cost_with(&table, "unknown", tokens),
            (None, true)
        );
    }
}

/// #s47: Claude Haiku 5.5 is priced by prompt length — a request whose prompt is over 100,000
/// tokens pays 5x on every class, output included. The fold puts such a request's tokens in
/// [`TokenCounts::long_prompt`] (the Claude adapter's tests hold the boundary); these hold what
/// the catalog and the price make of them.
#[cfg(test)]
mod long_prompt_tests {
    use super::*;

    const MILLION: TokenCounts = TokenCounts {
        input: 1_000_000,
        cache_creation: 1_000_000,
        cache_read: 1_000_000,
        output: 1_000_000,
        cache_creation_1h: 0,
        long_prompt: LongPrompt {
            input: 0,
            cache_creation: 0,
            cache_read: 0,
            output: 0,
            cache_creation_1h: 0,
        },
        us_inference: UsInference {
            input: 0,
            cache_creation: 0,
            cache_read: 0,
            output: 0,
            cache_creation_1h: 0,
            long_prompt: LongPrompt {
                input: 0,
                cache_creation: 0,
                cache_read: 0,
                output: 0,
                cache_creation_1h: 0,
            },
        },
    };

    fn usd(tokens: TokenCounts, model: &str) -> f64 {
        tokens
            .price(&ModelContext::new(model))
            .and_then(|price| price.amount_in("USD"))
            .expect("priced")
    }

    fn long(tokens: TokenCounts) -> TokenCounts {
        TokenCounts {
            long_prompt: tokens.into(),
            ..tokens
        }
    }

    fn close(got: f64, want: f64) -> bool {
        (got - want).abs() < 1e-9
    }

    #[test]
    fn haiku_5_5_prices_a_long_prompt_at_five_times_every_class() {
        // $0.10 input + $0.125 cache write + $0.01 cache read + $0.50 output.
        let standard = usd(MILLION, "claude-haiku-5-5");
        assert!(close(standard, 0.735), "{standard}");
        // $0.50 + $0.625 + $0.05 + $2.50: the over-100K row of the pricing page.
        let over = usd(long(MILLION), "claude-haiku-5-5");
        assert!(close(over, 3.675), "{over}");
        // One class alone at a time, so a factor applied to the wrong class cannot cancel out.
        for (class, want) in [
            (
                TokenCounts {
                    input: 1_000_000,
                    ..Default::default()
                },
                0.5,
            ),
            (
                TokenCounts {
                    cache_creation: 1_000_000,
                    ..Default::default()
                },
                0.625,
            ),
            (
                TokenCounts {
                    cache_read: 1_000_000,
                    ..Default::default()
                },
                0.05,
            ),
            (
                TokenCounts {
                    output: 1_000_000,
                    ..Default::default()
                },
                2.5,
            ),
        ] {
            let got = usd(long(class), "claude-haiku-5.5");
            assert!(close(got, want), "{class:?}: {got}, not {want}");
        }
    }

    #[test]
    fn a_session_mixing_both_tiers_sums_them() {
        let mut bucket = MILLION;
        bucket += long(MILLION);
        let got = usd(bucket, "claude-haiku-5-5");
        assert!(close(got, 0.735 + 3.675), "{got}");
        let per_model = BTreeMap::from([("claude-haiku-5-5".to_string(), bucket)]);
        let (cost, partial) = total_cost(&per_model);
        assert!(close(cost.unwrap(), 0.735 + 3.675) && !partial);
    }

    /// The subset is priced at the model's OWN rule: none for a model that has no long-context
    /// rule, and OpenAI's 2x / 1.5x for one whose policy names no factors.
    #[test]
    fn the_subset_follows_each_model_s_own_rule() {
        let sonnet = usd(long(MILLION), "claude-sonnet-5-5");
        assert!(close(sonnet, usd(MILLION, "claude-sonnet-5-5")), "{sonnet}");
        // gpt-6-sol: $2 input, $2.50 cache write, $0.20 cache read, $10 output.
        let sol = usd(long(MILLION), "gpt-6-sol");
        assert!(close(sol, 2.0 * (2.0 + 2.5 + 0.2) + 1.5 * 10.0), "{sol}");
    }

    #[test]
    fn the_threshold_is_the_catalog_s() {
        assert_eq!(long_prompt_over("claude-haiku-5-5"), Some(100_000));
        assert_eq!(long_prompt_over("claude-haiku-5.5"), Some(100_000));
        assert_eq!(long_prompt_over("claude-sonnet-5-5"), None);
        assert_eq!(
            long_prompt_over("gpt-6-sol"),
            None,
            "the Codex adapter judges OpenAI's 272K off the request itself"
        );
        // #s739: Gemini 3.1 Pro's page splits at a 200k-token prompt.
        assert_eq!(long_prompt_over("gemini-3.1-pro-high"), Some(200_000));
        assert_eq!(long_prompt_over("gemini-3-1-pro-preview"), Some(200_000));
        assert_eq!(long_prompt_over("gemini-3.6-flash-high"), None);
        // 2x input and cache, 1.5x output over it: $4 / $4 / $0.40 / $18.
        let pro = usd(long(MILLION), "gemini-3.1-pro-high");
        assert!(close(pro, 4.0 + 4.0 + 0.4 + 18.0), "{pro}");
    }

    /// The per-request path (a consumer that classifies each request) reads the same factors.
    #[test]
    fn a_long_request_s_context_uses_the_model_s_own_factors() {
        let table = PriceTable::default();
        let context = |long_context| RequestPricing {
            tier: ServiceTier::Standard,
            long_context: Some(long_context),
            tier_confirmed: true,
        };
        let (short, short_estimated) =
            context(false).cost_with(&table, "claude-haiku-5-5", MILLION);
        let (over, over_estimated) = context(true).cost_with(&table, "claude-haiku-5-5", MILLION);
        assert!(close(short.unwrap(), 0.735), "{short:?}");
        assert!(close(over.unwrap(), 3.675), "{over:?}");
        // A confirmed tier and a known context, as the Claude fold names them (#s56): exact.
        assert!(!short_estimated && !over_estimated);
    }

    /// A session with no long prompt serializes exactly as before, and an entry written before
    /// the subset existed reads back with it empty.
    #[test]
    fn an_empty_subset_is_not_written() {
        let plain = r#"{"input":1,"cache_creation":2,"cache_read":3,"output":4}"#;
        let t: TokenCounts = serde_json::from_str(plain).unwrap();
        assert!(t.long_prompt.is_empty());
        assert_eq!(serde_json::to_string(&t).unwrap(), plain);
        let l = long(t);
        let back: TokenCounts = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
    }

    #[test]
    fn a_difference_carries_the_subset() {
        let mut after = MILLION;
        after += long(TokenCounts {
            output: 7,
            ..Default::default()
        });
        let d = after.saturating_sub(&MILLION);
        assert_eq!(d.output, 7);
        assert_eq!(d.long_prompt.output, 7);
        assert_eq!(d.input, 0);
    }

    #[test]
    fn the_catalog_refuses_a_long_prompt_rule_it_cannot_apply() {
        let with = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut catalog: serde_json::Value = serde_json::from_str(PRICING_JSON).unwrap();
            let entry = catalog["models"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|entry| entry["ids"][0] == "claude-haiku-5-5")
                .unwrap();
            edit(&mut entry["request_pricing"]);
            parse_pricing_catalog(&catalog.to_string())
        };
        assert!(with(&|_| {}).is_ok());
        let err = with(&|p| p["long_context"] = serde_json::json!(false)).unwrap_err();
        assert!(err.contains("long_context"), "{err}");
        let err = with(&|p| p["long_prompt_over"] = serde_json::json!(0)).unwrap_err();
        assert!(err.contains("positive"), "{err}");
        let err = with(&|p| p["long_factors"]["output"] = serde_json::json!([5, 0])).unwrap_err();
        assert!(err.contains("factors"), "{err}");
    }
}

/// #s359: a write to the 1-hour prompt cache costs 2x the input rate, a column of its own on the
/// pricing page, and the rest of a cache write keeps the 5-minute rate. The figures are the page's,
/// read 2026-11-04, and the fold's side of it is in the Claude adapter's tests.
#[cfg(test)]
mod cache_1h_tests {
    use super::*;

    const MILLION: u64 = 1_000_000;

    fn written_1h(tokens: u64) -> TokenCounts {
        TokenCounts {
            cache_creation: tokens,
            cache_creation_1h: tokens,
            ..Default::default()
        }
    }

    fn usd(tokens: TokenCounts, model: &str) -> f64 {
        tokens
            .price(&ModelContext::new(model))
            .and_then(|price| price.amount_in("USD"))
            .expect("priced")
    }

    fn class_usd(class: RequestPricing, tokens: TokenCounts, model: &str) -> f64 {
        class
            .price_with(&PriceTable::default(), model, tokens)
            .0
            .and_then(|price| price.amount_in("USD"))
            .expect("priced")
    }

    fn close(got: f64, want: f64) -> bool {
        (got - want).abs() < 1e-9
    }

    #[test]
    fn a_1_hour_write_costs_the_page_s_rate_on_every_row() {
        for (models, per_million) in [
            (
                &[
                    "claude-fable-5-1",
                    "claude-mythos-5-1",
                    "claude-fable-5",
                    "claude-mythos-5",
                ][..],
                20.0,
            ),
            (&["claude-fable-5-2", "claude-mythos-5-2"], 16.0),
            (&["claude-opus-5-6", "claude-opus-5-5"], 8.0),
            (
                &[
                    "claude-opus-5",
                    "claude-opus-4-8",
                    "claude-opus-4-7",
                    "claude-opus-4-6",
                    "claude-opus-4-5",
                ],
                10.0,
            ),
            (&["claude-opus-4-1", "claude-opus-4"], 30.0),
            (
                &["claude-sonnet-5-6", "claude-sonnet-5-5", "claude-sonnet-5"],
                4.0,
            ),
            (
                &["claude-sonnet-4-6", "claude-sonnet-4-5", "claude-sonnet-4"],
                6.0,
            ),
            (&["claude-haiku-5-5"], 0.20),
            (&["claude-haiku-4-5"], 2.0),
            (&["claude-haiku-3-5"], 1.60),
        ] {
            for model in models {
                let got = usd(written_1h(MILLION), model);
                assert!(close(got, per_million), "{model}: {got}");
            }
        }
    }

    /// The ids the page no longer lists take the same rule: see `CACHE_WRITE_1H_INPUT_MULTIPLE`.
    #[test]
    fn the_ids_the_page_no_longer_lists_take_the_same_rule() {
        for (model, per_million) in [
            ("claude-3-opus", 30.0),
            ("claude-3-7-sonnet", 6.0),
            ("claude-3-5-sonnet", 6.0),
            ("claude-3-5-haiku", 1.60),
            ("claude-3-haiku", 0.50),
        ] {
            let got = usd(written_1h(MILLION), model);
            assert!(close(got, per_million), "{model}: {got}");
        }
    }

    #[test]
    fn only_the_1_hour_part_of_a_write_leaves_the_5_minute_rate() {
        // 300,000 at $8 and 700,000 at $5.
        let mixed = TokenCounts {
            cache_creation: MILLION,
            cache_creation_1h: 300_000,
            ..Default::default()
        };
        assert!(close(usd(mixed, "claude-opus-5-5"), 5.9));
        // No 1-hour count is the old figure to the digit, whichever way it is asked.
        let plain = TokenCounts {
            cache_creation: MILLION,
            ..Default::default()
        };
        assert!(close(usd(plain, "claude-opus-5-5"), 5.0));
        assert_eq!(
            estimate_cost("claude-opus-5-5", 0, MILLION, 0, 0),
            Some(5.0)
        );
    }

    #[test]
    fn a_prompt_too_long_for_haiku_5_5_pays_its_long_input_rate_on_a_1_hour_write() {
        let over = TokenCounts {
            long_prompt: written_1h(MILLION).into(),
            ..written_1h(MILLION)
        };
        assert!(close(usd(over, "claude-haiku-5-5"), 1.0));
        // A session holding both: half at $0.20, half at $1.
        let mixed = TokenCounts {
            long_prompt: written_1h(MILLION / 2).into(),
            ..written_1h(MILLION)
        };
        assert!(close(usd(mixed, "claude-haiku-5-5"), 0.6));
        // A long prompt's 5-minute writes keep their own factor beside it: 500,000 at $1, 500,000
        // at $0.625.
        let both = TokenCounts {
            cache_creation: MILLION,
            cache_creation_1h: MILLION / 2,
            long_prompt: LongPrompt {
                cache_creation: MILLION,
                cache_creation_1h: MILLION / 2,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(close(usd(both, "claude-haiku-5-5"), 0.8125));
    }

    #[test]
    fn a_request_s_class_multiplies_a_1_hour_write() {
        let fast = RequestPricing {
            tier: ServiceTier::Fast,
            long_context: None,
            tier_confirmed: true,
        };
        let got = class_usd(fast, written_1h(MILLION), "claude-opus-5-5");
        assert!(close(got, 16.0), "{got}");
        let long = RequestPricing {
            tier: ServiceTier::Standard,
            long_context: Some(true),
            tier_confirmed: true,
        };
        let got = class_usd(long, written_1h(MILLION), "claude-haiku-5-5");
        assert!(close(got, 1.0), "{got}");
    }

    #[test]
    fn both_pricing_paths_agree_on_one_set_of_tokens() {
        let tokens = TokenCounts {
            input: 1_234,
            cache_creation: 900_000,
            cache_creation_1h: 400_000,
            cache_read: 5_000_000,
            output: 67_890,
            ..Default::default()
        };
        let class = RequestPricing {
            tier: ServiceTier::Standard,
            long_context: None,
            tier_confirmed: true,
        };
        for model in ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"] {
            assert!(close(usd(tokens, model), class_usd(class, tokens, model)));
        }
    }

    /// The rule reads the rate a host set, so an override of `input` needs nothing else.
    #[test]
    fn a_host_s_input_rate_carries_the_1_hour_rate() {
        let unit = TokenRateUnit::usd_per_million_tokens();
        let mut table = PriceTable::new();
        table.set(
            &ModelContext::new("claude-opus-5-5"),
            ModelPrice::from_micros(unit, [1_000_000, 1_250_000, 100_000, 5_000_000]),
        );
        let got = written_1h(MILLION)
            .cost_with(&table, "claude-opus-5-5")
            .unwrap();
        assert!(close(got, 2.0), "{got}");
    }

    #[test]
    fn a_session_with_no_1_hour_write_serializes_as_before() {
        let plain = r#"{"input":1,"cache_creation":2,"cache_read":3,"output":4}"#;
        let t: TokenCounts = serde_json::from_str(plain).unwrap();
        assert_eq!(t.cache_creation_1h, 0);
        assert_eq!(serde_json::to_string(&t).unwrap(), plain);
        let one_hour = TokenCounts {
            cache_creation_1h: 2,
            ..t
        };
        let round: TokenCounts =
            serde_json::from_str(&serde_json::to_string(&one_hour).unwrap()).unwrap();
        assert_eq!(round, one_hour);
    }

    #[test]
    fn a_sum_and_a_difference_carry_the_count_and_its_long_part() {
        let long = TokenCounts {
            long_prompt: written_1h(40).into(),
            ..written_1h(100)
        };
        let mut total = long;
        total += long;
        assert_eq!(total.cache_creation_1h, 200);
        assert_eq!(total.long_prompt.cache_creation_1h, 80);
        let delta = total.saturating_sub(&long);
        assert_eq!(delta.cache_creation_1h, 100);
        assert_eq!(delta.long_prompt.cache_creation_1h, 40);
        assert_eq!(total.prompt(), 200, "the prompt counts the aggregate once");
    }
}

/// #s883: an answer that ran US-only (`inference_geo` "us") pays 1.1x on every token class, for
/// Claude 4.6 and later, on top of the long rates, the 1-hour write rate and fast mode. The rule is
/// the pricing page's Data residency pricing section, read raw 2026-12-06; the fold's side of it
/// is in the Claude adapter's tests.
#[cfg(test)]
mod residency_tests {
    use super::*;

    const MILLION: u64 = 1_000_000;

    /// Every catalog id the page's "Claude 4.6 and later" covers.
    const COVERED: &[&str] = &[
        "claude-fable-5-2",
        "claude-mythos-5-2",
        "claude-fable-5-1",
        "claude-mythos-5-1",
        "claude-fable-5",
        "claude-mythos-5",
        "claude-opus-5-6",
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-opus-4-8",
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-sonnet-5-6",
        "claude-sonnet-5-5",
        "claude-sonnet-5",
        "claude-sonnet-4-6",
        "claude-haiku-5-5",
    ];

    /// Every other Claude id the catalog prices: earlier than 4.6, which refuse the parameter and
    /// bill standard, and the Bedrock id, whose provider prices its regions itself.
    const NOT_COVERED: &[&str] = &[
        "claude-opus-4-5",
        "claude-opus-4-1",
        "claude-opus-4-1-20250805",
        "claude-opus-4",
        "claude-3-opus",
        "claude-sonnet-4-5",
        "claude-sonnet-4",
        "claude-3-7-sonnet",
        "claude-3-7-sonnet-20250219",
        "claude-3-5-sonnet",
        "claude-3-sonnet",
        "claude-haiku-4-5",
        "claude-haiku-4-5-20251001",
        "claude-haiku-3-5",
        "claude-3-5-haiku",
        "claude-3-5-haiku-20241022",
        "claude-3-haiku",
        "claude-3-haiku-20240307",
        "us-anthropic-claude-opus-4-20250514-v1:0",
    ];

    /// `a` and `b` are the same exact amount: `PriceEstimate` keeps its fraction unreduced, so
    /// `==` would compare spellings.
    fn same(a: &PriceEstimate, b: &PriceEstimate) -> bool {
        a.currency == b.currency && a.numerator * b.denominator == b.numerator * a.denominator
    }

    /// `n / d` US dollars, exactly.
    fn dollars(n: u128, d: u128) -> PriceEstimate {
        PriceEstimate::new(n, d, Some("USD".into()))
    }

    fn price(tokens: TokenCounts, model: &str) -> PriceEstimate {
        tokens.price(&ModelContext::new(model)).expect("priced")
    }

    fn class_price(class: RequestPricing, tokens: TokenCounts, model: &str) -> PriceEstimate {
        let (price, _) = class.price_with(&PriceTable::default(), model, tokens);
        price.expect("priced")
    }

    /// `tokens`, every one of them from a US-only answer.
    fn all_us(tokens: TokenCounts) -> TokenCounts {
        TokenCounts {
            us_inference: tokens.into(),
            ..tokens
        }
    }

    /// One count per class the page names: input, a 5-minute write, a 1-hour write, a cache read
    /// and output, each on its own.
    fn each_class() -> [(&'static str, TokenCounts); 5] {
        let none = TokenCounts::default();
        [
            (
                "input",
                TokenCounts {
                    input: MILLION,
                    ..none
                },
            ),
            (
                "5-minute write",
                TokenCounts {
                    cache_creation: MILLION,
                    ..none
                },
            ),
            (
                "1-hour write",
                TokenCounts {
                    cache_creation: MILLION,
                    cache_creation_1h: MILLION,
                    ..none
                },
            ),
            (
                "cache read",
                TokenCounts {
                    cache_read: MILLION,
                    ..none
                },
            ),
            (
                "output",
                TokenCounts {
                    output: MILLION,
                    ..none
                },
            ),
        ]
    }

    #[test]
    fn a_us_only_answer_pays_eleven_tenths_on_every_class_it_reports() {
        // Opus 5.5 at the page's rates: $4 input, $5 a 5-minute write, $8 a 1-hour write, $0.20 a
        // cache read, $20 output, a million each, and 1.1x of each.
        for ((class, tokens), (global, us)) in each_class().into_iter().zip([
            ((4, 1), (44, 10)),
            ((5, 1), (55, 10)),
            ((8, 1), (88, 10)),
            ((2, 10), (22, 100)),
            ((20, 1), (220, 10)),
        ]) {
            let model = "claude-opus-5-5";
            assert!(
                same(&price(tokens, model), &dollars(global.0, global.1)),
                "{class}: a global answer keeps the standard rate"
            );
            assert!(
                same(&price(all_us(tokens), model), &dollars(us.0, us.1)),
                "{class}: a US-only answer pays 1.1x, got {:?}",
                price(all_us(tokens), model)
            );
        }
        for model in COVERED {
            for (class, tokens) in each_class() {
                let want = price(tokens, model).checked_scale(11, 10).unwrap();
                assert!(
                    same(&price(all_us(tokens), model), &want),
                    "{model} {class}: 1.1x the standard price"
                );
                let class_got = class_price(RequestPricing::default(), all_us(tokens), model);
                assert!(
                    same(&class_got, &want),
                    "{model} {class}: the request-class path agrees"
                );
            }
        }
    }

    /// A session holding a US-only answer and a global one: only the first pays the surcharge.
    #[test]
    fn a_session_pays_the_surcharge_on_its_us_only_part_alone() {
        let us_part = TokenCounts {
            input: 3,
            cache_creation: 700,
            cache_creation_1h: 300,
            cache_read: 50_000,
            output: 900,
            ..Default::default()
        };
        let global_part = TokenCounts {
            input: 7,
            cache_creation: 1_000,
            cache_creation_1h: 100,
            cache_read: 80_000,
            output: 2_000,
            ..Default::default()
        };
        let mut session = global_part;
        session += all_us(us_part);
        let model = "claude-sonnet-4-6";
        let want = price(global_part, model)
            .checked_add(&price(us_part, model).checked_scale(11, 10).unwrap())
            .unwrap();
        assert!(
            same(&price(session, model), &want),
            "{:?}",
            price(session, model)
        );
    }

    #[test]
    fn a_us_only_answer_on_a_model_the_rule_does_not_list_is_priced_as_before() {
        for model in NOT_COVERED.iter().chain(&["gpt-6-sol"]) {
            for (class, tokens) in each_class() {
                assert!(
                    same(&price(all_us(tokens), model), &price(tokens, model)),
                    "{model} {class}: no surcharge"
                );
                let fast = RequestPricing {
                    tier: ServiceTier::Fast,
                    long_context: None,
                    tier_confirmed: true,
                };
                assert!(
                    same(
                        &class_price(fast, all_us(tokens), model),
                        &class_price(fast, tokens, model)
                    ),
                    "{model} {class}: no surcharge in a class either"
                );
            }
        }
    }

    /// The page stacks the multiplier with the long rates (Haiku 5.5 over 100,000 prompt tokens,
    /// 5x), the 1-hour write rate (2x input) and fast mode (2x), on both pricing paths.
    #[test]
    fn the_surcharge_stacks_on_the_long_rates_the_1_hour_write_and_fast_mode() {
        let tokens = TokenCounts {
            input: MILLION,
            cache_creation: MILLION,
            cache_creation_1h: MILLION / 2,
            cache_read: MILLION,
            output: MILLION,
            ..Default::default()
        };
        // Haiku 5.5 long: $0.50 + $0.3125 (500,000 at $0.625) + $0.50 (500,000 at $1) + $0.05 +
        // $2.50 = $3.8625, and 1.1x of it.
        let long = TokenCounts {
            long_prompt: tokens.into(),
            ..tokens
        };
        assert!(same(
            &price(long, "claude-haiku-5-5"),
            &dollars(38_625, 10_000)
        ));
        assert!(
            same(
                &price(all_us(long), "claude-haiku-5-5"),
                &dollars(424_875, 100_000)
            ),
            "{:?}",
            price(all_us(long), "claude-haiku-5-5")
        );
        let long_class = RequestPricing {
            tier: ServiceTier::Standard,
            long_context: Some(true),
            tier_confirmed: true,
        };
        assert!(same(
            &class_price(long_class, all_us(tokens), "claude-haiku-5-5"),
            &dollars(424_875, 100_000)
        ));
        // Opus 5.5 fast: 2x of $4 + $2.50 + $4 + $0.20 + $20 = $61.40, and 1.1x of it.
        let fast = RequestPricing {
            tier: ServiceTier::Fast,
            long_context: None,
            tier_confirmed: true,
        };
        assert!(same(
            &class_price(fast, tokens, "claude-opus-5-5"),
            &dollars(6_140, 100)
        ));
        assert!(
            same(
                &class_price(fast, all_us(tokens), "claude-opus-5-5"),
                &dollars(67_540, 1_000)
            ),
            "{:?}",
            class_price(fast, all_us(tokens), "claude-opus-5-5")
        );
    }

    /// Every Claude id the catalog prices is either listed by the rule or left out on purpose, so
    /// a new model's row makes its author decide (the page's "4.6 and later" is a version, not a
    /// list).
    #[test]
    fn every_claude_id_in_the_catalog_is_decided() {
        let listed: std::collections::BTreeSet<&str> =
            builtin_residency().keys().map(String::as_str).collect();
        assert_eq!(listed, COVERED.iter().copied().collect());
        for id in builtin_prices().keys().filter(|id| id.contains("claude")) {
            assert!(
                COVERED.contains(&id.as_str()) || NOT_COVERED.contains(&id.as_str()),
                "{id}: is it Claude 4.6 or later? List it in data_residency or in NOT_COVERED"
            );
        }
        assert_eq!(builtin_residency()["claude-opus-4-6"], [11, 10]);
    }

    /// The public list of the catalog's keys (#s1149) is every key the catalog prices, sorted,
    /// each in the spelling a lookup compares and pricing through `PriceTable::default()` as the
    /// catalog does.
    ///
    /// The first two asserts tie the list to the catalog as it is kept today, and they catch every
    /// mutant of the function (#s1151). The rest state the promise a consumer hashes over
    /// without leaning on how the catalog is kept, so they still hold it if the map's type or the
    /// keys' spelling changes under it (#s1153). That a table's own overrides are not listed needs
    /// no case: the function never sees a table.
    #[test]
    fn the_catalog_s_keys_are_listed_as_a_lookup_spells_them() {
        let keys: Vec<&str> = builtin_model_keys().collect();
        assert_eq!(builtin_model_keys().len(), builtin_prices().len());
        assert_eq!(
            keys,
            builtin_prices()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
        assert!(keys.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
        assert!(keys.contains(&"claude-opus-4-6"), "not empty");
        let plain = PriceTable::default();
        for key in &keys {
            assert_eq!(
                normalize_model_name(key),
                *key,
                "{key}: as a lookup spells it"
            );
            assert_eq!(
                plain.resolve(&ModelContext::new(*key)).as_ref(),
                builtin_prices().get(*key),
                "{key}: prices as the catalog does"
            );
        }
    }

    #[test]
    fn the_catalog_refuses_a_residency_rule_it_cannot_apply() {
        let with = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut catalog: serde_json::Value = serde_json::from_str(PRICING_JSON).unwrap();
            edit(&mut catalog["data_residency"]);
            parse_pricing_catalog(&catalog.to_string())
        };
        assert!(with(&|_| {}).is_ok());
        let err = with(&|r| r["inference_geo"] = "eu".into()).unwrap_err();
        assert!(err.contains("only us"), "{err}");
        for factor in [[1, 1], [9, 10], [11, 0], [101, 100]] {
            let err = with(&|r| r["factor"] = serde_json::json!(factor)).unwrap_err();
            assert!(err.contains("factor"), "{factor:?}: {err}");
        }
        let err = with(&|r| r["source"] = "nowhere".into()).unwrap_err();
        assert!(err.contains("unknown source"), "{err}");
        let err = with(&|r| r["note"] = " ".into()).unwrap_err();
        assert!(err.contains("note"), "{err}");
        let err = with(&|r| r["ids"] = serde_json::json!(["claude-opus-9"])).unwrap_err();
        assert!(err.contains("no entry prices"), "{err}");
        let err = with(&|r| r["ids"] = serde_json::json!(["claude-opus-4-6", "claude-opus-4-6"]))
            .unwrap_err();
        assert!(err.contains("twice"), "{err}");
        let err = with(&|r| r["ids"] = serde_json::json!([])).unwrap_err();
        assert!(err.contains("name a model"), "{err}");
        let err = with(&|r| r["regions"] = "us".into()).unwrap_err();
        assert!(err.contains("unknown field"), "{err}");
    }

    #[test]
    fn a_sum_and_a_difference_carry_the_us_only_part() {
        let us = all_us(TokenCounts {
            input: 10,
            cache_creation: 100,
            cache_creation_1h: 40,
            long_prompt: LongPrompt {
                input: 10,
                ..Default::default()
            },
            ..Default::default()
        });
        let mut total = us;
        total += us;
        assert_eq!(total.us_inference.cache_creation_1h, 80);
        assert_eq!(total.us_inference.long_prompt.input, 20);
        let delta = total.saturating_sub(&us);
        assert_eq!(delta.us_inference, us.us_inference);
        assert_eq!(delta, us);
    }

    #[test]
    fn a_session_with_no_us_only_answer_serializes_as_before() {
        let plain = r#"{"input":1,"cache_creation":2,"cache_read":3,"output":4}"#;
        let t: TokenCounts = serde_json::from_str(plain).unwrap();
        assert!(t.us_inference.is_empty());
        assert_eq!(serde_json::to_string(&t).unwrap(), plain);
        let us = all_us(t);
        let round: TokenCounts =
            serde_json::from_str(&serde_json::to_string(&us).unwrap()).unwrap();
        assert_eq!(round, us);
    }
}
