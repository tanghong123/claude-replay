use super::model::field;
use claude_replay_engine::seam::{
    epoch_secs, long_prompt_over, parse_ts, total_cost, AnswerTiming, Metrics, MetricsTotals,
    RequestPricing, TimeSpan, TokenCounts,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// A tool-calling `PLANNER_RESPONSE` waiting for its immediate `GENERIC` tool step so the
/// answer's end-to-end generation time can be closed without human think time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PendingAnswer {
    id: String,
    model: String,
    sent: f64,
    step_index: u64,
    output_tokens: u64,
}

#[derive(Default)]
pub(crate) struct MetricsAcc {
    totals: BTreeMap<String, TokenCounts>,
    extra: BTreeMap<String, u64>,
    span: TimeSpan,
    model: String,
    step: Option<u64>,
    /// The billing class of the most recent push's step — the seam's `request_pricing`, cleared
    /// on every push and never part of the resumable state.
    request_pricing: Option<RequestPricing>,
    /// The tool-calling response awaiting its next-step tool start timestamp.
    pending: Option<PendingAnswer>,
    /// The answer closed by the most recent push, cleared on every push.
    answer: Option<AnswerTiming>,
}

impl MetricsAcc {
    pub(crate) fn push(&mut self, value: &Value) {
        self.step = None;
        self.request_pricing = None;
        self.answer = None;
        let created_at = field(value, "created_at");
        if let Some(ts) = created_at.and_then(parse_ts) {
            self.span.observe(ts);
        }
        let ts = created_at.and_then(epoch_secs);
        // Close a pending tool-calling response only when the immediately following step is its
        // first tool execution (`GENERIC` of source `MODEL` at `step_index + 1`). Any other next
        // step drops the pending answer so human idle time never enters generation speed.
        if let Some(pending) = self.pending.take() {
            if value["type"] == "GENERIC"
                && value["source"] == "MODEL"
                && pending
                    .step_index
                    .checked_add(1)
                    .is_some_and(|next| value["step_index"].as_u64() == Some(next))
            {
                if let Some(last) = ts.filter(|&end| end > pending.sent) {
                    self.answer = Some(AnswerTiming {
                        id: pending.id,
                        model: pending.model,
                        provider: None,
                        sent: Some(pending.sent),
                        first: None,
                        last: Some(last),
                        lines: 1,
                        output_tokens: Some(pending.output_tokens),
                    });
                }
            }
        }
        if value["type"] != "PLANNER_RESPONSE" {
            return;
        }
        if let Some(model) = field(value, "model") {
            self.model = model.into();
        }
        let count = |key| value[key].as_u64().unwrap_or(0);
        let mut counts = TokenCounts {
            input: count("input_tokens"),
            cache_creation: count("cache_write_tokens"),
            cache_read: count("cache_read_tokens"),
            output: count("output_tokens"),
            ..Default::default()
        };
        if counts == TokenCounts::default() {
            return;
        }
        // Some projections omit the model but retain usage. Keep the tokens in the
        // unassigned bucket, without attributing them to a previous response's model.
        let model = field(value, "model").unwrap_or_default();
        // A model the catalog prices by prompt length (Gemini 3.1 Pro over 200,000 tokens, #s739)
        // bills this step's tokens at its long rate when its prompt is over the threshold, as the
        // Claude fold does for Haiku 5.5 (#s47). That a step is one request is assumed; the
        // readings of its counts are confirmed (#s715: input leaves cache reads out).
        //
        // The same judgement is this step's billing class (#s747), for a consumer that prices
        // from classes beside its token deltas (agent-metrics drops `long_prompt` and reads the
        // long share from the class), set only for a model whose price depends on the request,
        // as the Claude fold sets it (#s56). A step records no service tier, so the tier stays
        // unknown and unconfirmed: missing evidence is never a standard-tier assertion.
        if let Some(over) = long_prompt_over(model) {
            let long = counts.prompt() > over;
            if long {
                counts.long_prompt = counts.into();
            }
            self.request_pricing = Some(RequestPricing {
                long_context: Some(long),
                ..Default::default()
            });
        }
        *self.totals.entry(model.into()).or_default() += counts;
        let step = value["step_index"].as_u64();
        self.step = step;
        // Antigravity writes `PLANNER_RESPONSE.created_at` when the request starts and the
        // following `GENERIC` tool step's `created_at` when tool dispatch begins (right after the
        // model finishes generating). Only completed (`DONE`) tool-calling responses have that
        // bound; final text replies are followed by a user prompt and cannot be timed without
        // idle time.
        let has_tool_calls = value["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty());
        if !model.is_empty()
            && has_tool_calls
            && value["status"].as_str() == Some("DONE")
            && counts.output > 0
        {
            if let (Some(sent), Some(step_index), Some(stamp)) = (ts, step, created_at) {
                self.pending = Some(PendingAnswer {
                    id: format!(
                        "agy/{stamp}/{step_index}/{}/{}/{}",
                        counts.input, counts.cache_read, counts.output
                    ),
                    model: model.into(),
                    sent,
                    step_index,
                    output_tokens: counts.output,
                });
            }
        }
    }

    /// The answer closed by the most recent push, for generation speed.
    pub(crate) fn answer(&self) -> Option<AnswerTiming> {
        self.answer.clone()
    }

    /// The seam's `request_pricing` for the most recent push.
    pub(crate) fn request_pricing(&self) -> Option<RequestPricing> {
        self.request_pricing
    }

    pub(crate) fn bump_extra(&mut self, key: &str, n: u64) {
        *self.extra.entry(key.into()).or_default() += n;
    }

    pub(crate) fn malformed_line(&mut self) {
        self.step = None;
        self.request_pricing = None;
        self.answer = None;
        self.pending = None;
        self.bump_extra("malformed_lines", 1);
    }

    pub(crate) fn reseed(
        &mut self,
        tokens: BTreeMap<String, TokenCounts>,
        extra: BTreeMap<String, u64>,
        span: Option<(f64, f64)>,
    ) {
        self.totals = tokens;
        self.extra = extra;
        self.span
            .set_endpoints(span.map(|(a, b)| (a as i64, b as i64)));
    }

    pub(crate) fn state(&self) -> Value {
        let (tokens, extra, span) = self.totals();
        serde_json::json!({
            "tokens": tokens,
            "extra": extra,
            "span": span,
            "model": self.model,
            "pending": self.pending,
        })
    }

    pub(crate) fn restore(&mut self, state: &Value) {
        self.step = None;
        self.request_pricing = None;
        self.answer = None;
        let tokens: BTreeMap<String, TokenCounts> = state
            .get("tokens")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let extra: BTreeMap<String, u64> = state
            .get("extra")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let span: Option<(f64, f64)> = state
            .get("span")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or(None);
        if !tokens.is_empty() || !extra.is_empty() || span.is_some() {
            self.reseed(tokens, extra, span);
        }
        self.model = state
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into();
        self.pending = state
            .get("pending")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or(None);
    }

    pub(crate) fn usage_id(&self) -> Option<String> {
        self.step.map(|step| step.to_string())
    }

    pub(crate) fn totals(&self) -> MetricsTotals {
        (
            self.totals.clone(),
            self.extra.clone(),
            self.span.endpoints().map(|(a, b)| (a as f64, b as f64)),
        )
    }

    pub(crate) fn finish(&self) -> Metrics {
        let (cost_usd, cost_partial) = total_cost(&self.totals);
        let mut total = TokenCounts::default();
        for counts in self.totals.values() {
            total += *counts;
        }
        let mut metrics = Metrics::default();
        metrics.input_tokens = total.input;
        metrics.cache_creation_tokens = total.cache_creation;
        metrics.cache_read_tokens = total.cache_read;
        metrics.output_tokens = total.output;
        metrics.model.clone_from(&self.model);
        metrics.duration_secs = self.span.duration_secs();
        metrics.cost_usd = cost_usd;
        metrics.cost_partial = cost_partial;
        metrics.extra.clone_from(&self.extra);
        metrics.per_model.clone_from(&self.totals);
        metrics
    }
}

#[cfg(test)]
mod tests {
    use super::MetricsAcc;
    use serde_json::json;

