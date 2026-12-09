//! #s917 (Hong's choice on #s919): a background sub-agent often stops while work it started itself
//! still runs. Claude Code then reports it "is waiting on its own background work", under the
//! status `completed` it gives a finished report, wakes it when that work fires, and reports again.
//! From such a report until its next one the agent reads waiting: its report says `waiting` in the
//! fold, the index and `--json`, an idle wait is no active agent, a resume opens it again as
//! #s912's does, and a report that says it finished ends it. Fixtures by hand.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_core::{block_json::write_block_stream, parse_session_as, Agent};
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    engine::build_sub_agents,
    model::{AgentStatus, Block},
    SessionAccumulator,
};
use serde_json::{json, Value};

const AGENT: &str = "a9c4e2f7d1b6a3e58";

fn at(s: u32) -> String {
    format!("2026-12-08T09:{:02}:{:02}.000Z", s / 60, s % 60)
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

/// The agent's report, as the client delivers it: queued, then taken up. A report that waits
/// carries the note the client adds to one; the first report of a round names the spawn.
fn report(waiting: bool, first: bool, s: u32) -> [String; 2] {
    let summary = if waiting {
        "Agent \"survey\" is waiting on its own background work"
    } else {
        "Agent \"survey\" finished"
    };
    let spawn = if first {
        "<tool-use-id>toolu_spawn</tool-use-id>\n"
    } else {
        ""
    };
    let note = if waiting {
        "<note>This agent stopped with background work of its own still running.</note>\n"
    } else {
        ""
    };
    let text = format!(
        "<task-notification>\n<task-id>{AGENT}</task-id>\n{spawn}<status>completed</status>\n<summary>{summary}</summary>\n{note}<result>pass {s}</result>\n</task-notification>"
    );
    [
        json!({"type": "queue-operation", "operation": "enqueue", "timestamp": at(s), "content": text}).to_string(),
        json!({"type": "queue-operation", "operation": "dequeue", "timestamp": at(s)}).to_string(),
    ]
}

fn spawned() -> Vec<String> {
    vec![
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
    ]
}

/// Spawned, then reports waiting twice (woken by its own work between them), then finished.
fn rounds() -> Vec<Vec<String>> {
    let mut first = spawned();
    first.extend(report(true, true, 10));
    first.extend([prompt("anything yet?", 11), reply(12)]);
    let mut second = first.clone();
    second.extend(report(true, false, 40));
    let mut done = second.clone();
    done.extend(report(false, false, 70));
    done.extend([prompt("thanks", 71), reply(72)]);
    vec![first, second, done]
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

fn reports(blocks: &[Block]) -> Vec<AgentStatus> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::AgentDone { status, .. } => Some(*status),
            _ => None,
        })
        .collect()
}

#[test]
fn a_report_waiting_on_its_own_work_reads_waiting_until_one_says_it_finished() {
    let [first, second, done] = <[Vec<String>; 3]>::try_from(rounds()).unwrap();
    for (what, lines, expected) in [
        ("first report", first, vec![AgentStatus::Waiting]),
        (
            "woken, and waiting again",
            second,
            vec![AgentStatus::Waiting, AgentStatus::Waiting],
        ),
        (
            "finished",
            done,
            vec![
                AgentStatus::Waiting,
                AgentStatus::Waiting,
                AgentStatus::Completed,
            ],
        ),
    ] {
        let acc = fold(&lines);
        let blocks = acc.fold().0;
        assert_eq!(reports(&blocks), expected, "{what}");
        let index = build_sub_agents(&blocks);
        let last = *expected.last().unwrap();
        assert_eq!(index[AGENT].status, last, "{what}");
        let last_report = blocks
            .iter()
            .rposition(|b| matches!(b, Block::AgentDone { .. }))
            .unwrap();
        assert_eq!(
            index[AGENT].done_at,
            Some(last_report),
            "{what}: its latest report"
        );
        // An idle wait is no active agent where activity is read from the status: the TUI's
        // active agents (`view.rs` `active_agent_indices`) and the page's one-shot children
        // (`collect_child_refs`) count the index's non-terminal agents. The header's `running`
        // is cleared by any report, so it cannot tell, and is checked only for agreement.
        let active = index.values().filter(|m| !m.status.is_terminal()).count();
        assert_eq!(active, 0, "{what}: an idle wait is no active agent");
        let meta = acc.session_meta();
        assert_eq!(meta.children.len(), 1, "{what}");
        assert!(!meta.children[0].running, "{what}: the header agrees");
        // #s929: the header's child says waiting until the report that says it finished.
        assert_eq!(
            meta.children[0].waiting,
            last == AgentStatus::Waiting,
            "{what}: the header's waiting"
        );
    }
}

