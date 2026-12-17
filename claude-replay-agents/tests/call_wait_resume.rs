//! #s1107: a call's wait (`ToolExecution::wait`, its `call-started` record's time minus its call
//! record's) reads the same from every resume point as from a cold fold. A durable resume begins
//! at a line that may open a turn, and a `call-started` usually comes before its call's record, so
//! a resume point can fall between the two, a queued prompt picked up there being such a line.
//! The cached `--json` dump and the live page both fold by resume. Fixtures by hand.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{adapter::TranscriptAdapter, model::Block, SessionAccumulator};
use serde_json::{json, Value};

fn at(ms: u64) -> String {
    format!(
        "2026-12-17T01:{:02}:{:02}.{:03}Z",
        ms / 60_000,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn prompt(text: &str, ms: u64) -> String {
    json!({"type": "user", "cwd": "/w", "timestamp": at(ms), "message": {"role": "user", "content": text}})
        .to_string()
}

fn queued(text: &str, ms: u64) -> String {
    json!({"type": "attachment", "timestamp": at(ms), "attachment": {"type": "queued_command",
        "commandMode": "prompt", "origin": {"kind": "human"}, "prompt": text}})
    .to_string()
}

fn started(id: &str, cmd: &str, ms: u64) -> String {
    json!({"type": "call-started", "sessionId": "s", "timestamp": at(ms), "toolUseId": id,
        "name": "Bash", "input": {"command": cmd}, "promptUuid": "u1", "lastRowUuid": "u1"})
    .to_string()
}

fn call(id: &str, cmd: &str, ms: u64) -> String {
    json!({"type": "assistant", "timestamp": at(ms), "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": cmd}}]}})
    .to_string()
}

fn result(id: &str, ms: u64) -> String {
    json!({"type": "user", "timestamp": at(ms), "message": {"role": "user",
        "content": [{"type": "tool_result", "tool_use_id": id, "content": "42"}]}})
    .to_string()
}

fn reply(text: &str, ms: u64) -> String {
    json!({"type": "assistant", "timestamp": at(ms), "message": {"role": "assistant",
        "content": [{"type": "text", "text": text}]}})
    .to_string()
}

fn fold(lines: &[String]) -> SessionAccumulator {
    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut offset = 0;
    for line in lines {
        acc.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    acc
}

/// Every call's `wait` in `blocks`, by its target, as JSON (`null` for none).
fn waits(blocks: &[Block]) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::ToolUse {
                target, execution, ..
            } => out.push((
                target.clone(),
                execution
                    .as_ref()
                    .map(|e| serde_json::to_value(e.wait).unwrap())
                    .unwrap_or(Value::Null),
            )),
            Block::Thinking { tools, .. } => out.extend(waits(tools)),
            _ => {}
        }
    }
    out
}

/// Resume from every resume point a fold of each prefix leaves, persisted as the durable cache
/// keeps it, and fold the rest: the blocks, waits included, equal a cold fold's. Returns the byte
/// offsets resumed from.
fn resumes_read_as_a_cold_fold(lines: &[String]) -> std::collections::BTreeSet<u64> {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let expected = fold(lines).fold().0;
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
        points.insert(aligned.resume.replay_from);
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
        let blocks = run.fold().0;
        assert_eq!(
            waits(&blocks),
            waits(&expected),
            "the waits, resumed from byte {} (cut after line {split})",
            aligned.resume.replay_from
        );
        assert_eq!(
            blocks, expected,
            "resumed from byte {} (cut after line {split})",
            aligned.resume.replay_from
        );
    }
    points
}

/// The byte offset line `i` starts at.
fn offset_of(lines: &[String], i: usize) -> u64 {
    lines[..i].iter().map(|l| l.len() as u64 + 1).sum()
}

/// The usual file order, a `call-started` before its call's record, over three turns, cut at
/// every line.
#[test]
fn a_wait_reads_the_same_from_every_resume_point() {
    let lines = vec![
        prompt("count the north terns", 0),
        started("b1", "count-terns --north", 6_600),
        call("b1", "count-terns --north", 5_000),
        result("b1", 8_250),
        reply("Forty-two.", 9_000),
        prompt("and the south", 10_000),
        started("b2", "count-terns --south", 12_000),
        call("b2", "count-terns --south", 11_000),
        result("b2", 13_000),
        reply("Seven.", 14_000),
        prompt("thanks", 15_000),
        reply("Welcome.", 16_000),
    ];
    let cold = waits(&fold(&lines).fold().0);
    assert_eq!(
        cold,
        vec![
            (
                "count-terns --north".to_string(),
                json!({"secs": 1, "nanos": 600_000_000})
            ),
            (
                "count-terns --south".to_string(),
                json!({"secs": 1, "nanos": 0})
            ),
        ],
        "the cold fold's waits"
    );
    let points = resumes_read_as_a_cold_fold(&lines);
    assert!(
        points.iter().filter(|&&p| p > 0).count() >= 2,
        "resume points compared: {points:?}"
    );
}

/// A resume point between a `call-started` and its call's record: the person's prompt, queued
/// while the call waited, picked up between the two. The fold carries the held start across it.
#[test]
fn a_wait_survives_a_resume_point_between_its_call_started_and_its_call() {
    let lines = vec![
        prompt("count the terns", 0),
        reply("Counting.", 1_000),
        started("b1", "count-terns --north", 6_600),
        queued("and the skuas too", 6_800),
        call("b1", "count-terns --north", 5_000),
        result("b1", 8_250),
        reply("Forty-two terns; now the skuas.", 9_000),
        prompt("thanks", 10_000),
        reply("Welcome.", 11_000),
    ];
    let cold = waits(&fold(&lines).fold().0);
    assert_eq!(
        cold,
        vec![(
            "count-terns --north".to_string(),
            json!({"secs": 1, "nanos": 600_000_000})
        )],
        "the cold fold's wait"
    );
    let points = resumes_read_as_a_cold_fold(&lines);
    assert!(
        points.contains(&offset_of(&lines, 3)),
        "a resume point at the queued prompt, between the call-started and the call: {points:?}"
    );
}
