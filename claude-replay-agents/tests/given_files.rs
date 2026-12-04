//! #s836: Claude Code writes the same `file` attachment record for a file the person named after
//! an `@` in their prompt and for a file it reads back into context after a compaction (measured on
//! 2.1.336: the same keys, the same shape). Only the first is the person's, and only it may be
//! handed over (served past the render allowlist). The fold tells them apart by place: right after
//! the person's prompt, which names it; and only a prompt the person wrote names anything (#s838).
//! That has to hold for a cold fold and for a durable resume taken at any point.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::model::{AttachmentKind, Block};
use claude_replay_engine::{adapter::TranscriptAdapter, SessionAccumulator};
use serde_json::json;

const CWD: &str = "/Users/u/proj";

fn typed(text: &str, at: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": format!("2026-12-04T08:{at:02}:00.000Z"),
        "message": {"role": "user", "content": text}})
    .to_string()
}

fn reply(at: u32) -> String {
    json!({"type": "assistant", "cwd": CWD, "timestamp": format!("2026-12-04T08:{at:02}:20.000Z"),
        "message": {"role": "assistant", "id": format!("msg{at}"), "model": "claude-opus-4-8", "stop_reason": "end_turn",
            "usage": {"input_tokens": 1, "output_tokens": 5}, "content": [{"type": "text", "text": "noted"}]}})
    .to_string()
}

/// A `file` attachment as Claude Code 2.1.336 writes it, for an `@` mention and for a re-read
/// alike: `displayPath` relative to the session's folder, `filename` absolute.
fn file(display: &str, abs: &str, at: u32) -> String {
    json!({"type": "attachment", "cwd": CWD, "timestamp": format!("2026-12-04T08:{at:02}:01.000Z"),
        "attachment": {"type": "file", "filename": abs, "displayPath": display, "savedCopyFraming": "x",
            "content": {"type": "text", "file": {"filePath": abs, "content": "text\n", "numLines": 1, "startLine": 1, "totalLines": 1}}}})
    .to_string()
}

fn at_cwd(name: &str, at: u32) -> String {
    file(name, &format!("{CWD}/{name}"), at)
}

/// The session: every case at once, in the order the expectations below name them.
fn session() -> Vec<String> {
    let boundary =
        json!({"type": "system", "subtype": "compact_boundary", "isMeta": false, "level": "info",
        "content": "Conversation compacted", "timestamp": "2026-12-04T08:30:00.000Z",
        "compactMetadata": {"trigger": "auto", "preTokens": 100000, "postTokens": 9000}})
        .to_string();
    let summary = json!({"type": "user", "isCompactSummary": true, "timestamp": "2026-12-04T08:30:01.000Z",
        "message": {"role": "user", "content": "This session is being continued from a previous conversation."}})
    .to_string();
    vec![
        // Each form the client reads as a mention (measured in its own transcript), and two files
        // the prompt does not name: an `@` inside a word names nothing.
        typed(
            "Compare @notes.md and @./other.md, then @range.md#L1-2, @\"with space.md\", @../outside.md and @~/proj/home.md (mail x@skip.md).",
            1,
        ),
        at_cwd("notes.md", 1),
        at_cwd("other.md", 1),
        at_cwd("range.md", 1),
        at_cwd("with space.md", 1),
        file("../outside.md", "/Users/u/outside.md", 1),
        at_cwd("home.md", 1),
        at_cwd("skip.md", 1),
        at_cwd("unnamed.md", 1),
        reply(1),
        // Named, but the agent spoke before the file came: not the prompt's attachment.
        typed("look at @late.md", 10),
        reply(10),
        at_cwd("late.md", 10),
        // A compaction reads back what was in context, a file the person once named included.
        boundary,
        summary,
        at_cwd("notes.md", 30),
        reply(30),
        // `/compact` typed by the person: its output is the command's, and what follows is the
        // compaction's re-reads (every prompt-side file on two Macs was one, #s836).
        typed(
            "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args></command-args>",
            40,
        ),
        typed("<local-command-stdout>Compacted </local-command-stdout>", 40),
        at_cwd("notes.md", 40),
        reply(40),
        // Named without an `@`: a mention in passing, not an attachment.
        typed("is notes.md still right?", 50),
        at_cwd("notes.md", 50),
        reply(50),
        // One named, one not, after one prompt.
        typed("fix @a.md", 55),
        at_cwd("a.md", 55),
        at_cwd("b.md", 55),
        reply(55),
        // #s838: prompts the person did not write give nothing: a message another session
        // relayed into the pane, and a record of another origin.
        typed(
            "<relayed-session-message from-name=\"peer\" id=\"7\">\nlook at @relayed.md\n</relayed-session-message>",
            56,
        ),
        at_cwd("relayed.md", 56),
        reply(56),
        of_origin("task-notification", "done, see @notified.md", 57),
        at_cwd("notified.md", 57),
        reply(57),
        // And the person's next prompt still gives.
        typed("now @c.md", 58),
        at_cwd("c.md", 58),
        reply(58),
    ]
}