    /// #s713: Antigravity's id for a thinking level (`gemini-3.8-flash-medium`) takes Gemini 3.8
    /// Flash's published rate, each tier priced on its own count. Two readings of the CLI's counts,
    /// confirmed on a real conversation (#s715, agy 1.5.27): input leaves the cache reads out, and
    /// output holds the thinking, which Google's page bills as output.
    #[test]
    fn a_gemini_thinking_level_is_priced_at_its_models_rate() {
        let mut acc = MetricsAcc::default();
        acc.push(&json!({
            "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T00:00:00Z", "step_index": 1,
            "model": "gemini-3.8-flash-medium",
            "input_tokens": 9689, "cache_read_tokens": 400, "output_tokens": 120,
        }));
        let metrics = acc.finish();
        assert!(!metrics.cost_partial, "every token is priced");
        let cost = metrics.cost_usd.expect("gemini-3.8-flash-medium is priced");
        let expected = (9689.0 * 0.75 + 400.0 * 0.075 + 120.0 * 3.75) / 1e6;
        assert!(
            (cost - expected).abs() < 1e-12,
            "cost {cost}, expected {expected}"
        );
    }

    /// #s739: Gemini 3.1 Pro bills a request whose prompt (new input plus cache reads and writes)
    /// is strictly over 200,000 tokens at its long rate, 2x input and cache and 1.5x output, and
    /// each step is one request, so a long step does not move a short one beside it.
    #[test]
    fn a_step_over_gemini_3_1_pro_s_200k_prompt_bills_at_its_long_rate() {
        let step = |index: u64, input: u64| {
            json!({
                "type": "PLANNER_RESPONSE", "step_index": index, "model": "gemini-3.1-pro-high",
                "input_tokens": input, "cache_read_tokens": 50000, "output_tokens": 1000,
            })
        };
        let at = |input| {
            let mut acc = MetricsAcc::default();
            acc.push(&step(1, input));
            acc.finish()
        };
        let short = at(150_000);
        assert!(short.per_model["gemini-3.1-pro-high"]
            .long_prompt
            .is_empty());
        let want = (150_000.0 * 2.0 + 50_000.0 * 0.2 + 1000.0 * 12.0) / 1e6;
        let cost = short.cost_usd.expect("Gemini 3.1 Pro (High) is priced");
        assert!((cost - want).abs() < 1e-12, "{cost}, expected {want}");
        assert!(!short.cost_partial);

        let long = at(150_001);
        assert_eq!(
            long.per_model["gemini-3.1-pro-high"].long_prompt.input,
            150_001
        );
        let want = (150_001.0 * 4.0 + 50_000.0 * 0.4 + 1000.0 * 18.0) / 1e6;
        let cost = long.cost_usd.expect("priced");
        assert!((cost - want).abs() < 1e-12, "{cost}, expected {want}");

        let mut acc = MetricsAcc::default();
        acc.push(&step(1, 150_000));
        acc.push(&step(2, 150_001));
        let both = acc.finish().cost_usd.expect("priced");
        let want = short.cost_usd.unwrap() + long.cost_usd.unwrap();
        assert!((both - want).abs() < 1e-12, "{both}, expected {want}");
    }

