//! #s1138 (Hong's choice on #s1137, "Open files the session created itself"): a file the session
//! created whole with its own `Write` is handed over as a file it sent is, wherever it lives, and
//! so is every later call naming it in the same transcript. The fold marks each such call
//! (`ToolUse::own_file`). Nothing else counts: a file named before the session created it, a
//! `Write` that failed, that the person declined, that overwrote a file or whose result does not
//! say it created one, a file the session only edited, one a shell command wrote. That has to
//! hold for a cold fold and for a durable resume taken at any point, the created files carried
//! across the resume as the meta stream carries them.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::model::Block;
use claude_replay_engine::{adapter::TranscriptAdapter, SessionAccumulator};
use serde_json::{json, Value};

const CWD: &str = "/w";

fn at(s: u32) -> String {
    format!("2026-12-20T09:{:02}:{:02}.000Z", s / 60, s % 60)
}

fn prompt(text: &str, s: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": at(s), "message": {"role": "user", "content": text}})
        .to_string()
}

fn reply(s: u32) -> String {
    json!({"type": "assistant", "cwd": CWD, "timestamp": at(s),
           "message": {"role": "assistant", "id": format!("msg{s}"), "model": "claude-opus-4-8", "stop_reason": "end_turn",
                       "usage": {"input_tokens": 1, "output_tokens": 5}, "content": [{"type": "text", "text": "noted"}]}})
    .to_string()
}

fn call(id: &str, name: &str, input: Value, s: u32) -> String {
    json!({"type": "assistant", "cwd": CWD, "timestamp": at(s),
           "message": {"role": "assistant", "id": format!("msg{s}"), "model": "claude-opus-4-8",
                       "usage": {"input_tokens": 1, "output_tokens": 5},
                       "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
    .to_string()
}

/// A result as Claude Code writes one that went through.
fn ok(id: &str, text: &str, tur: Value, s: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": at(s), "toolUseResult": tur,
           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}})
    .to_string()
}

/// One it marks as an error: a failure, or the person declining the call.
fn failed(id: &str, text: &str, s: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": at(s), "toolUseResult": format!("Error: {text}"),
           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": true}]}})
    .to_string()
}

/// One marked as an error whose result object still says `create`: no client was seen writing
/// it, but the error mark alone must refuse it (#s1142 D1).
fn erred_create(id: &str, path: &str, s: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": at(s),
           "toolUseResult": {"type": "create", "filePath": path, "content": "x", "structuredPatch": []},
           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "failed", "is_error": true}]}})
    .to_string()
}

/// One with no result object at all.
fn bare(id: &str, text: &str, s: u32) -> String {
    json!({"type": "user", "cwd": CWD, "timestamp": at(s),
           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}})
    .to_string()
}

fn write(id: &str, path: &str, s: u32) -> [String; 2] {
    [
        call(
            id,
            "Write",
            json!({"file_path": path, "content": "# N\n"}),
            s,
        ),
        ok(
            id,
            &format!("File created successfully at: {path}"),
            json!({"type": "create", "filePath": path, "content": "# N\n", "structuredPatch": []}),
            s + 1,
        ),
    ]
}

/// A `Write` over a file that was already there: Claude Code's result says `update`.
fn overwrite(id: &str, path: &str, s: u32) -> [String; 2] {
    [
        call(
            id,
            "Write",
            json!({"file_path": path, "content": "# W\n"}),
            s,
        ),
        ok(
            id,
            &format!("The file {path} has been updated successfully."),
            json!({"type": "update", "filePath": path, "content": "# W\n", "structuredPatch": [], "originalFile": "# old\n"}),
            s + 1,
        ),
    ]
}

fn edit(id: &str, path: &str, s: u32) -> [String; 2] {
    [
        call(
            id,
            "Edit",
            json!({"file_path": path, "old_string": "N", "new_string": "M"}),
            s,
        ),
        ok(
            id,
            &format!("The file {path} has been updated successfully."),
            json!({"filePath": path, "oldString": "N", "newString": "M", "structuredPatch": []}),
            s + 1,
        ),
    ]
}

