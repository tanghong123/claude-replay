//! #s918: a sub-agent is told of its own children's reports only by the pickup (a meta `user`
//! record of origin `task-notification`, or a `queued_command` attachment of that mode), never by
//! the queue's enqueue a root reads. On a sub-agent's own page each child then ends at its report,
//! and a fold restored from a cache at any resume point reads it as a cold fold does.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    engine::{build_sub_agents, meta_stream::align, session::InMemoryStore},
    model::Block,
    SessionAccumulator,
};
use serde_json::{json, Value};

const CHILD: &str = "ac918one";

fn at(s: u32) -> String {
    format!("2026-12-08T10:{:02}:{:02}.000Z", s / 60, s % 60)
}

/// A record of the sub-agent's own transcript.
fn side(mut r: Value) -> String {
    let o = r.as_object_mut().unwrap();
    o.insert("isSidechain".into(), true.into());
    o.insert("agentId".into(), "a918".into());
    o.insert("sessionId".into(), "s-s918".into());
    o.insert("version".into(), "2.1.334".into());
    r.to_string()
}

fn prompt(text: &str, s: u32) -> String {
    side(json!({"type": "user", "timestamp": at(s), "message": {"role": "user", "content": text}}))
}

fn reply(s: u32) -> String {
    side(
        json!({"type": "assistant", "timestamp": at(s), "message": {"role": "assistant", "content": [{"type": "text", "text": "noted"}]}}),
    )
}

fn transcript() -> Vec<String> {
    let report = format!(
        "[SYSTEM NOTIFICATION - NOT USER INPUT]\nThis is an automated background-task event.\n\n<task-notification>\n<task-id>{CHILD}</task-id>\n<tool-use-id>toolu_c1</tool-use-id>\n<status>completed</status>\n<summary>Agent \"survey\" finished</summary>\n<result>all done</result>\n</task-notification>"
    );
    vec![
        prompt("survey the nests", 0),
        side(
            json!({"type": "assistant", "timestamp": at(1), "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_c1", "name": "Agent", "input": {"subagent_type": "general-purpose", "description": "survey", "prompt": "go", "run_in_background": true}}]}}),
        ),
        side(
            json!({"type": "user", "timestamp": at(2), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_c1", "content": "Async agent launched successfully."}]}, "toolUseResult": {"agentId": CHILD, "status": "async_launched"}}),
        ),
        reply(3),
        prompt("and the far shore too", 4),
        reply(5),
        side(
            json!({"type": "user", "timestamp": at(60), "isMeta": true, "origin": {"kind": "task-notification", "producer": "session-task"}, "message": {"role": "user", "content": report}}),
        ),
        reply(61),
    ]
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

#[test]
fn a_sub_agents_child_ends_at_its_report() {
    let lines = transcript();
    let before = fold(&lines[..lines.len() - 2]);
    assert!(before.session_meta().children[0].running);

    let after = fold(&lines);
    let blocks = after.fold().0;
    let index = build_sub_agents(&blocks);
    assert!(index[CHILD].status.is_terminal(), "{blocks:#?}");
    assert!(!after.session_meta().children[0].running);
    assert!(blocks.iter().any(|b| matches!(
        b,
        Block::AgentDone { agent_id, agent_type, .. } if agent_id == CHILD && agent_type == "general-purpose"
    )));
}

/// A point after the spawn committed and before the report is where the restored fold must take
/// the child's id and type from the meta stream's spawn map.
#[test]
fn a_sub_agents_child_reads_the_same_from_every_resume_point() {
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let lines = transcript();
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
        if held.iter().any(|b| matches!(b, Block::SubAgent(_)))
            && !held.iter().any(|b| matches!(b, Block::AgentDone { .. }))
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
        "the test must resume with the spawn committed and its report not"
    );
}
