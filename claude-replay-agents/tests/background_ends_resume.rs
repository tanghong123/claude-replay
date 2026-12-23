//! #s1221, #s1222: a background command's end is a row where its notice arrives, and nothing goes on
//! the command's own card. So one transcript gives the same blocks folded whole, in any two batches,
//! and resumed from a cache between the command and its end: with the end in the command's turn,
//! where it is a row of a run, and after that turn has closed, where it is a line of its own.
//! Fixtures by hand.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{adapter::TranscriptAdapter, model::Block, SessionAccumulator};
use serde_json::{json, Value};

fn at(s: u32) -> String {
    format!("2026-12-23T10:{:02}:{:02}.000Z", s / 60, s % 60)
}

fn prompt(text: &str, s: u32) -> Value {
    json!({"type": "user", "cwd": "/w", "timestamp": at(s), "message": {"role": "user", "content": text}})
}

fn reply(text: &str, s: u32) -> Value {
    json!({"type": "assistant", "timestamp": at(s), "message": {"role": "assistant",
        "content": [{"type": "text", "text": text}]}})
}

fn call(id: &str, name: &str, input: Value, out: &str, s: u32) -> [Value; 2] {
    [
        json!({"type": "assistant", "timestamp": at(s), "message": {"role": "assistant",
            "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}),
        json!({"type": "user", "timestamp": at(s + 1), "message": {"role": "user",
            "content": [{"type": "tool_result", "tool_use_id": id, "content": out}]}}),
    ]
}

/// A command started in the background, and its end: `mid` of a turn, or between two.
fn started(task: &str, s: u32) -> [Value; 2] {
    call(
        &format!("toolu_{task}"),
        "Bash",
        json!({"command": format!("count {task}"), "run_in_background": true}),
        "Command running in background",
        s,
    )
}

fn ended(task: &str, mid: bool, s: u32) -> Value {
    let notice = format!("<task-notification>\n<task-id>{task}</task-id>\n<status>failed</status>\n<summary>Background command \"count {task}\" failed with exit code 3</summary>\n</task-notification>");
    let given = json!({"taskId": task, "status": "completed",
        "statusMessage": format!("Exited with code 3. Full output: /tmp/skua/{task}.output"),
        "createdAt": at(1), "lastUpdatedAt": at(s),
        "result": {"content": [{"type": "text", "text": format!("{task}: 41 nests")}], "isError": true},
        "roundLayout": 2});
    if mid {
        json!({"type": "attachment", "timestamp": at(s), "yieldCallId": "toolu_y", "attachment":
            {"type": "queued_command", "commandMode": "task-notification", "prompt": notice, "taskDelivery": given}})
    } else {
        json!({"type": "user", "timestamp": at(s), "origin": {"kind": "task-notification"},
            "taskDelivery": given, "message": {"role": "user", "content": notice}})
    }
}

fn session() -> Vec<String> {
    let read = |id: &str, s: u32| {
        call(
            id,
            "Read",
            json!({"file_path": "/w/nests.txt"}),
            "1\tone",
            s,
        )
    };
    let mut v = vec![prompt("count the nests", 0)];
    v.extend(started("b1", 1));
    v.extend(started("b2", 3));
    v.extend(started("b3", 5));
    v.extend(read("toolu_r1", 7));
    // In the command's own turn, among its calls.
    v.push(ended("b1", true, 9));
    v.extend(read("toolu_r2", 10));
    v.push(reply("One is in.", 12));
    // The turn has closed: another turn's run takes the second, and the third comes between turns.
    v.push(prompt("and the eggs", 60));
    v.extend(read("toolu_r3", 61));
    v.push(ended("b2", true, 63));
    v.push(reply("Two are in.", 64));
    v.push(ended("b3", false, 120));
    v.push(reply("All three are in.", 121));
    v.push(prompt("thanks", 180));
    v.push(reply("Welcome.", 181));
    v.iter().map(Value::to_string).collect()
}

/// Every delivery in `blocks`, as its task, whether a run holds it and whether it is a line of its
/// own, by the serialized form, which names no variant.
fn rows(blocks: &[Block]) -> Vec<String> {
    let row = |b: &Block, how: &str| {
        let v = serde_json::to_value(b).unwrap();
        v.get("TaskDelivery")
            .map(|d| format!("{how} {}", d["output"].as_str().unwrap_or("")))
    };
    blocks
        .iter()
        .flat_map(|b| match b {
            Block::Thinking { tools, .. } => {
                tools.iter().filter_map(|t| row(t, "in a run")).collect()
            }
            b => row(b, "alone").into_iter().collect::<Vec<_>>(),
        })
        .collect()
}

fn feed(acc: &mut SessionAccumulator, lines: &[String], from: u64) {
    let mut offset = 0;
    for line in lines {
        if offset >= from {
            acc.advance_at(offset, line);
        }
        offset += line.len() as u64 + 1;
    }
}

#[test]
fn an_end_reads_the_same_in_two_batches_and_from_every_resume_point() {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let lines = session();
    let mut whole = SessionAccumulator::new(adapter);
    feed(&mut whole, &lines, 0);
    let whole = whole.fold().0;
    assert_eq!(
        rows(&whole),
        [
            "in a run b1: 41 nests",
            "in a run b2: 41 nests",
            "alone b3: 41 nests"
        ],
        "{whole:#?}"
    );
    let offsets: Vec<u64> = lines
        .iter()
        .scan(0, |at, l| {
            let here = *at;
            *at += l.len() as u64 + 1;
            Some(here)
        })
        .collect();
    let mut resumed = std::collections::BTreeSet::new();
    for split in 1..lines.len() {
        // Read once at the split, as a live page is, then again at the end.
        let mut acc = SessionAccumulator::new(adapter);
        feed(&mut acc, &lines[..split], 0);
        acc.fold();
        feed(&mut acc, &lines, offsets[split]);
        assert_eq!(acc.fold().0, whole, "in two batches, cut before {split}");

        // Folded to the split, kept as the cache keeps it, and gone on from there.
        let mut acc = SessionAccumulator::new(adapter);
        let mut records = Vec::new();
        for (line, at) in lines[..split].iter().zip(&offsets) {
            acc.advance_at(*at, line);
            records.extend(acc.drain_meta());
        }
        let saved = serde_json::to_vec(&acc.committed_tail(0)).unwrap();
        let kept: Vec<Block> = serde_json::from_slice(&saved).unwrap();
        let records: Vec<_> = records
            .iter()
            .map(|r| serde_json::from_slice(&serde_json::to_vec(r).unwrap()).unwrap())
            .collect();
        let Some(aligned) = align(&records, kept.len()).unwrap() else {
            continue;
        };
        let mut run = SessionAccumulator::restore(
            adapter,
            InMemoryStore,
            kept[..aligned.committed].to_vec(),
            aligned.meta,
            &aligned.resume,
        );
        feed(&mut run, &lines, aligned.resume.replay_from);
        assert_eq!(run.fold().0, whole, "resumed, cut before {split}");
        resumed.insert(aligned.resume.replay_from);
    }
    // One of them lies between the second command's start and its end, in the next turn.
    let eggs = offsets[lines.iter().position(|l| l.contains("the eggs")).unwrap()];
    assert!(
        resumed.contains(&eggs),
        "resumed from the second prompt ({eggs}): {resumed:?}"
    );
}