    #[test]
    fn neon_high_prices_existing_trajectory_counts() {
        let mut acc = MetricsAcc::default();
        acc.push(&json!({
            "type": "PLANNER_RESPONSE", "step_index": 1, "model": "gemini-4-neon-high",
            "input_tokens": 1000000, "cache_read_tokens": 1000000, "output_tokens": 100000,
        }));
        let metrics = acc.finish();
        let cost = metrics
            .cost_usd
            .expect("Neon High has a published base rate");
        assert!((cost - 4.65).abs() < 1e-12);
        assert!(!metrics.cost_partial);
        assert_eq!(metrics.cache_read_tokens, 1000000);

        acc.push(&json!({
            "type": "PLANNER_RESPONSE", "step_index": 2, "model": "gemini-4-neon-unknown",
            "input_tokens": 1000000,
        }));
        let mixed = acc.finish();
        assert_eq!(mixed.cost_usd, metrics.cost_usd);
        assert!(mixed.cost_partial);
    }

    #[test]
    fn tool_calling_planner_response_emits_answer_timing_on_next_generic_step() {
        let mut acc = MetricsAcc::default();
        acc.push(&json!({
            "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
            "created_at": "2026-12-07T15:00:00Z", "content": "run tests"
        }));
        assert!(acc.answer().is_none());

        acc.push(&json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-12-07T15:00:00Z", "model": "gemini-4-neon-high",
            "input_tokens": 1000, "cache_read_tokens": 500, "output_tokens": 400,
            "tool_calls": [{"name": "run_command", "args": {"CommandLine": "cargo test"}}]
        }));
        assert!(
            acc.answer().is_none(),
            "waiting for tool dispatch timestamp"
        );

