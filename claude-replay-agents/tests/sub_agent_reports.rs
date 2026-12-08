//! #s918: a sub-agent is told of its own children's reports only by the pickup (a meta `user`
//! record of origin `task-notification`, or mid-turn a `queued_command` attachment of that mode),
//! never by the queue's enqueue a root reads. On a sub-agent's own page each child then ends at its
//! report, and a fold restored from a cache at any resume point reads it as a cold fold does.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    engine::{build_sub_agents, meta_stream::align, session::InMemoryStore},
    model::Block,
    SessionAccumulator,
};
use serde_json::{json, Value};

/// Told by the meta record, between turns.
const ONE: &str = "ac918one";
/// Told by the attachment, mid-turn.
const TWO: &str = "ac918two";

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

fn spawn(call: &str, agent: &str, s: u32) -> [String; 2] {
    [
        side(
            json!({"type": "assistant", "timestamp": at(s), "message": {"role": "assistant", "content": [{"type": "tool_use", "id": call, "name": "Agent", "input": {"subagent_type": "general-purpose", "description": "survey", "prompt": "go", "run_in_background": true}}]}}),
        ),
        side(
            json!({"type": "user", "timestamp": at(s + 1), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": call, "content": "Async agent launched successfully."}]}, "toolUseResult": {"agentId": agent, "status": "async_launched"}}),
        ),
    ]
}

fn report(agent: &str, call: &str) -> String {
    format!(
        "<task-notification>\n<task-id>{agent}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<status>completed</status>\n<summary>Agent \"survey\" finished</summary>\n<result>all done</result>\n</task-notification>"
    )
}

fn transcript() -> Vec<String> {
    let mut lines = vec![prompt("survey the nests", 0)];
    lines.extend(spawn("toolu_c1", ONE, 1));
    lines.extend(spawn("toolu_c2", TWO, 3));
    lines.extend([
        reply(5),
        prompt("and the far shore too", 6),
        side(
            json!({"type": "assistant", "timestamp": at(50), "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_r1", "name": "Read", "input": {"file_path": "/tmp/skua/shore.txt"}}]}}),
        ),
        // Stamped when the report was queued, before the last call or result written ahead of it,
        // as all 5,213 on denali are. Most sit right after a tool result; this one sits after the
        // call, the rarer place (9 of them), which holds the call's result apart from it.
        side(
            json!({"type": "attachment", "timestamp": at(49), "attachment": {"type": "queued_command", "commandMode": "task-notification", "prompt": report(TWO, "toolu_c2")}}),
        ),
        side(
            json!({"type": "user", "timestamp": at(52), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_r1", "content": "2 nests"}]}}),
        ),
        reply(53),
        side(
            json!({"type": "user", "timestamp": at(60), "isMeta": true, "origin": {"kind": "task-notification", "producer": "session-task"}, "message": {"role": "user", "content": format!("[SYSTEM NOTIFICATION - NOT USER INPUT]\nThis is an automated background-task event.\n\n{}", report(ONE, "toolu_c1"))}}),
        ),
        reply(61),
    ]);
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

fn running(acc: &SessionAccumulator, id: &str) -> bool {
    let meta = acc.session_meta();
    let child = meta.children.iter().find(|c| c.id == id);
    child.unwrap_or_else(|| panic!("{id} spawned")).running
}

#[test]
fn a_sub_agents_children_end_at_their_reports() {
    let lines = transcript();
    let n = lines.len();
    let spawned = fold(&lines[..7]);
    assert!(running(&spawned, ONE) && running(&spawned, TWO));

    // The attachment's report, picked up mid-turn, ends its agent before the turn's tool result.
    let mid = fold(&lines[..10]);
    assert!(running(&mid, ONE));
    assert!(!running(&mid, TWO));
    assert!(running(&fold(&lines[..n - 2]), ONE));

    let after = fold(&lines);
    let blocks = after.fold().0;
    let index = build_sub_agents(&blocks);
    for id in [ONE, TWO] {
        assert!(index[id].status.is_terminal(), "{id}: {blocks:#?}");
        assert!(!running(&after, id), "{id}");
        assert!(blocks.iter().any(|b| matches!(
            b,
            Block::AgentDone { agent_id, agent_type, .. } if agent_id == id && agent_type == "general-purpose"
        )));
    }
}

/// Points after a spawn committed and before its report are where the restored fold must take the
/// child's id and type from the meta stream's spawn map.
#[test]
fn a_sub_agents_children_read_the_same_from_every_resume_point() {
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let lines = transcript();
    let cold = fold(&lines);
    let expected = cold.fold().0;
    let expected_meta = cold.session_meta();
    let mut between = 0;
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
        let spawns = held
            .iter()
            .filter(|b| matches!(b, Block::SubAgent(_)))
            .count();
        let dones = held
            .iter()
            .filter(|b| matches!(b, Block::AgentDone { .. }))
            .count();
        if spawns == 2 && dones < 2 {
            between += 1;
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
        between >= 2,
        "the test must resume with both spawns committed and a report not, at more than one point ({between})"
    );
}
