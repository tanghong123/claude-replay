//! #s754: a notice from agent-accounts is the tool's only the first time its id appears in a
//! session, and that has to hold across a durable resume as well as a cold fold; a notice opens no
//! turn, so the duration the client records for the work after one joins the turn before.
use claude_replay_agents::{claude_notice, ClaudeAdapter};
use claude_replay_engine::engine::session::AnswerSpeed;
use claude_replay_engine::{adapter::TranscriptAdapter, model::Block, SessionAccumulator};
use serde_json::json;

fn zero_key() -> Option<Vec<u8>> {
    Some(vec![0u8; 32])
}

/// A `moved` notice, signed with the format's zero test key.
fn notice(id: &str) -> String {
    claude_notice::sign_for_test(
        &[0; 32],
        &format!(
            "<agent-accounts v=\"1\" kind=\"moved\" at=\"2026-11-29T07:18:00+08:00\" id=\"{id}\" on=\"B\" from=\"A\" sig=\"-\">\n<headline>This session moved from Claude account A to B at 07:18.</headline>\n<note>Your conversation was compacted first, on A.</note>\n<ask>Check `git status` before going on.</ask>\n<ask>Then carry on.</ask>\n</agent-accounts>"
        ),
    )
}

/// As Claude Code records a paste of four lines or more: the whole prompt.
fn pasted(text: &str, at: u32) -> String {
    json!({
        "type": "user",
        "timestamp": format!("2026-11-29T08:{at:02}:00.000Z"),
        "message": {"role": "user", "content": format!("\n\n<pasted_content id=\"a1\">\n{text}\n</pasted_content id=\"a1\">\n")},
    })
    .to_string()
}

fn typed(text: &str, at: u32) -> String {
    json!({
        "type": "user",
        "timestamp": format!("2026-11-29T08:{at:02}:00.000Z"),
        "message": {"role": "user", "content": text},
    })
    .to_string()
}

fn reply(at: u32) -> String {
    json!({
        "type": "assistant",
        "timestamp": format!("2026-11-29T08:{at:02}:20.000Z"),
        "message": {"role": "assistant", "id": format!("msg{at}"), "model": "claude-opus-4-8", "stop_reason": "end_turn",
            "usage": {"input_tokens": 1, "output_tokens": 10 * at}, "content": [{"type": "text", "text": "noted"}]},
    })
    .to_string()
}

/// The duration Claude Code records as a turn of its ends.
fn took(secs: u64, at: u32) -> String {
    json!({
        "type": "system",
        "subtype": "turn_duration",
        "timestamp": format!("2026-11-29T08:{at:02}:40.000Z"),
        "durationMs": secs * 1000,
    })
    .to_string()
}

fn notice_ids(blocks: &[Block]) -> Vec<&str> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::AccountNotice { notice, .. } => Some(notice.id.as_str()),
            _ => None,
        })
        .collect()
}

/// What a fold gives: its blocks, each turn's duration and each turn's answer speed.
struct Folded {
    blocks: Vec<Block>,
    durations: Vec<Option<u64>>,
    answers: Vec<Option<AnswerSpeed>>,
    /// The session's answers by model, as `(tokens, ms, answers)`.
    totals: Vec<(String, (u64, u64, u32))>,
}

/// Folds `lines` cold, then resumed at every point a durable resume can take, and checks each
/// resume folds to the cold blocks, turn durations and answer speeds; returns the cold fold and
/// where each resume was taken.
fn every_resume_point(lines: &[String]) -> (Folded, Vec<(usize, usize)>) {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut cold = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in lines {
        cold.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let expected = cold.fold().0;
    let durations = cold.open_read().turn_durations;
    let readings = cold.answer_readings();
    let mut resumed = Vec::new();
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
        let Some(aligned) = align(&records, committed.len()).unwrap() else {
            continue;
        };
        let saved = serde_json::to_vec(&committed).unwrap();
        let loaded: Vec<Block> = serde_json::from_slice(&saved).unwrap();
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
            run.open_read().turn_durations,
            durations,
            "durations resumed at line {split}"
        );
        let got = run.answer_readings();
        assert_eq!(
            (&got.turns, &got.totals),
            (&readings.turns, &readings.totals),
            "answers resumed at line {split}"
        );
        resumed.push((split, aligned.committed));
    }
    let folded = Folded {
        blocks: expected,
        durations,
        answers: readings.turns,
        totals: readings
            .totals
            .iter()
            .map(|(m, t)| (m.clone(), (t.tok, t.ms, t.n)))
            .collect(),
    };
    (folded, resumed)
}

