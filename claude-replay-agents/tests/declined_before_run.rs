//! #s594: a call the client refused before it ran reads Declined, keeping the person's reason, and
//! that has to hold across a durable resume as well as a cold fold: a resume after the refusal's
//! turn committed restores the Declined block from the cache's bytes rather than folding it again.
//! #s949: so does a call the person stopped while it ran, which reads Cancelled, and (#s1114) one
//! whose session ended under it, which reads Cancelled with its timing unknown, and (#s1125) a
//! command the client killed while it shut down, which reads Cancelled with its timing known.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    model::{Block, ToolStatus},
    SessionAccumulator,
};
use serde_json::{json, Value};

fn prompt(text: &str, at: u32) -> String {
    json!({
        "type": "user",
        "timestamp": format!("2026-11-19T08:00:{at:02}.000Z"),
        "message": {"role": "user", "content": text},
    })
    .to_string()
}

fn reply(at: u32) -> String {
    json!({
        "type": "assistant",
        "timestamp": format!("2026-11-19T08:00:{at:02}.900Z"),
        "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "understood"}]},
    })
    .to_string()
}

/// A Bash call, and its result record carrying `keys` at the record's top level.
fn refused(id: &str, at: u32, text: &str, tur: &str, keys: Value) -> [String; 2] {
    let mut result = json!({
        "type": "user",
        "timestamp": format!("2026-11-19T08:00:{at:02}.500Z"),
        "toolUseResult": tur,
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "is_error": true, "content": text}]},
    });
    for (k, v) in keys.as_object().unwrap() {
        result[k] = v.clone();
    }
    [
        json!({
            "type": "assistant",
            "timestamp": format!("2026-11-19T08:00:{at:02}.100Z"),
            "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "Bash",
                        "input": {"command": "make deploy"}}]},
        })
        .to_string(),
        result.to_string(),
    ]
}