/// A message that resumes a waiting agent opens it again, as #s912 reads a resume after any
/// report, and its next report reads as that report says.
#[test]
fn a_resumed_waiting_agent_runs_until_its_next_report() {
    let mut lines = rounds().remove(0);
    lines.extend([
        call(
            "toolu_send",
            "SendMessage",
            json!({"to": AGENT, "summary": "one more pass", "message": "Check the other folder too."}),
            20,
        ),
        result(
            "toolu_send",
            json!({"success": true, "message": "Resuming agent", "resumedAgentId": AGENT}),
            21,
        ),
        reply(22),
    ]);
    let acc = fold(&lines);
    let blocks = acc.fold().0;
    assert_eq!(
        build_sub_agents(&blocks)[AGENT].status,
        AgentStatus::AsyncLaunched
    );
    assert!(acc.session_meta().children[0].running, "resumed: working");
    assert!(
        !acc.session_meta().children[0].waiting,
        "resumed: no longer waiting (#s929)"
    );
    lines.extend(report(false, false, 50));
    let acc = fold(&lines);
    let blocks = acc.fold().0;
    assert_eq!(
        build_sub_agents(&blocks)[AGENT].status,
        AgentStatus::Completed
    );
    assert!(!acc.session_meta().children[0].running, "finished");
    assert!(
        !acc.session_meta().children[0].waiting,
        "finished, not waiting"
    );
}

/// A fold restored from any point of the meta stream reads the reports as a cold one does.
#[test]
fn a_waiting_agent_reads_the_same_from_every_resume_point() {
    // #s929: ending waiting, so the header's `waiting` is compared too, and ending finished.
    // The waiting end goes on for two turns, so a resume point falls after its last report and the
    // restored header carries `waiting` from the stream rather than from the replay.
    let mut ends = rounds();
    let done = ends.pop().unwrap();
    let mut waiting = ends.pop().unwrap();
    waiting.extend([prompt("still there?", 41), reply(42)]);
    waiting.extend([prompt("fine", 43), reply(44)]);
    assert!(fold(&waiting).session_meta().children[0].waiting);
    resumes_read_as_a_cold_fold(&waiting);
    resumes_read_as_a_cold_fold(&done);
}

fn resumes_read_as_a_cold_fold(lines: &[String]) {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let cold = fold(lines);
    let expected = cold.fold().0;
    let expected_meta = cold.session_meta();
    let mut points = std::collections::BTreeSet::new();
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
        points.insert(aligned.committed);
        let mut run = SessionAccumulator::restore(
            adapter,
            InMemoryStore,
            loaded[..aligned.committed].to_vec(),
            aligned.meta,
            &aligned.resume,
        );
        let mut offset = 0;
        for line in lines {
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
        points.iter().filter(|&&at| at > 0).count() >= 2,
        "resume points compared: {points:?}"
    );
    // One of them restores the header from the stream past the last report (#s929).
    let last_report = expected
        .iter()
        .rposition(|b| matches!(b, Block::AgentDone { .. }))
        .unwrap();
    assert!(
        points.iter().any(|&at| at > last_report),
        "a resume point after the last report ({last_report}): {points:?}"
    );
}

/// `agent-replay --dump - --json` names the status of each report: `waiting`, then `completed`.
#[test]
fn the_block_stream_says_waiting() {
    let dir = std::env::temp_dir().join(format!("cr-s917-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("waiting.jsonl");
    std::fs::write(&path, rounds().pop().unwrap().join("\n") + "\n").unwrap();
    let session = parse_session_as(Agent::CLAUDE, &path).unwrap();
    let mut buf = Vec::new();
    write_block_stream(&session, &mut buf).unwrap();
    let words: Vec<String> = String::from_utf8(buf)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["done"] == true)
        .map(|v| v["status"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(words, ["waiting", "waiting", "completed"]);
    let _ = std::fs::remove_dir_all(&dir);
}