fn read(id: &str, path: &str, s: u32) -> [String; 2] {
    [
        call(id, "Read", json!({"file_path": path}), s),
        ok(
            id,
            "     1\t# M",
            json!({"type": "text", "file": {"filePath": path, "content": "# M\n", "numLines": 1, "startLine": 1, "totalLines": 1}}),
            s + 1,
        ),
    ]
}

const NOTES: &str = "/w/x/notes.md";

/// The session: every case, in the order [`EXPECTED`] names them, over three turns so a resume
/// can fall between a file's creation and a later call naming it.
fn session() -> Vec<String> {
    let mut l = vec![prompt("write the notes", 1)];
    // Named before the session created it.
    l.extend([
        call("r0", "Read", json!({"file_path": NOTES}), 2),
        failed(
            "r0",
            "<tool_use_error>File does not exist.</tool_use_error>",
            3,
        ),
    ]);
    l.extend(write("w1", NOTES, 4));
    l.extend(edit("e1", NOTES, 6));
    // A Write that failed, and one the person declined: nothing was created.
    l.extend([
        call("w2", "Write", json!({"file_path": "/w/x/fail.md", "content": "x"}), 8),
        failed("w2", "<tool_use_error>EACCES: permission denied</tool_use_error>", 9),
        call("w3", "Write", json!({"file_path": "/w/x/declined.md", "content": "x"}), 10),
        failed("w3", "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed.", 11),
    ]);
    l.extend(edit("e2", "/w/x/fail.md", 12));
    // A file the session only edited.
    l.extend(edit("e3", "/w/conf.toml", 14));
    // A file a shell command wrote.
    l.extend([
        call("b1", "Bash", json!({"command": "echo hi > /w/x/sh.md"}), 16),
        ok(
            "b1",
            "",
            json!({"stdout": "", "stderr": "", "interrupted": false}),
            17,
        ),
    ]);
    l.extend(read("r1", "/w/x/sh.md", 18));
    // A Write over a file someone else made (Hong's option, "a file someone else made does not
    // count"): its whole new content is in the transcript, its first content never was.
    l.extend(overwrite("w4", "/w/x/old.md", 20));
    l.extend(edit("e5", "/w/x/old.md", 22));
    l.push(reply(24));
    // The next turn: the file stays the session's once its turn is committed.
    l.push(prompt("again", 30));
    l.extend(read("r2", NOTES, 31));
    l.extend([
        call(
            "m1",
            "MultiEdit",
            json!({"file_path": NOTES, "edits": [{"old_string": "M", "new_string": "O"}]}),
            33,
        ),
        ok(
            "m1",
            "Applied 1 edit.",
            json!({"filePath": NOTES, "edits": [], "structuredPatch": []}),
            34,
        ),
        call(
            "n1",
            "NotebookEdit",
            json!({"notebook_path": "/w/x/nb.ipynb", "new_source": "x"}),
            35,
        ),
        ok(
            "n1",
            "Updated cell.",
            json!({"notebook_path": "/w/x/nb.ipynb"}),
            36,
        ),
    ]);
    l.push(reply(38));
    l.push(prompt("once more", 40));
    l.extend(edit("e4", NOTES, 41));
    // Writing its own file again keeps it the session's.
    l.extend(overwrite("w5", NOTES, 43));
    l.push(reply(45));
    // #s1142 D1, D2: a Write marked as an error whose result still says `create`, one whose
    // result names no type, and one with no result object: none of them created its file.
    l.push(prompt("and the rest", 50));
    l.extend([
        call(
            "w6",
            "Write",
            json!({"file_path": "/w/x/err.md", "content": "x"}),
            51,
        ),
        erred_create("w6", "/w/x/err.md", 52),
        call(
            "w7",
            "Write",
            json!({"file_path": "/w/x/untyped.md", "content": "x"}),
            53,
        ),
        ok(
            "w7",
            "File created successfully at: /w/x/untyped.md",
            json!({"filePath": "/w/x/untyped.md", "content": "x"}),
            54,
        ),
        call(
            "w8",
            "Write",
            json!({"file_path": "/w/x/bare.md", "content": "x"}),
            55,
        ),
        bare("w8", "File created successfully at: /w/x/bare.md", 56),
    ]);
    l.extend(edit("e6", "/w/x/err.md", 57));
    l.extend(edit("e7", "/w/x/untyped.md", 59));
    l.extend(edit("e8", "/w/x/bare.md", 61));
    l.push(reply(63));
    l
}