/// Each Bash call's status and output, in order, wherever the fold grouped it.
fn calls(blocks: &[Block]) -> Vec<(Option<ToolStatus>, Option<String>)> {
    fn walk(blocks: &[Block], out: &mut Vec<(Option<ToolStatus>, Option<String>)>) {
        for b in blocks {
            match b {
                Block::ToolUse {
                    execution, output, ..
                } => out.push((execution.and_then(|e| e.status), output.clone())),
                Block::Thinking { tools, .. } => walk(tools, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut out);
    out
}

/// Fold `lines` cold, then resume at every line a durable cache could resume at, through the bytes
/// a cache holds, and check each resume folds the same. The cold fold, and each resume taken as
/// (the line it split at, the blocks it restored as committed).
fn fold_across_resumes(lines: &[String]) -> (Vec<Block>, Vec<(usize, usize)>) {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut cold = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in lines {
        cold.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let expected = cold.fold().0;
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
        // Through the bytes a cache holds, as a restart reads them.
        let saved = serde_json::to_vec(&committed).unwrap();
        let loaded: Vec<Block> = serde_json::from_slice(&saved).unwrap();
        let records: Vec<_> = records
            .iter()
            .map(|r| serde_json::from_slice(&serde_json::to_vec(r).unwrap()).unwrap())
            .collect();
        let aligned = align(&records, committed.len()).unwrap().unwrap_or(aligned);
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
        resumed.push((split, aligned.committed));
    }
    (expected, resumed)
}

/// Whether some resume restored the first call from the cache's bytes, already reading `status`.
fn resumed_after_first(expected: &[Block], resumed: &[(usize, usize)], status: ToolStatus) -> bool {
    resumed.iter().any(|&(_, committed)| {
        calls(&expected[..committed.min(expected.len())])
            .first()
            .is_some_and(|c| c.0 == Some(status))
    })
}

#[test]
fn a_call_refused_before_it_ran_is_declined_across_every_resume_point() {
    let [a1, a2] = refused(
        "b1",
        2,
        "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed.",
        "User rejected tool use",
        json!({"toolDenialKind": "user-rejected", "toolDenialBeforeRun": true}),
    );
    let [b1, b2] = refused(
        "b2",
        5,
        "Permission for this tool use was denied. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). The user said: use the staging host instead",
        "Error: Permission for this tool use was denied.",
        json!({"toolDenialKind": "user-rejected", "userFeedback": "use the staging host instead",
               "permissionDecision": {"decision": "reject", "source": "user_reject"}}),
    );
    let lines = vec![
        prompt("deploy it", 1),
        a1,
        a2,
        reply(3),
        prompt("try again", 4),
        b1,
        b2,
        reply(6),
    ];
    let (expected, resumed) = fold_across_resumes(&lines);
    assert_eq!(
        calls(&expected),
        [
            (Some(ToolStatus::Declined), None),
            (
                Some(ToolStatus::Declined),
                Some("use the staging host instead".to_string())
            ),
        ],
        "{expected:#?}"
    );
    // A resume after the first refusal committed is the one that restores a Declined call from the
    // cache's bytes rather than folding it again.
    assert!(
        resumed_after_first(&expected, &resumed, ToolStatus::Declined),
        "the test must resume after the first refusal committed: {resumed:?}"
    );
}

/// #s1397: the warning the permission prompt showed on a refused call is there from a cold fold and
/// from every resume point, a resume that restored the call from the cache's bytes included.
#[test]
fn a_refused_calls_prompt_warning_survives_every_resume_point() {
    const REFUSAL: &str = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed.";
    let keys = |warning: &str| {
        json!({"toolDenialKind": "user-rejected", "toolDenialBeforeRun": true,
            "toolDenialNote": {"rejection": REFUSAL, "text": format!(
                "Note: The permission prompt had this warning, which the user may refer to:\n{warning}")}})
    };
    let [a1, a2] = refused("b1", 2, REFUSAL, "User rejected tool use", keys("one"));
    let [b1, b2] = refused("b2", 5, REFUSAL, "User rejected tool use", keys("two"));
    let lines = vec![
        prompt("deploy it", 1),
        a1,
        a2,
        reply(3),
        prompt("try again", 4),
        b1,
        b2,
        reply(6),
    ];
    let (expected, resumed) = fold_across_resumes(&lines);
    let warnings: Vec<Option<String>> = expected
        .iter()
        .flat_map(|b| match b {
            Block::Thinking { tools, .. } => tools.as_slice(),
            other => std::slice::from_ref(other),
        })
        .filter_map(|b| match b {
            Block::ToolUse { prompt_warning, .. } => Some(prompt_warning.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        warnings,
        [Some("one".to_string()), Some("two".to_string())],
        "{expected:#?}"
    );
    assert!(
        resumed_after_first(&expected, &resumed, ToolStatus::Declined),
        "the test must resume after the first refusal committed: {resumed:?}"
    );
}

/// #s949: a call the person stopped while it ran (`toolCallEnded` "stopped_during_run", Claude
/// Code 2.1.340) reads Cancelled from a cold fold and from every resume point.
#[test]
fn a_call_stopped_while_it_ran_is_cancelled_across_every_resume_point() {
    let stopped = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed.\n\nCorrection to the text above: this call was stopped while running, not refused before it ran. It may have run in part or in full.";
    let [a1, a2] = refused(
        "b1",
        2,
        stopped,
        "User rejected tool use",
        json!({"toolDenialKind": "user-rejected", "toolCallEnded": "stopped_during_run"}),
    );
    let [b1, b2] = refused(
        "b2",
        5,
        stopped,
        "User rejected tool use",
        json!({"toolDenialKind": "user-rejected", "toolCallEnded": "stopped_during_run"}),
    );
    let lines = vec![
        prompt("deploy it", 1),
        a1,
        a2,
        reply(3),
        prompt("try again", 4),
        b1,
        b2,
        reply(6),
    ];
    let (expected, resumed) = fold_across_resumes(&lines);
    let statuses: Vec<_> = calls(&expected).into_iter().map(|c| c.0).collect();
    assert_eq!(
        statuses,
        [Some(ToolStatus::Cancelled), Some(ToolStatus::Cancelled)],
        "{expected:#?}"
    );
    assert!(
        resumed_after_first(&expected, &resumed, ToolStatus::Cancelled),
        "the test must resume after the first stopped call committed: {resumed:?}"
    );
}

/// #s1114: a call whose session ended before its result was recorded (`toolCallEnded`
/// "end_unknown" beside `toolDenialKind` "interrupted", Claude Code 2.1.352) reads Cancelled with
/// its timing unknown from a cold fold and from every resume point, never Failed.
#[test]
fn a_call_whose_session_ended_under_it_is_cancelled_across_every_resume_point() {
    let ended = "[Tool call interrupted: the session ended before the result of this call was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]";
    let keys = json!({"toolDenialKind": "interrupted", "toolCallEnded": "end_unknown"});
    let [a1, a2] = refused("b1", 2, ended, ended, keys.clone());
    let [b1, b2] = refused("b2", 5, ended, ended, keys);
    let lines = vec![
        prompt("deploy it", 1),
        a1,
        a2,
        reply(3),
        prompt("try again", 4),
        b1,
        b2,
        reply(6),
    ];
    let (expected, resumed) = fold_across_resumes(&lines);
    let statuses: Vec<_> = calls(&expected).into_iter().map(|c| c.0).collect();
    assert_eq!(
        statuses,
        [Some(ToolStatus::Cancelled), Some(ToolStatus::Cancelled)],
        "{expected:#?}"
    );
    fn timing_unknown(blocks: &[Block], out: &mut Vec<bool>) {
        for b in blocks {
            match b {
                Block::ToolUse { execution, .. } => {
                    out.push(execution.is_some_and(|e| e.stop_timing_unknown))
                }
                Block::Thinking { tools, .. } => timing_unknown(tools, out),
                _ => {}
            }
        }
    }
    let mut unknown = Vec::new();
    timing_unknown(&expected, &mut unknown);
    assert_eq!(unknown, [true, true], "{expected:#?}");
    assert!(
        resumed_after_first(&expected, &resumed, ToolStatus::Cancelled),
        "the test must resume after the first ended call committed: {resumed:?}"
    );
}

/// #s1125: a Bash command the client killed while it shut down (`toolResultForClaude` the one
/// string of its shutdown note, the tail of the `is_error` result, Claude Code 2.1.352) reads
/// Cancelled with its timing known from a cold fold and from every resume point, never Failed.
#[test]
fn a_command_killed_at_shutdown_is_cancelled_across_every_resume_point() {
    killed_at_shutdown_across_resumes("Exit code 137", "\n\n\n");
}

/// #s1172: so does one that printed output before it was killed, whose note follows that output
/// behind two line breaks, not three (#s1152, Claude Code 2.1.353).
#[test]
fn a_command_killed_at_shutdown_after_output_is_cancelled_across_every_resume_point() {
    killed_at_shutdown_across_resumes("Exit code 137\nrunning 4 tests\ntest first ... ok", "\n\n");
}

/// Two calls whose result is `before`, then `breaks` and the client's shutdown note, the key
/// holding the note behind the same breaks: Cancelled at every resume point, their timing known
/// and their text kept.
fn killed_at_shutdown_across_resumes(before: &str, breaks: &str) {
    let words = "This command was cut off: it was killed while Claude Code was shutting down, so any exit code comes from the kill, not from the command. It will not be rerun automatically and may be half done. Check what it completed before you continue or rerun it. If it could have brought the machine down, for example by using too much memory, do the work another way.";
    let note = format!("{breaks}{words}");
    let text = format!("{before}{note}");
    let keys = json!({"toolResultForClaude": [note], "sandboxed": false});
    let tur = format!("Error: {text}");
    let [a1, a2] = refused("b1", 2, &text, &tur, keys.clone());
    let [b1, b2] = refused("b2", 5, &text, &tur, keys);
    let lines = vec![
        prompt("run the suite", 1),
        a1,
        a2,
        reply(3),
        prompt("again", 4),
        b1,
        b2,
        reply(6),
    ];
    let (expected, resumed) = fold_across_resumes(&lines);
    let statuses: Vec<_> = calls(&expected).into_iter().map(|c| c.0).collect();
    assert_eq!(
        statuses,
        [Some(ToolStatus::Cancelled), Some(ToolStatus::Cancelled)],
        "{expected:#?}"
    );
    fn timing_unknown(blocks: &[Block], out: &mut Vec<bool>) {
        for b in blocks {
            match b {
                Block::ToolUse { execution, .. } => {
                    out.push(execution.is_some_and(|e| e.stop_timing_unknown))
                }
                Block::Thinking { tools, .. } => timing_unknown(tools, out),
                _ => {}
            }
        }
    }
    let mut unknown = Vec::new();
    timing_unknown(&expected, &mut unknown);
    assert_eq!(unknown, [false, false], "{expected:#?}");
    for (_, output) in calls(&expected) {
        assert!(
            output
                .as_deref()
                .is_some_and(|o| o.contains(before) && o.contains(words)),
            "the call keeps its output and the client's words: {output:?}"
        );
    }
    assert!(
        resumed_after_first(&expected, &resumed, ToolStatus::Cancelled),
        "the test must resume after the first killed call committed: {resumed:?}"
    );
}
