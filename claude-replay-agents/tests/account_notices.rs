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

/// Records at exact times, for the cases where milliseconds decide (the re-review of #s754).
fn user_at(content: &str, ts: &str) -> String {
    at(
        json!({"type": "user", "message": {"role": "user", "content": content}}),
        ts,
    )
}

fn answer_at(ts: &str, id: &str) -> String {
    at(
        json!({"type": "assistant", "message": {"role": "assistant", "id": id, "model": "claude-opus-4-8",
            "stop_reason": "end_turn", "usage": {"input_tokens": 1, "output_tokens": 10},
            "content": [{"type": "text", "text": "ok"}]}}),
        ts,
    )
}

fn took_at(secs: u64, ts: &str) -> String {
    at(
        json!({"type": "system", "subtype": "turn_duration", "durationMs": secs * 1000}),
        ts,
    )
}

/// A background job finishing between turns: the agent works on, and no turn opens.
fn job_done_at(ts: &str) -> String {
    user_at(
        "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"sleep\" completed</summary>\n</task-notification>",
        ts,
    )
}

/// The durations a fold gives, cold and resumed anywhere, for `lines` without the ones at `skip`.
fn durations_without(lines: &[String], skip: &[usize]) -> Vec<Option<u64>> {
    let kept: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !skip.contains(i))
        .map(|(_, l)| l.clone())
        .collect();
    every_resume_point(&kept).0.durations
}

