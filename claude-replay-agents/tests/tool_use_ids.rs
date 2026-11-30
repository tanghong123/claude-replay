//! #s792: an adapter whose usage unit is one API call (`UsageKind::Call`) gives each tool call its
//! own id in `Message::ToolUse`, as `decode_line` emits it. A consumer that merges readings of one
//! transcript (agent-metrics counts tool calls across readings by that id) can then place each call
//! once. The unit kind speaks of USAGE ids only, so this pins the tool-call side for every adapter
//! that declares `Call`, and refuses a new one that brings no fixture here. Codex reads a running
//! counter (`CounterReading`) and is not held to it: it fills a call id its rollout leaves out with a
//! constant, and a consumer keeps a per-bucket maximum there.

use claude_replay_agents::REGISTRY;
use claude_replay_core::Agent;
use claude_replay_engine::seam::{Message, UsageKind};
use std::collections::HashSet;

/// Claude Code's records, which the Qoder family's decoders read too (one decoder, the family's
/// own record types and keys added): a call alone on its line, two calls on one line, a call the
/// model made server-side (the advisor), each answered.
const CLAUDE_SHAPED: &[&str] = &[
    r#"{"type":"user","cwd":"/work","timestamp":"2026-11-30T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Look around"}]}}"#,
    r#"{"type":"assistant","cwd":"/work","timestamp":"2026-11-30T10:00:01Z","message":{"id":"msg_1","role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_01","name":"Bash","input":{"command":"ls"}}]}}"#,
    r#"{"type":"user","cwd":"/work","timestamp":"2026-11-30T10:00:02Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_01","content":"README.md"}]}}"#,
    r#"{"type":"assistant","cwd":"/work","timestamp":"2026-11-30T10:00:03Z","message":{"id":"msg_2","role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_02","name":"Read","input":{"file_path":"/work/README.md"}},{"type":"tool_use","id":"toolu_03","name":"Grep","input":{"pattern":"x"}}]}}"#,
    r#"{"type":"user","cwd":"/work","timestamp":"2026-11-30T10:00:04Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_02","content":"hello"},{"type":"tool_result","tool_use_id":"toolu_03","content":"no matches"}]}}"#,
    r#"{"type":"assistant","cwd":"/work","timestamp":"2026-11-30T10:00:05Z","message":{"id":"msg_3","role":"assistant","content":[{"type":"server_tool_use","id":"srvtoolu_04","name":"advisor","input":{}}]}}"#,
    r#"{"type":"assistant","cwd":"/work","timestamp":"2026-11-30T10:00:06Z","message":{"id":"msg_3","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}"#,
];

/// Antigravity's steps: two calls in one planner step, one in a later step.
const ANTIGRAVITY: &[&str] = &[
    r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-11-30T10:00:00Z","content":"<USER_REQUEST>Look around</USER_REQUEST>"}"#,
    r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-11-30T10:00:01Z","tool_calls":[{"name":"run_command","args":{"CommandLine":"ls"}},{"name":"read_file","args":{"Path":"README.md"}}],"model":"gemini-test","input_tokens":7,"output_tokens":3}"#,
    r#"{"step_index":2,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-11-30T10:00:02Z","content":"README.md"}"#,
    r#"{"step_index":3,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-11-30T10:00:03Z","content":"hello"}"#,
    r#"{"step_index":4,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-11-30T10:00:04Z","tool_calls":[{"name":"grep_search","args":{"Query":"x"}}],"model":"gemini-test","input_tokens":9,"output_tokens":2}"#,
    r#"{"step_index":5,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-11-30T10:00:05Z","content":"Done.","model":"gemini-test","input_tokens":4,"output_tokens":1}"#,
];

/// The fixture for an adapter, and how many tool calls it makes, or None for one this file does not
/// know yet.
fn fixture(agent: Agent) -> Option<(&'static [&'static str], usize)> {
    match agent {
        a if a == Agent::CLAUDE
            || a == Agent::QODER
            || a == Agent::QODERWORK
            || a == Agent::QWENWORK =>
        {
            Some((CLAUDE_SHAPED, 4))
        }
        a if a == Agent::ANTIGRAVITY => Some((ANTIGRAVITY, 3)),
        _ => None,
    }
}

#[test]
fn every_call_kind_adapter_gives_each_tool_call_its_own_id() {
    let mut checked = Vec::new();
    for adapter in REGISTRY {
        if adapter.metrics_acc().usage_kind() != Some(UsageKind::Call) {
            continue;
        }
        let agent = adapter.agent();
        let Some((lines, calls)) = fixture(agent) else {
            panic!(
                "{agent:?} declares UsageKind::Call: give it a fixture here, or say in UsageKind's \
                 docs why its tool calls carry no id of their own"
            );
        };
        let mut cwd = String::new();
        let mut out = Vec::new();
        for line in lines {
            adapter.decode_line(line, &mut cwd, &mut out);
        }
        let ids: Vec<&str> = out
            .iter()
            .filter_map(|m| match m {
                Message::ToolUse { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            ids.len(),
            calls,
            "{agent:?}: every call in the fixture is a ToolUse: {ids:?}"
        );
        assert!(
            ids.iter().all(|id| !id.is_empty()),
            "{agent:?}: each call carries an id: {ids:?}"
        );
        let distinct: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            distinct.len(),
            ids.len(),
            "{agent:?}: no two calls share an id: {ids:?}"
        );
        // The same transcript read again names its calls the same way, so a second reading places
        // each call where the first did.
        let mut again = Vec::new();
        for line in lines {
            adapter.decode_line(line, &mut String::new(), &mut again);
        }
        let ids_again: Vec<&str> = again
            .iter()
            .filter_map(|m| match m {
                Message::ToolUse { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            ids_again, ids,
            "{agent:?}: a second reading gives the same ids"
        );
        checked.push(agent);
    }
    for agent in [
        Agent::CLAUDE,
        Agent::QODER,
        Agent::QODERWORK,
        Agent::QWENWORK,
        Agent::ANTIGRAVITY,
    ] {
        assert!(
            checked.contains(&agent),
            "{agent:?} was checked as a Call-kind adapter: {checked:?}"
        );
    }
}
