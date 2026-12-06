//! #s882: the census of the keys inside `message.usage`, through the adapters, in a process of its
//! own. The switch that turns the per-record census on is the process's, and the adapters' own
//! cases turn it on and never off, so the case that it stays silent while the sweep is not
//! watching can only be told here, where nothing else runs.
use claude_replay_agents::adapters::QoderAdapter;
use claude_replay_agents::{ClaudeAdapter, QwenworkAdapter};
use claude_replay_engine::{adapter::TranscriptAdapter, unknown, SessionAccumulator};

/// A Claude Code answer whose usage carries every key the census knows, one it does not, and
/// `fallback_credit` with a value.
const CLAUDE: &str = r#"{"type":"assistant","version":"2.1.337","sessionId":"s-s882-claude","uuid":"a1","timestamp":"2026-12-06T01:00:00Z","message":{"id":"m1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":1,"service_tier":"standard","cache_creation":{"ephemeral_1h_input_tokens":0,"ephemeral_5m_input_tokens":0},"inference_geo":"global","speed":"standard","output_tokens_details":{"thinking_tokens":0},"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0},"iterations":[{"type":"message"}],"fallback_credit":0.25,"overage_credit_s882":0},"content":[{"type":"text","text":"hi"}]}}"#;

/// The same answer with `fallback_credit` null, as every Claude Code record on denali has it.
fn claude_null_fallback() -> String {
    CLAUDE
        .replace(r#""fallback_credit":0.25"#, r#""fallback_credit":null"#)
        .replace(r#","overage_credit_s882":0"#, "")
}

/// An answer in the credit-billed shape Qoder and QoderWork write.
const CREDITED: &str = r#"{"type":"assistant","version":"1.1.86","sessionId":"s-s882-qoder","uuid":"a2","timestamp":"2026-12-06T01:00:01Z","message":{"id":"m2","role":"assistant","model":"auto","usage":{"input_tokens":0,"output_tokens":0,"credits":2.5,"original_credits":2.5,"billable":true,"request_id":"r1","cost_usd":0.5},"content":[{"type":"text","text":"hi"}]}}"#;

/// The `record.key` rows naming a key inside usage, sorted, after folding `line` through `adapter`.
fn usage_rows(adapter: &'static dyn TranscriptAdapter, line: &str) -> Vec<(String, String)> {
    unknown::reset();
    let mut acc = SessionAccumulator::new(adapter);
    acc.advance_at(0, line);
    let _ = acc.fold();
    let mut rows: Vec<(String, String)> = unknown::snapshot()
        .into_iter()
        .filter(|s| s.at.as_str() == "record.key" && s.name.contains(".usage."))
        .map(|s| (s.agent.to_string(), s.name))
        .collect();
    rows.sort();
    rows
}

fn claude_rows(names: &[&str]) -> Vec<(String, String)> {
    names
        .iter()
        .map(|n| ("claude".to_string(), n.to_string()))
        .collect()
}

#[test]
fn a_new_usage_key_is_a_record_key_row_only_while_the_sweep_watches() {
    unknown::watch_keys(false);
    assert_eq!(
        usage_rows(&ClaudeAdapter, CLAUDE),
        vec![],
        "an ordinary parse reports nothing"
    );

    unknown::watch_keys(true);
    assert_eq!(
        usage_rows(&ClaudeAdapter, CLAUDE),
        claude_rows(&[
            "assistant.usage.fallback_credit",
            "assistant.usage.overage_credit_s882"
        ]),
        "the new key and a fallback credit with a value; every known key beside them is silent"
    );
    assert_eq!(
        usage_rows(&ClaudeAdapter, &claude_null_fallback()),
        vec![],
        "a null fallback credit is known"
    );
    assert_eq!(
        usage_rows(
            &ClaudeAdapter,
            &claude_null_fallback()
                .replace(r#""inference_geo":"global""#, r#""inference_geo":"eu""#)
                .replace(r#""web_search_requests":0"#, r#""web_search_requests":2"#)
        ),
        claude_rows(&[
            "assistant.usage.inference_geo",
            "assistant.usage.server_tool_use"
        ]),
        "a region nothing prices and a web search (unpriced) are news"
    );
    assert_eq!(
        usage_rows(
            &ClaudeAdapter,
            &claude_null_fallback()
                .replace(r#""inference_geo":"global""#, r#""inference_geo":"us""#)
        ),
        vec![],
        "a US-only request is known: the cost prices it 1.1x (#s883)"
    );
    assert_eq!(
        usage_rows(&ClaudeAdapter, CREDITED),
        claude_rows(&[
            "assistant.usage.billable",
            "assistant.usage.cost_usd",
            "assistant.usage.credits",
            "assistant.usage.original_credits",
            "assistant.usage.request_id",
        ]),
        "the family's keys on a Claude Code record mean its format moved"
    );
    assert_eq!(
        usage_rows(&QoderAdapter, CREDITED),
        vec![],
        "the Qoder store's own keys are known to its adapter"
    );
    assert_eq!(
        usage_rows(&QwenworkAdapter, CREDITED),
        vec![],
        "and to the family's"
    );
    unknown::watch_keys(false);
    unknown::reset();
}