/// A notice typed while the agent works, in the records Claude Code 2.1.332 writes for it
/// (measured by agent-accounts' maintainers on 2026-11-29, ids and paths made neutral): the
/// queue's `enqueue`, the `queued_command` pickup whose `prompt` is the whole paste (its
/// `rendered` copy wraps it in a reminder, which is not read), and the queue's `remove` as it is
/// absorbed mid-turn, after the pickup or before it. The pickup is the tool's notice and no
/// queued marker is left behind, cold or resumed anywhere.
#[test]
fn a_notice_picked_up_mid_turn_leaves_no_queue_marker_in_either_order() {
    claude_notice::install_key_source(zero_key);
    let paste = format!(
        "<pasted_content id=\"310f\">\n{}\n</pasted_content id=\"310f\">",
        notice("aa-1795907880000-52c8d0")
    );
    let call = json!({
        "type": "assistant", "timestamp": "2026-11-29T08:31:40.000Z",
        "message": {"role": "assistant", "id": "msg-call", "model": "claude-opus-4-8", "stop_reason": "tool_use",
            "usage": {"input_tokens": 1, "output_tokens": 5},
            "content": [{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "sleep 10"}}]},
    })
    .to_string();
    let enqueue = json!({"type": "queue-operation", "operation": "enqueue",
        "timestamp": "2026-11-29T08:31:47.695Z", "content": paste})
    .to_string();
    let remove = json!({"type": "queue-operation", "operation": "remove",
        "timestamp": "2026-11-29T08:31:53.724Z", "content": paste, "reason": "absorbed_mid_turn",
        "commandUuid": "c-1", "deliveryId": "d-1"})
    .to_string();
    let pickup = json!({"type": "attachment", "uuid": "u-pickup", "timestamp": "2026-11-29T08:31:47.693Z",
        "attachment": {"type": "queued_command", "prompt": paste, "source_uuid": "c-1", "delivery_id": "d-1",
            "commandMode": "prompt", "origin": {"kind": "human"}, "timestamp": "2026-11-29T08:31:47.693Z", "humanTurn": true},
        "rendered": [{"content": format!("<system-reminder>\nThe user sent a new message while you were working:\n{paste}\n\nAddress the message above as you continue this turn.\n</system-reminder>")}],
        "renderedRole": "system", "isSidechain": false, "version": "2.1.332"})
    .to_string();
    let result = json!({"type": "user", "timestamp": "2026-11-29T08:31:52.000Z",
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "done"}]}})
    .to_string();
    for (order, middle) in [
        ("remove after", [&enqueue, &pickup, &result, &remove]),
        ("remove before", [&enqueue, &remove, &pickup, &result]),
    ] {
        let mut lines = vec![typed("run the slow check", 31), call.clone()];
        lines.extend(middle.into_iter().cloned());
        lines.extend([reply(32), typed("and now mine", 40), reply(40)]);
        let (folded, resumed) = every_resume_point(&lines);
        assert!(!resumed.is_empty(), "{order}: a resume point was taken");
        assert_eq!(
            notice_ids(&folded.blocks),
            ["aa-1795907880000-52c8d0"],
            "{order}: the pickup is the tool's notice"
        );
        let queued = folded
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::QueueEvent { .. }))
            .count();
        assert_eq!(queued, 0, "{order}: no queued marker is left behind");
        let prompts: Vec<&str> = folded
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::UserText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            prompts,
            ["run the slow check", "and now mine"],
            "{order}: the person's turns alone, the notice not among them"
        );
    }
}

#[test]
fn a_copy_of_a_notice_stays_a_copy_across_every_resume_point() {
    claude_notice::install_key_source(zero_key);
    let (first, second) = (notice("aa-1-000001"), notice("aa-2-000002"));
    let lines = [
        typed("start the release", 1),
        reply(1),
        pasted(&first, 2),
        reply(2),
        typed("and the notes", 3),
        reply(3),
        pasted(&second, 4),
        reply(4),
        pasted(&first, 5),
        reply(5),
    ];
    let (
        Folded {
            blocks: expected, ..
        },
        resumed,
    ) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&expected),
        ["aa-1-000001", "aa-2-000002"],
        "{expected:#?}"
    );
    assert!(
        matches!(expected.iter().rfind(|b| b.opens_turn()), Some(Block::UserText(t)) if t.contains("```pasted")),
        "the later copy reads as the text it is: {expected:#?}"
    );
    // A resume point AFTER the first notice committed and BEFORE its copy is the one only the
    // persisted ids get right: without them the copy would be taken as the tool's again.
    assert!(
        resumed.iter().any(|&(split, committed)| split < 9
            && notice_ids(&expected[..committed.min(expected.len())]).contains(&"aa-1-000001")),
        "the test must resume between the notice and its copy: {resumed:?}"
    );
}

