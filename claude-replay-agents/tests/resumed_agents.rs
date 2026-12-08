//! #s912: a sub-agent given more work after it reported reads as running until its next report.
//! Claude Code resumes a stopped background agent on a `SendMessage` to it, says so in the result
//! (`resumedAgentId`), and sends another task notification when that round ends. The fold reads
//! the resume onto the call (`ToolUse::resumes`), and the sub-agent index, the live header and the
//! meta stream a resumed fold restores from all read the agent as running between the two.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    engine::build_sub_agents,
    model::{AgentStatus, Block},
    SessionAccumulator,
};
use serde_json::{json, Value};

const AGENT: &str = "a5e1f0c2b9d84a7e3";

fn at(s: u32) -> String {
    format!("2026-12-08T09:00:{s:02}.000Z")
}

fn prompt(text: &str, s: u32) -> String {
    json!({"type": "user", "timestamp": at(s), "message": {"role": "user", "content": text}})
        .to_string()
}

fn reply(s: u32) -> String {
    json!({"type": "assistant", "timestamp": at(s),
           "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "noted"}]}})
    .to_string()
}

fn call(id: &str, name: &str, input: Value, s: u32) -> String {
    json!({"type": "assistant", "timestamp": at(s),
           "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
    .to_string()
}

fn result(id: &str, tur: Value, s: u32) -> String {
    let text = tur.to_string();
    json!({"type": "user", "timestamp": at(s), "toolUseResult": tur,
           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}})
    .to_string()
}

/// The agent's report, as the client delivers it: queued, then taken up.
fn report(s: u32) -> [String; 2] {
    let note = format!(
        "<task-notification>\n<task-id>{AGENT}</task-id>\n<tool-use-id>toolu_spawn</tool-use-id>\n<status>completed</status>\n<summary>Agent \"survey\" finished</summary>\n<result>done</result>\n</task-notification>"
    );
    [
        json!({"type": "queue-operation", "operation": "enqueue", "timestamp": at(s), "content": note}).to_string(),
        json!({"type": "queue-operation", "operation": "dequeue", "timestamp": at(s)}).to_string(),
    ]
}

/// A message to the agent and the client's receipt for it.
fn send(id: &str, receipt: Value, s: u32) -> [String; 2] {
    [
        call(
            id,
            "SendMessage",
            json!({"to": AGENT, "summary": "one more pass", "message": "Check the other folder too."}),
            s,
        ),
        result(id, receipt, s),
    ]
}

fn resumed_receipt() -> Value {
    json!({"success": true, "message": "Resuming agent a5e1f0c", "resumedAgentId": AGENT, "revivedAgentId": AGENT})
}

/// Up to the agent working again: spawned in the background, reported, then sent more work.
fn until_resumed() -> Vec<String> {
    let mut lines = vec![
        prompt("survey the repo", 1),
        call(
            "toolu_spawn",
            "Agent",
            json!({"subagent_type": "general-purpose", "description": "survey", "prompt": "go", "run_in_background": true}),
            2,
        ),
        result(
            "toolu_spawn",
            json!({"agentId": AGENT, "status": "async_launched"}),
            3,
        ),
        reply(4),
    ];
    lines.extend(report(5));
    lines.extend([prompt("ask it for one more pass", 6)]);
    lines.extend(send("toolu_send", resumed_receipt(), 7));
    lines.extend([reply(8), prompt("how is it going?", 9), reply(10)]);
    lines
}

/// And on to its second report.
fn until_reported_again() -> Vec<String> {
    let mut lines = until_resumed();
    lines.extend(report(11));
    lines.extend([prompt("thanks", 12), reply(13)]);
    lines
}

fn fold(lines: &[String]) -> SessionAccumulator {
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut acc = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in lines {
        acc.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    acc
}

fn resumes(blocks: &[Block]) -> Vec<Option<String>> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::ToolUse { name, resumes, .. } if name == "SendMessage" => Some(resumes.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_resumed_agent_reads_running_until_its_next_report() {
    let working = fold(&until_resumed());
    let blocks = working.fold().0;
    assert_eq!(resumes(&blocks), [Some(AGENT.to_string())]);
    let index = build_sub_agents(&blocks);
    assert_eq!(
        index[AGENT].status,
        AgentStatus::AsyncLaunched,
        "{blocks:#?}"
    );
    assert_eq!(index[AGENT].done_at, None);
    let meta = working.session_meta();
    assert_eq!(meta.children.len(), 1);
    assert!(meta.children[0].running, "the header reads it working");

    let finished = fold(&until_reported_again());
    let blocks = finished.fold().0;
    let index = build_sub_agents(&blocks);
    assert_eq!(index[AGENT].status, AgentStatus::Completed);
    let last_report = blocks
        .iter()
        .rposition(|b| matches!(b, Block::AgentDone { .. }))
        .unwrap();
    assert_eq!(index[AGENT].done_at, Some(last_report), "the second report");
    assert!(!finished.session_meta().children[0].running);
}

/// Only a receipt that names the agent it resumed reopens it: a message the client queued for an
/// agent still working, one that did not go, and one that waited for the agent's report inline
/// (#s456) reopen nothing.
#[test]
fn only_a_receipt_naming_the_resumed_agent_reopens_it() {
    let queued = json!({"success": true, "message": format!("Message queued for delivery to {AGENT} at its next tool round.")});
    let failed = json!({"success": false, "message": "not delivered", "resumedAgentId": AGENT});
    let inline = json!({"success": true, "message": "Resumed agent. Its final report follows this line.",
                        "inlineHandback": {"displayName": "survey", "content": [{"type": "text", "text": "done"}],
                                           "harnessNoteCount": 0, "harnessTailCount": 0}});
    let blank = json!({"success": true, "message": "Resuming agent", "resumedAgentId": " "});
    for (what, receipt) in [
        ("queued", queued),
        ("failed", failed),
        ("inline", inline),
        ("blank", blank),
    ] {
        let mut lines = until_resumed();
        let at = lines
            .iter()
            .position(|l| l.contains("\"toolu_send\"") && l.contains("toolUseResult"))
            .unwrap();
        lines[at] = result("toolu_send", receipt, 7);
        let acc = fold(&lines);
        let blocks = acc.fold().0;
        assert_eq!(resumes(&blocks), [None], "{what}");
        assert!(
            build_sub_agents(&blocks)[AGENT].status.is_terminal(),
            "{what}"
        );
        assert!(!acc.session_meta().children[0].running, "{what}");
    }
}

/// A fold restored from a cache at any resume point reads the agent as a cold fold does: running
/// between the resume and the next report, ended after it. A point after the resuming turn
/// committed and before the second report is the one only `AgentEvent::Resumed` gets right.
#[test]
fn a_resumed_agent_reads_the_same_from_every_resume_point() {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    for lines in [until_resumed(), until_reported_again()] {
        let cold = fold(&lines);
        let expected = cold.fold().0;
        let expected_meta = cold.session_meta();
        let mut between = false;
        for split in 1..=lines.len() {
            let mut acc = SessionAccumulator::new(adapter);
            let mut records = Vec::new();
            let mut offset = 0;
            for line in &lines[..split] {
                acc.advance_at(offset, line);
                offset += line.len() as u64 + 1;
                records.extend(acc.drain_meta());
            }
            let committed = acc.committed_tail(0);
            // Through the bytes a cache holds, as a restart reads them.
            let saved = serde_json::to_vec(&committed).unwrap();
            let loaded: Vec<Block> = serde_json::from_slice(&saved).unwrap();
            let records: Vec<_> = records
                .iter()
                .map(|r| serde_json::from_slice(&serde_json::to_vec(r).unwrap()).unwrap())
                .collect();
            let Some(aligned) = align(&records, committed.len()).unwrap() else {
                continue;
            };
            let held = &loaded[..aligned.committed];
            if resumes(held).iter().any(Option::is_some)
                && !held
                    .iter()
                    .skip_while(|b| {
                        !matches!(
                            b,
                            Block::ToolUse {
                                resumes: Some(_),
                                ..
                            }
                        )
                    })
                    .any(|b| matches!(b, Block::AgentDone { .. }))
            {
                between = true;
            }
            let mut run = SessionAccumulator::restore(
                adapter,
                InMemoryStore,
                held.to_vec(),
                aligned.meta,
                &aligned.resume,
            );
            let mut offset = 0;
            for line in &lines {
                if offset >= aligned.resume.replay_from {
                    run.advance_at(offset, line);
                }
                offset += line.len() as u64 + 1;
            }
            assert_eq!(run.fold().0, expected, "resumed at line {split}");
            assert_eq!(
                run.session_meta(),
                expected_meta,
                "header resumed at line {split}"
            );
        }
        assert!(
            between,
            "the test must resume with the resuming call committed and its report not"
        );
    }
}
