//! #s1139: what `own_files.rs` holds for Claude's `Write`, for Codex's patch tool. A file a patch
//! ADDED is the session's own (`ToolUse::own_file`), from that change on, cold and resumed. Codex
//! does not record whether an added file replaced one already there, and Hong chose to count every
//! file it added (#s1160). Nothing else counts: a patch that failed, was declined, was rejected or
//! says no status, a file only updated or moved to, one added on another machine, a path that is
//! not absolute or that the patch's header line cannot hold.
mod support;

use claude_replay_agents::CodexAdapter;
use claude_replay_engine::model::Block;
use serde_json::{json, Value};
use support::{calls, every_resume_point};

/// Outside the session's cwd (`/w`), where the feature matters.
const NOTES: &str = "/out/notes.md";

fn at(s: usize) -> String {
    format!("2026-12-22T09:{:02}:{:02}.000Z", s / 60, s % 60)
}

fn meta(version: &str) -> Value {
    json!({"type": "session_meta",
           "payload": {"cwd": "/w", "originator": "codex-tui", "cli_version": version}})
}

fn message(role: &str, text: &str) -> Value {
    let kind = if role == "user" {
        "input_text"
    } else {
        "output_text"
    };
    json!({"type": "response_item", "payload": {"type": "message", "role": role,
           "content": [{"type": kind, "text": text}]}})
}

fn done() -> Value {
    json!({"type": "event_msg", "payload": {"type": "task_complete"}})
}

/// A finished patch as Codex 0.147 and later records it, `extra` over its usual fields.
fn patch(id: &str, changes: Value, extra: Value) -> Value {
    let mut item = json!({"type": "FileChange", "id": id, "status": "completed",
                          "changes": changes, "stdout": "", "stderr": ""});
    for (key, value) in extra.as_object().unwrap() {
        item[key] = value.clone();
    }
    json!({"type": "event_msg", "payload": {"type": "item_completed", "item": item}})
}

fn add(path: &str) -> Value {
    json!({path: {"type": "add", "content": "# N\n"}})
}

fn update(path: &str) -> Value {
    json!({path: {"type": "update", "unified_diff": "@@ -1 +1 @@\n-# N\n+# M\n", "move_path": null}})
}

/// Each line stamped a second after the one before.
fn lines(values: Vec<Value>) -> Vec<String> {
    values
        .into_iter()
        .enumerate()
        .map(|(s, mut v)| {
            v["timestamp"] = json!(at(s));
            v.to_string()
        })
        .collect()
}

