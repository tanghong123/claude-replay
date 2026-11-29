//! #s754: a notice from agent-accounts is the tool's only the first time its id appears in a
//! session, and that has to hold across a durable resume as well as a cold fold; a notice opens no
//! turn, so the duration the client records for the work after one joins the turn before.
use claude_replay_agents::{claude_notice, ClaudeAdapter};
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
        "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "noted"}]},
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

/// Folds `lines` cold, then resumed at every point a durable resume can take, and checks each
/// resume folds to the cold blocks and turn durations; returns them and where each resume was
/// taken.
#[allow(clippy::type_complexity)]
fn every_resume_point(lines: &[String]) -> (Vec<Block>, Vec<Option<u64>>, Vec<(usize, usize)>) {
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
        resumed.push((split, aligned.committed));
    }
    (expected, durations, resumed)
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
    let (expected, _, resumed) = every_resume_point(&lines);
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
/// the turn it joins, never put in place of the one that turn had. A turn after it keeps its own.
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
    let (expected, durations, _) = every_resume_point(&lines);
    assert_eq!(notice_ids(&expected), ["aa-3-000003"], "{expected:#?}");
    assert_eq!(expected.iter().filter(|b| b.opens_turn()).count(), 2);
    assert_eq!(durations, [Some(45), Some(7)]);
}