/// A notice typed between turns starts a client turn, which is ours too: its duration is added to
/// the turn it joins, never put in place of the one that turn had, and so are the answers to it.
/// A turn after it keeps its own.
#[test]
fn the_work_after_a_notice_adds_its_time_to_the_turn_before() {
    claude_notice::install_key_source(zero_key);
    let lines = [
        typed("start the release", 1),
        reply(1),
        took(40, 1),
        pasted(&notice("aa-3-000003"), 2),
        reply(2),
        took(5, 2),
        typed("and the notes", 3),
        reply(3),
        took(7, 3),
    ];
    let (folded, _) = every_resume_point(&lines);
    let expected = &folded.blocks;
    assert_eq!(notice_ids(expected), ["aa-3-000003"], "{expected:#?}");
    assert_eq!(expected.iter().filter(|b| b.opens_turn()).count(), 2);
    assert_eq!(folded.durations, [Some(45), Some(7)]);
    let speed = |a: &Option<AnswerSpeed>| a.as_ref().map(|a| (a.tok, a.ms, a.n));
    let speeds: Vec<_> = folded.answers.iter().map(speed).collect();
    assert_eq!(
        speeds,
        [Some((30, 40_000, 2)), Some((30, 20_000, 1))],
        "the answer to the notice is in the first turn: {:?}",
        folded.answers
    );
}

/// A record at an exact time, for the cases where milliseconds decide.
fn at(mut record: serde_json::Value, ts: &str) -> String {
    record["timestamp"] = json!(ts);
    record.to_string()
}

fn paste_of(text: &str) -> String {
    format!("\n\n<pasted_content id=\"a1\">\n{text}\n</pasted_content id=\"a1\">\n")
}

/// A notice queued while the agent works and delivered as its turn ends: the client writes the
/// notice first and the turn's own duration a few milliseconds after it, then the notice's.
/// The turn keeps its own time and adds the notice's (review of #s754: the notice's replaced it).
#[test]
fn a_notice_delivered_as_its_turn_ends_adds_to_the_turns_own_time() {
    claude_notice::install_key_source(zero_key);
    let n = paste_of(&notice("aa-5-000005"));
    let user =
        |content: &str| json!({"type": "user", "message": {"role": "user", "content": content}});
    let answer = |id: &str| {
        json!({"type": "assistant", "message": {"role": "assistant", "id": id, "model": "claude-opus-4-8",
            "stop_reason": "end_turn", "usage": {"input_tokens": 1, "output_tokens": 10},
            "content": [{"type": "text", "text": "noted"}]}})
    };
    let took_ms = |ms: u64| json!({"type": "system", "subtype": "turn_duration", "durationMs": ms});
    let queue = |op: &str| json!({"type": "queue-operation", "operation": op, "content": n});
    let lines = [
        at(user("start the release"), "2026-11-29T08:00:00.000Z"),
        at(queue("enqueue"), "2026-11-29T08:00:30.000Z"),
        at(answer("m1"), "2026-11-29T08:00:39.000Z"),
        at(queue("dequeue"), "2026-11-29T08:00:40.000Z"),
        at(user(&n), "2026-11-29T08:00:40.002Z"),
        at(took_ms(40_000), "2026-11-29T08:00:40.010Z"),
        at(answer("m2"), "2026-11-29T08:00:45.000Z"),
        at(took_ms(5_000), "2026-11-29T08:00:45.100Z"),
        at(user("and the notes"), "2026-11-29T08:01:00.000Z"),
        at(answer("m3"), "2026-11-29T08:01:07.000Z"),
        at(took_ms(7_000), "2026-11-29T08:01:07.100Z"),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-5-000005"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(45), Some(7)]);
}

/// A notice that opens the session is no turn, so its work shows on none; but the answer to it is
/// the session's, in its answer speed (review of #s754: it was dropped with no turn to own it).
#[test]
fn the_answer_to_a_notice_that_opens_the_session_is_the_sessions() {
    claude_notice::install_key_source(zero_key);
    let lines = [
        pasted(&notice("aa-6-000006"), 1),
        reply(1),
        took(20, 1),
        typed("and the notes", 2),
        reply(2),
        took(7, 2),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-6-000006"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(
        folded.durations,
        [Some(7)],
        "the notice's time shows on no turn"
    );
    assert_eq!(
        folded.totals,
        [("claude-opus-4-8".to_string(), (30, 40_000, 2))],
        "both answers are the session's: {:?}",
        folded.answers
    );
}