/// The session, and the file of its own each edit names, in order.
fn session() -> (Vec<String>, Vec<Option<&'static str>>) {
    let none = || json!({});
    let steps: Vec<(Value, Vec<Option<&'static str>>)> = vec![
        (meta("0.174.0"), vec![]),
        (message("user", "write the notes"), vec![]),
        // Named before the session added it.
        (
            patch("p1", update(NOTES), json!({"status": "failed"})),
            vec![None],
        ),
        (patch("p2", add(NOTES), none()), vec![Some(NOTES)]),
        (patch("p3", update(NOTES), none()), vec![Some(NOTES)]),
        // A file the session only updated.
        (patch("p4", update("/w/conf.toml"), none()), vec![None]),
        // A patch that failed, one declined, one with no status: nothing was added for sure.
        (
            patch("p5", add("/w/fail.md"), json!({"status": "failed"})),
            vec![None],
        ),
        (patch("p6", update("/w/fail.md"), none()), vec![None]),
        (
            patch("p7", add("/w/no.md"), json!({"status": "declined"})),
            vec![None],
        ),
        (patch("p8", update("/w/no.md"), none()), vec![None]),
        (
            patch("p9", add("/w/open.md"), json!({"status": null})),
            vec![None],
        ),
        (patch("p10", update("/w/open.md"), none()), vec![None]),
        // One Codex rejected: no FileChange, only its wrapper's error.
        (
            json!({"type": "response_item", "payload": {"type": "custom_tool_call", "name": "exec",
                "call_id": "x1", "input": "const patch = \"*** Begin Patch\\n*** Add File: /w/rej.md\\n+x\\n*** End Patch\";\ntext(await tools.apply_patch(patch));\n"}}),
            vec![],
        ),
        (
            json!({"type": "response_item", "payload": {"type": "custom_tool_call_output", "call_id": "x1",
                "output": [{"type": "input_text", "text": "Script failed\nWall time 0.0 seconds\nOutput:\n"},
                           {"type": "input_text", "text": "Script error:\napply_patch verification failed"}]}}),
            vec![None],
        ),
        (patch("p11", update("/w/rej.md"), none()), vec![None]),
        (message("assistant", "noted"), vec![]),
        (done(), vec![]),
        (message("user", "again"), vec![]),
        // Added on another machine: a file of that name here is not the session's.
        (
            patch(
                "p12",
                add("/w/far.md"),
                json!({"environment_cwd": {"environment_id": "remote", "path": "file:///w"}}),
            ),
            vec![None],
        ),
        (patch("p13", update("/w/far.md"), none()), vec![None]),
        // …and on this one, as newer clients say.
        (
            patch(
                "p14",
                add("/w/near.md"),
                json!({"environment_cwd": {"environment_id": "local", "path": "file:///w"}}),
            ),
            vec![Some("/w/near.md")],
        ),
        // A relative path is relative to the patch's own folder, which may not be the session's.
        (patch("p15", add("rel.md"), none()), vec![None]),
        (patch("p16", update("/w/rel.md"), none()), vec![None]),
        // A path with a line break: the patch's header line would name `/w/key`, another file.
        (patch("p17", add("/w/key\nz"), none()), vec![None]),
        (patch("p18", add("/w/key\r"), none()), vec![None]),
        (patch("p19", update("/w/key"), none()), vec![None]),
        // Several files in one patch, in path order: each is its own edit.
        (
            patch(
                "p20",
                json!({
                    "/w/a.md": {"type": "add", "content": "a\n"},
                    "/w/b.md": {"type": "update", "unified_diff": "@@ -1 +1 @@\n-x\n+y\n", "move_path": null},
                    "/w/c.md": {"type": "add", "content": "c\n"},
                }),
                none(),
            ),
            vec![Some("/w/a.md"), None, Some("/w/c.md")],
        ),
        (message("assistant", "noted"), vec![]),
        (done(), vec![]),
        (message("user", "once more"), vec![]),
        // A file added in an earlier turn is still the session's.
        (patch("p21", update(NOTES), none()), vec![Some(NOTES)]),
        // A move names the file it moved; where it went was not added.
        (
            patch(
                "p22",
                json!({NOTES: {"type": "update", "unified_diff": "", "move_path": "/out/moved.md"}}),
                none(),
            ),
            vec![Some(NOTES)],
        ),
        (patch("p23", update("/out/moved.md"), none()), vec![None]),
        (
            patch(
                "p24",
                json!({NOTES: {"type": "delete", "content": "# M\n"}}),
                none(),
            ),
            vec![Some(NOTES)],
        ),
        // Added over a file that was there (the session updated it above): Codex records it as
        // any add, and Hong chose to count it (#s1160).
        (
            patch("p25", add("/w/conf.toml"), none()),
            vec![Some("/w/conf.toml")],
        ),
        (message("assistant", "noted"), vec![]),
        (done(), vec![]),
        (message("user", "and last"), vec![]),
        (
            patch("p26", update("/w/conf.toml"), none()),
            vec![Some("/w/conf.toml")],
        ),
        (message("assistant", "noted"), vec![]),
        (done(), vec![]),
    ];
    let mut values = Vec::new();
    let mut expected = Vec::new();
    for (value, own) in steps {
        values.push(value);
        expected.extend(own);
    }
    (lines(values), expected)
}

fn marks(blocks: &[Block]) -> Vec<Option<String>> {
    let mut got = Vec::new();
    calls(blocks, &mut got);
    assert!(got.iter().all(|(name, _)| name == "Edit"), "{got:?}");
    got.into_iter().map(|(_, own)| own).collect()
}

#[test]
fn only_a_file_a_patch_added_is_the_sessions_cold_and_resumed() {
    let (lines, expected) = session();
    let (blocks, resumed) = every_resume_point(&CodexAdapter, &lines);
    assert!(resumed >= 3, "resume points were taken: {resumed}");
    let expected: Vec<Option<String>> = expected.iter().map(|p| p.map(String::from)).collect();
    assert_eq!(marks(&blocks), expected);
    // What says the file was added draws nothing: only the move and the rejected patch have a
    // note under them.
    let notes: Vec<&str> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::ToolUse {
                output: Some(o), ..
            } => Some(o.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notes,
        ["apply_patch verification failed", "Moved to /out/moved.md"]
    );
}

/// Before 0.147 a patch is one call for all its files, and only its prose says it went through:
/// it creates nothing.
#[test]
fn a_patch_from_before_the_file_records_adds_nothing() {
    let call = |id: &str, header: &str| {
        json!({"type": "response_item", "payload": {"type": "custom_tool_call", "name": "apply_patch",
            "call_id": id, "input": format!("*** Begin Patch\n{header}\n+x\n*** End Patch")}})
    };
    let output = |id: &str| {
        json!({"type": "response_item", "payload": {"type": "custom_tool_call_output", "call_id": id,
            "output": "Success. Updated the following files:\nA /out/notes.md\n"}})
    };
    let lines = lines(vec![
        meta("0.142.5"),
        message("user", "write the notes"),
        call("c1", "*** Add File: /out/notes.md"),
        output("c1"),
        call("c2", "*** Update File: /out/notes.md\n@@"),
        output("c2"),
        message("assistant", "noted"),
        done(),
    ]);
    let (blocks, _) = every_resume_point(&CodexAdapter, &lines);
    assert_eq!(marks(&blocks), [None, None]);
}