/// A turn whose work went on after its end (a background job woke the agent), with a notice queued
/// meanwhile and delivered as that work ends: the work's own 30 s is folded as ever (it replaces
/// the 60 s, as it does with no notice), and the notice's 5 s is added to it.
#[test]
fn a_notice_queued_while_the_agent_works_on_after_its_turn_adds_only_its_own_time() {
    claude_notice::install_key_source(zero_key);
    let n = paste_of(&notice("aa-7-000007"));
    let queue = |op: &str, ts: &str| {
        at(
            json!({"type": "queue-operation", "operation": op, "content": n}),
            ts,
        )
    };
    let lines = [
        user_at("start the release", "2026-11-29T08:00:00.000Z"),
        answer_at("2026-11-29T08:00:59.000Z", "m1"),
        took_at(60, "2026-11-29T08:01:00.000Z"),
        job_done_at("2026-11-29T08:02:00.000Z"),
        queue("enqueue", "2026-11-29T08:02:10.000Z"),
        answer_at("2026-11-29T08:02:29.000Z", "m2"),
        queue("dequeue", "2026-11-29T08:02:30.000Z"),
        user_at(&n, "2026-11-29T08:02:30.002Z"),
        took_at(30, "2026-11-29T08:02:30.010Z"),
        answer_at("2026-11-29T08:02:35.000Z", "m3"),
        took_at(5, "2026-11-29T08:02:35.100Z"),
        user_at("and the notes", "2026-11-29T08:03:00.000Z"),
        answer_at("2026-11-29T08:03:07.000Z", "m4"),
        took_at(7, "2026-11-29T08:03:07.100Z"),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-7-000007"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(35), Some(7)]);
    assert_eq!(
        durations_without(&lines, &[4, 6, 7, 9, 10]),
        [Some(30), Some(7)]
    );
}

/// A notice picked up into the running turn has no work of its own, so it changes no duration: a
/// later wakeup's time replaces the turn's as it does with no notice, and is not added to it.
#[test]
fn a_notice_picked_up_mid_turn_changes_no_duration() {
    claude_notice::install_key_source(zero_key);
    let p = format!(
        "<pasted_content id=\"310f\">\n{}\n</pasted_content id=\"310f\">",
        notice("aa-8-000008")
    );
    let pickup = at(
        json!({"type": "attachment", "attachment": {"type": "queued_command", "prompt": p, "commandMode": "prompt",
            "origin": {"kind": "human"}, "timestamp": "2026-11-29T08:00:20.000Z", "humanTurn": true}}),
        "2026-11-29T08:00:20.000Z",
    );
    let lines = [
        user_at("start the release", "2026-11-29T08:00:00.000Z"),
        at(
            json!({"type": "queue-operation", "operation": "enqueue", "content": p}),
            "2026-11-29T08:00:10.000Z",
        ),
        at(
            json!({"type": "queue-operation", "operation": "remove", "content": p, "reason": "absorbed_mid_turn"}),
            "2026-11-29T08:00:20.000Z",
        ),
        pickup,
        answer_at("2026-11-29T08:00:59.000Z", "m1"),
        took_at(60, "2026-11-29T08:01:00.000Z"),
        job_done_at("2026-11-29T08:02:00.000Z"),
        answer_at("2026-11-29T08:02:29.000Z", "m2"),
        took_at(30, "2026-11-29T08:02:30.000Z"),
        user_at("and the notes", "2026-11-29T08:03:00.000Z"),
        answer_at("2026-11-29T08:03:07.000Z", "m3"),
        took_at(7, "2026-11-29T08:03:07.100Z"),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-8-000008"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(30), Some(7)]);
    assert_eq!(durations_without(&lines, &[1, 2, 3]), folded.durations);
}

/// After a turn that recorded no duration (interrupted), a notice typed between turns: its own
/// 5 s spends the mark on the empty slot, so a later wakeup's 30 s replaces it, as with no notice.
#[test]
fn a_notice_after_a_turn_with_no_duration_spends_its_mark_on_its_own_time() {
    claude_notice::install_key_source(zero_key);
    let n = paste_of(&notice("aa-9-000009"));
    let lines = [
        // A turn the client wrote no duration for (an interrupted one).
        user_at("start the release", "2026-11-29T08:00:00.000Z"),
        user_at(&n, "2026-11-29T08:01:00.000Z"),
        answer_at("2026-11-29T08:01:04.000Z", "m1"),
        took_at(5, "2026-11-29T08:01:05.000Z"),
        job_done_at("2026-11-29T08:02:00.000Z"),
        answer_at("2026-11-29T08:02:29.000Z", "m2"),
        took_at(30, "2026-11-29T08:02:30.000Z"),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-9-000009"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(30)]);
    assert_eq!(durations_without(&lines, &[1, 2, 3]), folded.durations);
}

/// The work a notice followed began under two seconds before it, and took 1,610 ms (read as 1 s):
/// its duration, written within a second of the notice, is still that work's, so it replaces the
/// turn's as with no notice, and the notice's 5 s is added (the re-review of #s754: judged by
/// how long the work took, it read as the notice's own, and the notice's 5 s replaced it).
#[test]
fn a_duration_written_just_after_a_notice_is_the_work_it_followed_however_short() {
    claude_notice::install_key_source(zero_key);
    let n = paste_of(&notice("aa-10-000010"));
    let queue = |op: &str, ts: &str| {
        at(
            json!({"type": "queue-operation", "operation": op, "content": n}),
            ts,
        )
    };
    let lines = [
        user_at("start the release", "2026-11-29T08:00:00.000Z"),
        answer_at("2026-11-29T08:00:59.000Z", "m1"),
        took_at(60, "2026-11-29T08:01:00.000Z"),
        job_done_at("2026-11-29T08:02:28.400Z"),
        queue("enqueue", "2026-11-29T08:02:29.000Z"),
        answer_at("2026-11-29T08:02:29.500Z", "m2"),
        queue("dequeue", "2026-11-29T08:02:30.000Z"),
        user_at(&n, "2026-11-29T08:02:30.002Z"),
        at(
            json!({"type": "system", "subtype": "turn_duration", "durationMs": 1_610}),
            "2026-11-29T08:02:30.010Z",
        ),
        answer_at("2026-11-29T08:02:35.000Z", "m3"),
        took_at(5, "2026-11-29T08:02:35.100Z"),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-10-000010"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(6)]);
    assert_eq!(durations_without(&lines, &[4, 6, 7, 9, 10]), [Some(1)]);
}

/// A notice typed while the agent was idle, whose own work ended within a second of it (an API
/// call refused at once, say): its duration is still its own, so it is added to the turn's 60 s
/// (the third re-review of #s754: judged by when it was written alone, it replaced them).
#[test]
fn a_notice_typed_while_idle_owns_the_next_duration_however_soon() {
    claude_notice::install_key_source(zero_key);
    let n = paste_of(&notice("aa-11-000011"));
    let lines = [
        user_at("start the release", "2026-11-29T08:00:00.000Z"),
        answer_at("2026-11-29T08:00:59.000Z", "m1"),
        took_at(60, "2026-11-29T08:01:00.000Z"),
        user_at(&n, "2026-11-29T08:01:30.000Z"),
        answer_at("2026-11-29T08:01:30.700Z", "m2"),
        at(
            json!({"type": "system", "subtype": "turn_duration", "durationMs": 800}),
            "2026-11-29T08:01:30.800Z",
        ),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-11-000011"],
        "{:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(60)]);
}

/// The `wait` notice as Claude Code 2.1.332 really delivers one queued while the agent works and
/// picked up only once that turn has ended (captured by agent-accounts' maintainers on 2026-11-29
/// with the format's zero-key sample; only the fields the fold reads are kept). The queue's
/// `enqueue` carries the paste, the `dequeue` carries nothing, the outgoing turn's duration is
/// written BEFORE the notice's user record, whose content is the bare paste, and the notice's own
/// work writes the next duration. One notice, no queued marker left, and the turn's 30 s plus the
/// notice's 5 s.
fn captured_queued_wait(own_ms: u64, own_at: &str) -> Vec<String> {
    let paste = r##"<pasted_content id=\"310f\">\n<agent-accounts v=\"1\" kind=\"wait\" at=\"2026-11-29T07:18:00+08:00\" id=\"aa-1795907880000-9a6b13\" on=\"A\" until=\"2026-11-29T10:18:00+08:00\" sig=\"b419161cf8360e8122cf1217480943fe\">\n<headline>Claude account A is at 100% of its week, and no account has room until Sun 10:18.</headline>\n<note>That is when B's limit resets (if no move to it follows, until Mon 09:18, when A's own limit resets).</note>\n<note>Nothing is stopped.</note>\n<note>Once an account has room, you are either moved to it with your conversation, or told here to carry on.</note>\n<ask>Write down your on-going work where you'll find it again, and tell your subagents to do the same.</ask>\n<ask>Finish the step you're on.</ask>\n<ask>Then wait at your prompt and start nothing new.</ask>\n</agent-accounts>\n</pasted_content id=\"310f\">"##;
    vec![
        user_at("start the release", "2026-11-29T10:10:33.600Z"),
        format!(r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"2026-11-29T10:11:03.376Z","content":"{paste}"}}"#),
        answer_at("2026-11-29T10:11:04.004Z", "m1"),
        r#"{"type":"queue-operation","operation":"dequeue","timestamp":"2026-11-29T10:11:04.557Z"}"#.to_string(),
        r#"{"isSidechain":false,"type":"system","subtype":"stop_hook_summary","hookCount":2,"hookErrors":[],"preventedContinuation":false,"stopReason":"","hasOutput":true,"level":"suggestion","timestamp":"2026-11-29T10:11:04.541Z"}"#.to_string(),
        r#"{"isSidechain":false,"type":"system","subtype":"turn_duration","durationMs":30849,"messageCount":1176,"timestamp":"2026-11-29T10:11:04.546Z","isMeta":false}"#.to_string(),
        format!(r#"{{"isSidechain":false,"type":"user","message":{{"role":"user","content":"{paste}"}},"timestamp":"2026-11-29T10:11:04.574Z","origin":{{"kind":"human"}},"promptSource":"queued","turnOrigin":"human"}}"#),
        answer_at("2026-11-29T10:11:09.404Z", "m2"),
        r#"{"isSidechain":false,"type":"system","subtype":"stop_hook_summary","hookCount":2,"hookErrors":[],"preventedContinuation":false,"stopReason":"","hasOutput":true,"level":"suggestion","timestamp":"2026-11-29T10:11:09.988Z"}"#.to_string(),
        format!(r#"{{"isSidechain":false,"type":"system","subtype":"turn_duration","durationMs":{own_ms},"messageCount":1182,"timestamp":"{own_at}","isMeta":false}}"#),
    ]
}

#[test]
fn a_wait_notice_queued_and_delivered_after_the_turn_as_claude_code_writes_it() {
    claude_notice::install_key_source(zero_key);
    let lines = captured_queued_wait(5434, "2026-11-29T10:11:09.992Z");
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-1795907880000-9a6b13"],
        "{:#?}",
        folded.blocks
    );
    assert!(
        !folded
            .blocks
            .iter()
            .any(|b| matches!(b, Block::QueueEvent { .. })),
        "no queued marker left: {:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(35)]);
}

/// The same, with the notice's own work ending within a second of it (the account at 100%, its
/// call refused at once): that duration is still the notice's, so the turn keeps its 30 s.
#[test]
fn a_queued_notice_whose_own_work_ends_at_once_keeps_the_turns_time() {
    claude_notice::install_key_source(zero_key);
    let lines = captured_queued_wait(600, "2026-11-29T10:11:05.200Z");
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(notice_ids(&folded.blocks), ["aa-1795907880000-9a6b13"]);
    assert_eq!(folded.durations, [Some(30)]);
}

/// Two notices back to back (the fourth review of #s754): A typed while the agent was idle, B
/// queued while A's own work ran and delivered as it ended, its record a moment before A's own
/// duration. Each notice's own time is added to the turn's, the older first: a second mark
/// replacing the first read A's work as the work B followed, which put 5 s in place of 60.
#[test]
fn two_notices_back_to_back_each_add_their_own_time() {
    claude_notice::install_key_source(zero_key);
    let a = paste_of(&notice("aa-12-000012"));
    let b = paste_of(&notice("aa-13-000013"));
    let ms = |ms: u64, ts: &str| {
        at(
            json!({"type": "system", "subtype": "turn_duration", "durationMs": ms}),
            ts,
        )
    };
    let lines = [
        user_at("start the release", "2026-11-29T08:00:00.000Z"),
        answer_at("2026-11-29T08:00:59.000Z", "m1"),
        took_at(60, "2026-11-29T08:01:00.000Z"),
        user_at(&a, "2026-11-29T08:01:30.000Z"),
        at(
            json!({"type": "queue-operation", "operation": "enqueue", "content": b}),
            "2026-11-29T08:01:32.000Z",
        ),
        answer_at("2026-11-29T08:01:34.900Z", "m2"),
        at(
            json!({"type": "queue-operation", "operation": "dequeue"}),
            "2026-11-29T08:01:34.995Z",
        ),
        user_at(&b, "2026-11-29T08:01:35.010Z"),
        ms(5020, "2026-11-29T08:01:35.020Z"),
        answer_at("2026-11-29T08:01:39.000Z", "m3"),
        ms(4000, "2026-11-29T08:01:39.030Z"),
        user_at("and the notes", "2026-11-29T08:02:00.000Z"),
        answer_at("2026-11-29T08:02:07.000Z", "m4"),
        took_at(7, "2026-11-29T08:02:07.100Z"),
    ];
    let (folded, _) = every_resume_point(&lines);
    assert_eq!(
        notice_ids(&folded.blocks),
        ["aa-12-000012", "aa-13-000013"],
        "{:#?}",
        folded.blocks
    );
    assert!(
        !folded
            .blocks
            .iter()
            .any(|b| matches!(b, Block::QueueEvent { .. })),
        "no queued marker left: {:#?}",
        folded.blocks
    );
    assert_eq!(folded.durations, [Some(69), Some(7)]);
    assert_eq!(
        durations_without(&lines, &[4, 6, 7, 9, 10]),
        [Some(65), Some(7)]
    );
}