fn of_origin(kind: &str, text: &str, at: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": format!("2026-12-04T08:{at:02}:00.000Z"),
        "origin": {"kind": kind}, "message": {"role": "user", "content": text}})
    .to_string()
}

const EXPECTED: &[(&str, bool)] = &[
    ("notes.md", true),
    ("other.md", true),
    ("range.md", true),
    ("with space.md", true),
    ("../outside.md", true),
    ("home.md", true),
    ("skip.md", false),
    ("unnamed.md", false),
    ("late.md", false),
    ("notes.md", false),
    ("notes.md", false),
    ("notes.md", false),
    ("a.md", true),
    ("b.md", false),
    ("relayed.md", false),
    ("notified.md", false),
    ("c.md", true),
];

fn files(blocks: &[Block]) -> Vec<(String, bool, bool)> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Attachment(a) if a.kind == AttachmentKind::File => {
                Some((a.name.clone(), a.given, ClaudeAdapter.hands_over(a)))
            }
            _ => None,
        })
        .collect()
}

/// Folds `lines` cold, then resumed at every point a durable resume can take, and checks each
/// resume folds to the cold blocks; returns the cold blocks and how many resumes were taken.
fn every_resume_point(lines: &[String]) -> (Vec<Block>, usize) {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut cold = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in lines {
        cold.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let expected = cold.fold().0;
    let mut resumed = 0;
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
        // Through the bytes a cache holds, so a field that does not survive them shows.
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
        resumed += 1;
    }
    (expected, resumed)
}

#[test]
fn only_a_file_the_prompt_names_is_handed_over_cold_and_resumed() {
    let (blocks, resumed) = every_resume_point(&session());
    assert!(resumed >= 5, "resume points were taken: {resumed}");
    let got = files(&blocks);
    let want: Vec<(String, bool, bool)> = EXPECTED
        .iter()
        .map(|&(n, g)| (n.to_string(), g, g))
        .collect();
    assert_eq!(got, want);
}

/// A cache written before the field existed holds no `given`: it loads as not given, so nothing
/// it holds is handed over until the session is folded again.
#[test]
fn a_cached_attachment_from_before_the_field_is_not_given() {
    let (blocks, _) = every_resume_point(&session());
    let first = blocks
        .iter()
        .find(|b| matches!(b, Block::Attachment(a) if a.given))
        .expect("a given file");
    let mut v = serde_json::to_value(first).unwrap();
    let text = v.to_string();
    assert!(text.contains("\"given\":true"), "{text}");
    let att = v
        .as_object_mut()
        .and_then(|o| o.values_mut().next())
        .and_then(|a| a.as_object_mut())
        .expect("the attachment's fields");
    att.remove("given");
    let old: Block = serde_json::from_value(v).unwrap();
    let Block::Attachment(a) = old else {
        panic!("an attachment")
    };
    assert!(!a.given);
    assert!(!ClaudeAdapter.hands_over(&a));
}