        acc.push(&json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-12-07T15:00:10Z", "content": "Command exited with code 0."
        }));
        let timed = acc.answer().expect("closed by immediate GENERIC step");
        assert_eq!(timed.model, "gemini-4-neon-high");
        assert_eq!(timed.output_tokens, Some(400));
        assert_eq!(timed.last.unwrap() - timed.sent.unwrap(), 10.0);
        assert!(timed
            .id
            .starts_with("agy/2026-12-07T15:00:00Z/1/1000/500/400"));

        // Final text-only reply followed by a later USER_INPUT must never emit timing.
        acc.push(&json!({
            "step_index": 3, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-12-07T15:00:12Z", "model": "gemini-4-neon-high",
            "input_tokens": 1200, "output_tokens": 500, "content": "All green."
        }));
        assert!(acc.answer().is_none());
        acc.push(&json!({
            "step_index": 4, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
            "created_at": "2026-12-07T15:05:00Z", "content": "thanks"
        }));
        assert!(acc.answer().is_none());

        // ERROR, CANCELED, or RUNNING planner step must not emit timing.
        for bad_status in ["ERROR", "CANCELED", "RUNNING"] {
            acc.push(&json!({
                "step_index": 5, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": bad_status,
                "created_at": "2026-12-07T15:05:00Z", "model": "gemini-4-neon-high",
                "input_tokens": 100, "output_tokens": 250,
                "tool_calls": [{"name": "read_file", "args": {"Path": "a"}}]
            }));
            acc.push(&json!({
                "step_index": 6, "source": "MODEL", "type": "GENERIC", "status": "DONE",
                "created_at": "2026-12-07T15:05:05Z", "content": "ok"
            }));
            assert!(acc.answer().is_none(), "status={bad_status}");
        }

        // u64::MAX step_index must not overflow or match a GENERIC step lacking step_index
        // (where both sides would be None).
        for next_step in [
            json!({
                "step_index": 0, "source": "MODEL", "type": "GENERIC", "status": "DONE",
                "created_at": "2026-12-07T15:06:05Z", "content": "ok"
            }),
            json!({
                "source": "MODEL", "type": "GENERIC", "status": "DONE",
                "created_at": "2026-12-07T15:06:05Z", "content": "ok"
            }),
        ] {
            acc.push(&json!({
                "step_index": u64::MAX, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "created_at": "2026-12-07T15:06:00Z", "model": "gemini-4-neon-high",
                "input_tokens": 100, "output_tokens": 250,
                "tool_calls": [{"name": "read_file", "args": {"Path": "a"}}]
            }));
            acc.push(&next_step);
            assert!(acc.answer().is_none(), "next={next_step}");
        }

        // Model-less projections keep their tokens in the unassigned bucket without emitting
        // a blank-model AnswerTiming sample.
        let mut modelless = MetricsAcc::default();
        modelless.push(&json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-12-07T15:07:00Z",
            "input_tokens": 200, "output_tokens": 300,
            "tool_calls": [{"name": "run_command", "args": {"CommandLine": "true"}}]
        }));
        modelless.push(&json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-12-07T15:07:05Z", "content": "Command exited with code 0."
        }));
        assert!(modelless.answer().is_none());
        assert_eq!(modelless.finish().per_model[""].output, 300);
    }

    #[test]
    fn malformed_line_clears_transient_state_and_cursor_round_trips_pending_answer() {
        let mut acc = MetricsAcc::default();
        acc.push(&json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-12-07T15:00:00Z", "model": "gemini-4-neon-high",
            "input_tokens": 500, "output_tokens": 300,
            "tool_calls": [{"name": "run_command", "args": {"CommandLine": "true"}}]
        }));
        // Save state across the PLANNER_RESPONSE -> GENERIC boundary and restore into a fresh acc.
        let saved = acc.state();
        let mut resumed = MetricsAcc::default();
        resumed.restore(&saved);
        resumed.push(&json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-12-07T15:00:06Z", "content": "Command exited with code 0."
        }));
        let timed = resumed.answer().expect("pending answer survives restore");
        assert_eq!(timed.output_tokens, Some(300));
        assert_eq!(timed.last.unwrap() - timed.sent.unwrap(), 6.0);
        assert_eq!(resumed.finish().output_tokens, 300);

        // A malformed line right after a closed answer must clear it (no duplicate emission).
        resumed.malformed_line();
        assert!(resumed.answer().is_none());
        assert_eq!(resumed.finish().extra.get("malformed_lines"), Some(&1));

        // A malformed line between PLANNER_RESPONSE and GENERIC invalidates the pending answer.
        acc.malformed_line();
        acc.push(&json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-12-07T15:00:06Z", "content": "Command exited with code 0."
        }));
        assert!(acc.answer().is_none());
    }
}
