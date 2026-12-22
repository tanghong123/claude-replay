//! #s1139: what `own_files.rs` holds for Claude's `Write`, for Codex's patch tool. A file a patch
//! ADDED is the session's own (`ToolUse::own_file`), from that change on, cold and resumed. Codex
//! does not record whether an added file replaced one already there, and Hong chose to count every
//! file it added (#s1160). Nothing else counts: a patch that failed, was declined, was rejected or
//! says no status, a file only updated or moved to, one added on another machine (or, by a client
//! that does not say where, in a session that has not said it has this machine alone), a path that
//! is not absolute or that the patch's header line cannot hold.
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
        (environments(true, &["local"]), vec![]),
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
        // A null place is no place said.
        (
            patch("n1", add("/w/null.md"), json!({"environment_cwd": null})),
            vec![Some("/w/null.md")],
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
        // The note under a move says nothing of a file added: moving one the session never
        // added makes neither name its own.
        (
            patch(
                "m1",
                json!({"/out/theirs.md": {"type": "update", "unified_diff": "", "move_path": "/out/taken.md"}}),
                none(),
            ),
            vec![None],
        ),
        (patch("m2", update("/out/theirs.md"), none()), vec![None]),
        (patch("m3", update("/out/taken.md"), none()), vec![None]),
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
        [
            "apply_patch verification failed",
            "Moved to /out/moved.md",
            "Moved to /out/taken.md"
        ]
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

/// The environments a session has, as Codex records them (0.145 on): a snapshot (`full`), or what
/// changed since the last.
fn environments(full: bool, ids: &[&str]) -> Value {
    let all: serde_json::Map<String, Value> = ids
        .iter()
        .map(|id| {
            let one = json!({"cwd": "/w", "shell": "zsh", "status": "available"});
            (id.to_string(), one)
        })
        .collect();
    json!({"type": "world_state",
           "payload": {"full": full, "state": {"environments": {"environments": all}}}})
}

/// A call as the model made it: the `exec` wrapper's JavaScript, or a patch by itself.
fn call(name: &str, id: &str, input: &str) -> Value {
    json!({"type": "response_item", "payload": {"type": "custom_tool_call", "name": name,
           "call_id": id, "input": input}})
}

fn output(id: &str) -> Value {
    json!({"type": "response_item", "payload": {"type": "custom_tool_call_output", "call_id": id,
           "output": [{"type": "input_text", "text": "Script completed\nOutput:\n{}"}]}})
}

/// The files of its own each edit names in a session of `version` holding `steps`, cold and from
/// every resume point.
fn owned(version: &str, steps: Vec<Value>) -> Vec<Option<String>> {
    let mut all = vec![meta(version), message("user", "go")];
    all.extend(steps);
    all.extend([message("assistant", "noted"), done()]);
    marks(&every_resume_point(&CodexAdapter, &lines(all)).0)
}

const FAR: &str = "/out/far.md";

/// What a session says of its machines in part: a merge patch over what it said before.
fn change(section: Value) -> Value {
    json!({"type": "world_state", "payload": {"full": false, "state": {"environments": section}}})
}

/// A client before 2026-12-20 does not say on the patch's record where it ran, and its session may
/// not say which machines it has either. Silence is not "this one": a file added then does not
/// count. A partial record is a change to what a whole one said, so it says which machines there
/// are only after a whole one in this same transcript.
#[test]
fn a_session_that_does_not_say_its_machines_creates_nothing() {
    let added = || patch("p1", add(FAR), json!({}));
    let whole =
        |state: Value| json!({"type": "world_state", "payload": {"full": true, "state": state}});
    let here = || json!({"local": {"cwd": "/w", "shell": "zsh", "status": "available"}});

    // A fork that points at its parent's transcript and copies none of it. Its first records are
    // changes to what the parent's said, which is not here: the parent may have had another.
    let fork = |said: Vec<Value>| {
        let mut all = vec![
            json!({"type": "session_meta", "payload": {"id": "child", "cwd": "/w",
            "originator": "codex-tui", "cli_version": "0.174.0", "forked_from_id": "parent",
            "history_base": {"thread_id": "parent", "end_ordinal_exclusive": 40}}}),
        ];
        all.push(message("user", "go"));
        all.extend(said);
        all.extend([added(), message("assistant", "noted"), done()]);
        marks(&every_resume_point(&CodexAdapter, &lines(all)).0)
    };
    let dated = change(json!({"current_date": "2026-12-22"}));
    let moved = change(json!({"environments": {"local": {"cwd": "/w/elsewhere"}}}));
    assert_eq!(fork(vec![]), [None], "says nothing");
    assert_eq!(fork(vec![dated.clone()]), [None], "says only the date");
    assert_eq!(
        fork(vec![moved.clone()]),
        [None],
        "says only what changed here"
    );
    let compacted = whole(json!({"environments": {"environments": here()}}));
    assert_eq!(
        fork(vec![moved, compacted]),
        [Some(FAR.to_string())],
        "then says them all"
    );

    // With the environment context off, a whole record has no such section. One that comes later,
    // as `codex exec` 0.178 writes it, says them all.
    let own = |said: Vec<Value>| owned("0.178.0", [said, vec![added()]].concat());
    let none = whole(json!({"agents_md": {}}));
    assert_eq!(own(vec![none.clone()]), [None], "no section");
    assert_eq!(
        own(vec![none.clone(), dated.clone()]),
        [None],
        "only the date"
    );
    let later = change(json!({"environments": here(), "current_date": "2026-12-22"}));
    assert_eq!(
        own(vec![none.clone(), later.clone()]),
        [Some(FAR.to_string())]
    );
    // The same with a turn's end between the two, where a page picks the session up (#s1181).
    let turn = [
        message("assistant", "noted"),
        done(),
        message("user", "next"),
    ];
    let mut apart = vec![none.clone()];
    apart.extend(turn);
    apart.push(later);
    assert_eq!(own(apart), [Some(FAR.to_string())], "a turn apart");
    // A record that does not say it is whole is not (#s1181).
    let unsaid = json!({"type": "world_state",
                        "payload": {"state": {"environments": {"environments": here()}}}});
    assert_eq!(own(vec![unsaid]), [None], "not said to be whole");

    // Said, then taken back; and what is not a map says nothing.
    let local = || environments(true, &["local"]);
    assert_eq!(own(vec![local(), dated]), [Some(FAR.to_string())]);
    for (what, said) in [
        ("the section goes", change(Value::Null)),
        ("the map goes", change(json!({"environments": null}))),
        (
            "this machine goes",
            change(json!({"environments": {"local": null}})),
        ),
        ("a list", change(json!({"environments": ["local"]}))),
        ("a whole one without it", none),
    ] {
        assert_eq!(own(vec![local(), said]), [None], "{what}");
    }
}

/// A client before 2026-12-20 does not say on the patch's record where it ran. The session's other
/// records say which machines it had, so an added file counts only while they name none but this
/// one (`local`): otherwise a file of that name here, which the session never wrote, would open.
#[test]
fn a_patch_with_no_place_said_counts_only_while_the_session_has_no_other_machine() {
    let added = |id: &str| patch(id, add(FAR), json!({}));
    let on = |ids: &[&str]| owned("0.160.0", vec![environments(true, ids), added("p1")]);
    assert_eq!(
        on(&["local"]),
        [Some(FAR.to_string())],
        "this machine alone"
    );
    assert_eq!(on(&["build", "local"]), [None], "one of two");
    assert_eq!(on(&["remote"]), [None], "another machine alone");
    assert_eq!(
        on(&["local", "local-2"]),
        [None],
        "a name that starts alike"
    );

    // Detached again, as a whole record has it: a patch may still be running there (#s1181).
    let detached = owned(
        "0.160.0",
        vec![
            environments(true, &["build", "local"]),
            environments(true, &["local"]),
            added("p1"),
        ],
    );
    assert_eq!(detached, [None], "another one before");

    // Attached while it runs: what was added before still counts, nothing after it does.
    let later = owned(
        "0.160.0",
        vec![
            environments(true, &["local"]),
            patch("p1", add(NOTES), json!({})),
            environments(false, &["build"]),
            added("p2"),
            patch("p3", update(NOTES), json!({})),
        ],
    );
    assert_eq!(later, [Some(NOTES.to_string()), None, Some(NOTES.into())]);

    // Turns later too, where a page picks the session up below the record that named it.
    let mut turns = vec![environments(true, &["build", "local"])];
    for _ in 0..3 {
        turns.extend([
            message("assistant", "noted"),
            done(),
            message("user", "next"),
        ]);
    }
    turns.push(added("p1"));
    assert_eq!(owned("0.160.0", turns), [None], "turns later");

    // A record that says where it ran is taken at its word.
    let place = |id: &str| json!({"environment_cwd": {"environment_id": id, "path": "file:///w"}});
    let said = owned(
        "0.178.0",
        vec![
            environments(true, &["build", "local"]),
            patch("p1", add(FAR), place("build")),
            patch("p2", add(NOTES), place("local")),
        ],
    );
    assert_eq!(said, [None, Some(NOTES.to_string())]);
}

/// Codex 0.178 has a feature, off by default, that lists the machines by name in a `roster` beside
/// an empty map (#s1181). One named only there is another machine all the same, and stays one when
/// the feature goes off and the next record names this machine alone by id. The list by itself does
/// not say this machine is here: it holds names the model was shown, which can be aliases.
#[test]
fn a_machine_named_only_in_the_roster_is_another_one() {
    let both = |names: Value, by_id: Value| {
        json!({"type": "world_state", "payload": {"full": true, "state": {
            "environments": {"roster": names, "environments": by_id}}}})
    };
    let roster = |names: &[&str]| both(json!(names), json!({}));
    let one = || json!({"cwd": "/w", "shell": "zsh", "status": "available"});
    let off = || change(json!({"roster": null, "environments": {"local": one()}}));
    let added = || patch("p1", add(FAR), json!({}));
    let after = |said: Value| owned("0.178.0", vec![said, off(), added()]);
    let then_off = |names: &[&str]| after(roster(names));
    assert_eq!(then_off(&["local"]), [Some(FAR.to_string())]);
    assert_eq!(then_off(&["build", "local"]), [None], "one of two");
    assert_eq!(then_off(&["build"]), [None], "another machine alone");
    assert_eq!(
        then_off(&["local-2"]),
        [None],
        "a name that starts as this one's"
    );
    // Shapes 0.178 does not write (#s1184): an entry that is no name, and another machine by id
    // beside a list of this one alone.
    assert_eq!(
        after(both(json!(["local", 1]), json!({}))),
        [None],
        "an entry that is no name"
    );
    assert_eq!(
        after(both(json!(["local"]), json!({"build": one()}))),
        [None],
        "named by id beside the list"
    );
    assert_eq!(
        owned("0.178.0", vec![roster(&["local"]), added()]),
        [None],
        "the list alone"
    );
}

/// The patch's own text can name the machine too, in whatever form the call carries it.
#[test]
fn a_patch_whose_text_names_another_machine_creates_nothing_here() {
    let text = |id: &str| {
        format!("*** Begin Patch\n*** Environment ID: {id}\n*** Add File: {FAR}\n+x\n*** End Patch")
    };
    let quoted = |id: &str| serde_json::to_string(&text(id)).unwrap();
    let run = |js: String| format!("text(await tools.apply_patch({js}));\n");
    let after = |made: Value| {
        owned(
            "0.147.0",
            vec![
                environments(true, &["local"]),
                made,
                patch("p1", add(FAR), json!({})),
                output("x1"),
            ],
        )
    };
    for (what, input) in [
        ("a double-quoted patch", run(quoted("build"))),
        ("a name that starts alike", run(quoted("local-2"))),
        ("a template", run(format!("`{}`", text("build")))),
        ("a name filled in", run(format!("`{}`", text("${where}")))),
        (
            "a name joined on",
            run("\"*** Begin Patch\\n*** Environment ID: \" + where + rest".to_string()),
        ),
    ] {
        assert_eq!(after(call("exec", "x1", &input)), [None], "{what}");
    }
    let direct = after(call("apply_patch", "x1", &text("build")));
    assert!(direct.iter().all(Option::is_none), "by itself: {direct:?}");
    let arguments = json!({"patch": text("build")}).to_string();
    let function = after(
        json!({"type": "response_item", "payload": {"type": "function_call",
        "name": "apply_patch", "call_id": "x1", "arguments": arguments}}),
    );
    assert!(function.iter().all(Option::is_none), "{function:?}");

    // This machine by name.
    assert_eq!(
        after(call("exec", "x1", &run(quoted("local")))),
        [Some(FAR.to_string())]
    );

    // Two patches in one call: the second is refused as the first is.
    let two = owned(
        "0.147.0",
        vec![
            environments(true, &["local"]),
            call(
                "exec",
                "x1",
                &(run(quoted("build")) + &run(quoted("build"))),
            ),
            patch("p1", add("/out/one.md"), json!({})),
            patch("p2", add(FAR), json!({})),
            output("x1"),
        ],
    );
    assert_eq!(two, [None, None]);
}

/// A sub-agent's rollout opens with a copy of its parent's records. What they say of its
/// environments holds for it, whether or not its own records say it again.
#[test]
fn a_sub_agent_has_the_machines_its_parent_had() {
    let started = claude_replay_engine::seam::epoch_secs(&at(0)).unwrap();
    let child = |ids: &[&str]| {
        let spawn = json!({"agent_path": "/root/x", "parent_thread_id": "p"});
        let all = lines(vec![
            json!({"type": "session_meta", "payload": {"id": "child", "cwd": "/w",
                "cli_version": "0.174.0", "source": {"subagent": {"thread_spawn": spawn}}}}),
            meta("0.174.0"),
            environments(true, ids),
            json!({"type": "event_msg",
                   "payload": {"type": "task_started", "started_at": started}}),
            patch("p1", add(FAR), json!({})),
            message("assistant", "noted"),
            done(),
        ]);
        marks(&every_resume_point(&CodexAdapter, &all).0)
    };
    assert_eq!(child(&["local"]), [Some(FAR.to_string())]);
    assert_eq!(child(&["build", "local"]), [None]);
}

/// "The last tool call failed" is true until a later one goes through. An added file's record says
/// it did, as a move's always has; an update's or a failed patch's writes no result, so it leaves
/// the failure standing.
#[test]
fn an_added_file_ends_an_earlier_failure_and_a_failed_one_does_not() {
    let failed = json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {
        "type": "CommandExecution", "id": "e1", "status": "failed", "exit_code": 1,
        "command": ["bash", "-lc", "false"], "aggregated_output": "boom"}}});
    let after = |tag: &str, next: Option<Value>| {
        let mut all = vec![
            meta("0.174.0"),
            environments(true, &["local"]),
            message("user", "go"),
            failed.clone(),
        ];
        all.extend(next);
        all.extend([message("assistant", "noted"), done()]);
        let path =
            std::env::temp_dir().join(format!("cr-own-codex-{tag}-{}.jsonl", std::process::id()));
        std::fs::write(&path, lines(all).join("\n") + "\n").unwrap();
        let pulse = claude_replay_engine::state::tail_pulse(&CodexAdapter, &path);
        let _ = std::fs::remove_file(&path);
        pulse.last_tool_error
    };
    assert!(after("alone", None));
    assert!(!after("added", Some(patch("p", add(NOTES), json!({})))));
    let refused = patch("p", add(NOTES), json!({"status": "failed"}));
    assert!(after("refused", Some(refused)));
    assert!(after("updated", Some(patch("p", update(NOTES), json!({})))));
}