const EXPECTED: &[(&str, Option<&str>)] = &[
    ("Read", None),
    ("Write", Some(NOTES)),
    ("Edit", Some(NOTES)),
    ("Write", None),
    ("Write", None),
    ("Edit", None),
    ("Edit", None),
    ("Read", None),
    ("Write", None),
    ("Edit", None),
    ("Read", Some(NOTES)),
    ("MultiEdit", Some(NOTES)),
    ("NotebookEdit", None),
    ("Edit", Some(NOTES)),
    ("Write", Some(NOTES)),
    ("Write", None),
    ("Write", None),
    ("Write", None),
    ("Edit", None),
    ("Edit", None),
    ("Edit", None),
];

/// Every file call in the blocks, in order, wherever a span folded it.
fn calls(blocks: &[Block], out: &mut Vec<(String, Option<String>)>) {
    for b in blocks {
        match b {
            Block::ToolUse { name, own_file, .. }
                if matches!(
                    name.as_str(),
                    "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit"
                ) =>
            {
                out.push((name.clone(), own_file.clone()))
            }
            Block::Thinking { tools, .. } => calls(tools, out),
            Block::Withdrawn { reply, .. } => calls(reply, out),
            _ => {}
        }
    }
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
fn only_a_file_the_session_created_is_its_own_cold_and_resumed() {
    let (blocks, resumed) = every_resume_point(&session());
    assert!(resumed >= 3, "resume points were taken: {resumed}");
    let mut got = Vec::new();
    calls(&blocks, &mut got);
    let want: Vec<(String, Option<String>)> = EXPECTED
        .iter()
        .map(|&(n, p)| (n.to_string(), p.map(String::from)))
        .collect();
    assert_eq!(got, want);
}

/// The full parse folds as the live accumulator does.
#[test]
fn the_full_parse_marks_the_same_calls() {
    let dir = std::env::temp_dir().join(format!("cr-own-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.jsonl");
    std::fs::write(&path, session().join("\n") + "\n").unwrap();
    let t = claude_replay_core::parse_session(&path).unwrap();
    let mut got = Vec::new();
    calls(&t.blocks(), &mut got);
    let want: Vec<(String, Option<String>)> = EXPECTED
        .iter()
        .map(|&(n, p)| (n.to_string(), p.map(String::from)))
        .collect();
    assert_eq!(got, want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cache written before the field existed holds no `own_file`: such a call loads as naming no
/// file of the session's, so nothing it holds is handed over until the session is folded again.
#[test]
fn a_cached_call_from_before_the_field_is_not_the_sessions() {
    let (blocks, _) = every_resume_point(&session());
    let own = blocks
        .iter()
        .find(|b| {
            matches!(
                b,
                Block::ToolUse {
                    own_file: Some(_),
                    ..
                }
            )
        })
        .expect("a call naming a file the session created");
    let mut v = serde_json::to_value(own).unwrap();
    let call = v
        .as_object_mut()
        .and_then(|o| o.values_mut().next())
        .and_then(|a| a.as_object_mut())
        .expect("the call's fields");
    assert!(call.remove("own_file").is_some(), "{call:?}");
    let old: Block = serde_json::from_value(v).unwrap();
    assert!(matches!(old, Block::ToolUse { own_file: None, .. }));
}

/// #s1142 D3: the QoderWork family writes Claude's format, but whether its clients' `Write`
/// results say `create` as Claude Code's do was never measured, so the same session folded as
/// theirs hands nothing over. The calls are all there; none is marked.
#[test]
fn the_qoderwork_family_marks_nothing() {
    let adapter: &'static dyn TranscriptAdapter = &claude_replay_agents::QoderWorkAdapter;
    let mut acc = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in session() {
        acc.advance_at(offset, &line);
        offset += line.len() as u64 + 1;
    }
    let mut got = Vec::new();
    calls(&acc.fold().0, &mut got);
    let want: Vec<(String, Option<String>)> = EXPECTED
        .iter()
        .map(|&(n, _)| (n.to_string(), None))
        .collect();
    assert_eq!(got, want);
}
