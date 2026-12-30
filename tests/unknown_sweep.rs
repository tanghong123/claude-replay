//! `agent-replay --unknown` sweeps EVERY agent's store, whatever directory it runs from (#276).
//!
//! It used the viewer's discovery, which is scoped to the working directory: run from `/tmp` it
//! swept nothing at all, while its own doc promised every store. A daily job started by launchd —
//! whose working directory is `/` — would have reported silence forever. These cases run the real
//! binary from a directory unrelated to the store, with every store and the cache home pointed
//! into the case's scratch, so nothing on this machine is read or reclaimed.

use std::path::{Path, PathBuf};
use std::process::Command;

const SID: &str = "0f0e0d0c-0000-4000-8000-000000000276";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cr-unknown-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `agent-replay <args>` from `cwd`, hermetic: every agent's store and the cache home under `root`.
fn run(root: &Path, cwd: &Path, args: &[&str]) -> (String, String, bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", root)
        .env("CLAUDE_PROJECTS_DIR", root.join("claude"))
        .env("CODEX_HOME", root.join("codex"))
        .env("QODER_PROJECTS_DIR", root.join("qoder"))
        .env("QODER_TASKS_ROOT", root.join("qoder-tasks"))
        .env("QODERWORK_PROJECTS_DIR", root.join("qoderwork"))
        .env("QODERWORK_DB", root.join("qoderwork.db"))
        .env("QWENWORK_PROJECTS_DIR", root.join("qwenwork"))
        .env("ANTIGRAVITY_CLI_HOME", root.join("antigravity"))
        .env("QWENWORK_DB", root.join("qwenwork.db"))
        .env("CLAUDE_REPLAY_CACHE", root.join("cache"))
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

/// A Claude store with one session, in a project nowhere near the working directory, carrying a
/// top-level record type no adapter knows.
fn store_with_a_new_shape(root: &Path) -> PathBuf {
    let project = root.join("claude").join("-work-elsewhere");
    std::fs::create_dir_all(&project).unwrap();
    let path = project.join(format!("{SID}.jsonl"));
    std::fs::write(
        &path,
        format!(
            "{}\n{}\n",
            r#"{"type":"user","cwd":"/work/elsewhere","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-09-25T00:00:00Z"}"#,
            r#"{"type":"a_record_nobody_has_seen","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","timestamp":"2026-09-25T00:00:01Z"}"#,
        ),
    )
    .unwrap();
    path
}

fn rows(stdout: &str) -> Vec<serde_json::Value> {
    stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

#[test]
fn the_sweep_is_machine_wide_whatever_the_working_directory() {
    let root = scratch("wide");
    store_with_a_new_shape(&root);
    let elsewhere = scratch("elsewhere");
    let (out, err, ok) = run(&root, &elsewhere, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 1 transcript"), "{err}");
    let rows = rows(&out);
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(rows[0]["agent"], "claude", "which adapter dropped it");
    assert_eq!(rows[0]["where"], "record.type");
    assert_eq!(rows[0]["name"], "a_record_nobody_has_seen");
    assert_eq!(rows[0]["count"], 1);
    assert_eq!(rows[0]["version"], "9.9.9", "the client that wrote it");
    assert_eq!(rows[0]["example"], SID, "the session to go and look in");
    // The table says the same, for a person.
    let (table, _, _) = run(&root, &elsewhere, &["--unknown"]);
    assert!(table.contains("a_record_nobody_has_seen"), "{table}");
}

/// #361: a new TOP-LEVEL key on a record the adapter reads is reported, `<type>.<key>` under
/// `record.key` — the category Claude Code's `promptId` went unseen for want of — and a key the
/// census knows (here `promptId` itself) is not.
#[test]
fn a_new_top_level_key_is_reported_and_a_known_one_is_not() {
    let root = scratch("record-key");
    let project = root.join("claude").join("-work-elsewhere");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(format!("{SID}.jsonl")),
        format!(
            "{}\n",
            r#"{"type":"user","cwd":"/work/elsewhere","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","promptId":"p-1","aKeyNobodyHasSeen":true,"message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-09-25T00:00:00Z"}"#,
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    let rows = rows(&out);
    assert_eq!(
        rows.len(),
        1,
        "one new key, and nothing for promptId: {out}"
    );
    assert_eq!(rows[0]["where"], "record.key");
    assert_eq!(rows[0]["name"], "user.aKeyNobodyHasSeen");
    assert_eq!(rows[0]["version"], "9.9.9");
    assert_eq!(rows[0]["example"], SID);
}

/// #s1223, #s1224: a Yield result (client 2.1.356) and a plugin's kept state (2.1.354), each as
/// measured, are not reported; one count above 0 is, by its own name. The other shapes that report
/// are the adapter's cases.
#[test]
fn a_yield_result_and_a_plugins_kept_state_are_known_as_measured() {
    let sweep = |name: &str, events: u32| {
        let root = scratch(name);
        let project = root.join("claude").join("-work-elsewhere");
        std::fs::create_dir_all(&project).unwrap();
        let said = "Resumed after 3 minutes: something arrived; it follows this line.";
        let at = |s: u32| format!("2026-12-22T10:00:{s:02}.000Z");
        let line = |mut record: serde_json::Value, s: u32| {
            record["sessionId"] = SID.into();
            record["cwd"] = "/work/elsewhere".into();
            record["version"] = "2.1.356".into();
            record["timestamp"] = at(s).into();
            format!("{record}\n")
        };
        let lines = [
            line(
                serde_json::json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": [{"type": "text", "text": "hi"}]}}),
                0,
            ),
            line(
                serde_json::json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "role": "assistant", "model": "claude-opus-5-5", "content": [{"type": "tool_use", "id": "y1", "name": "Yield", "input": {}}]}}),
                1,
            ),
            line(
                serde_json::json!({"type": "user", "uuid": "u2", "sourceToolAssistantUUID": "a1", "toolUseResult": {"content": said, "eventCount": events, "remainingWakeCount": 0}, "toolResultForClaude": [said], "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "y1", "content": [{"type": "text", "text": said}]}]}}),
                9,
            ),
            line(
                serde_json::json!({"type": "system", "uuid": "s1", "subtype": "informational", "level": "info", "isMeta": false, "content": "", "pluginRow": {"plugin": "tern-notes", "name": "state:kept", "data": {"key": "isWaiting", "value": false, "isCarried": true}}}),
                10,
            ),
        ];
        std::fs::write(project.join(format!("{SID}.jsonl")), lines.concat()).unwrap();
        let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
        assert!(ok, "{err}");
        assert!(err.contains("scanning 1 transcript"), "{err}");
        let mut found: Vec<String> = rows(&out)
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r["where"].as_str().unwrap(),
                    r["name"].as_str().unwrap()
                )
            })
            .collect();
        found.sort();
        found
    };
    assert_eq!(sweep("yield-known", 0), Vec::<String>::new());
    assert_eq!(
        sweep("yield-counted", 2),
        [
            "record.key user.toolResultForClaude",
            "toolUseResult.key eventCount"
        ],
        "a wait that counted two events is news, and so is what was said beside it"
    );
}

/// #s1221, #s1222: a background command's output beside its notice, in both carriers, and the Yield
/// a notice ended, each as measured (client 2.1.356), are not reported. A delivery with another
/// `status` is, wherever it sits: on a `user` record by its key, and inside an attachment, whose
/// keys the sweep does not walk, by a name of its own. So is a `yieldCallId` on a typed prompt. The
/// other shapes that report are the adapter's cases.
#[test]
fn a_background_commands_end_is_known_as_measured_in_both_carriers() {
    let end = |name: &str, status: &str, mode: &str, how: &str, code: i32, failed: bool| {
        let root = scratch(name);
        let project = root.join("claude").join("-work-elsewhere");
        std::fs::create_dir_all(&project).unwrap();
        let notice = format!("<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"count\" {how}</summary>\n</task-notification>");
        let given = serde_json::json!({"taskId": "b1", "status": status,
            "statusMessage": format!("Exited with code {code}. Full output: /tmp/skua/b1.output"),
            "createdAt": "2026-12-22T10:00:00.000Z", "lastUpdatedAt": "2026-12-22T10:00:05.000Z",
            "result": {"content": [{"type": "text", "text": "41 nests"}], "isError": failed}, "roundLayout": 2});
        let mut lines = String::new();
        for (s, mut record) in [
            serde_json::json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": [{"type": "text", "text": "hi"}]}}),
            serde_json::json!({"type": "attachment", "uuid": "t1", "yieldCallId": "y1", "attachment": {"type": "queued_command", "commandMode": mode, "prompt": notice, "taskDelivery": given}}),
            serde_json::json!({"type": "user", "uuid": "u2", "origin": {"kind": "task-notification"}, "taskDelivery": given, "message": {"role": "user", "content": notice}}),
        ]
        .into_iter()
        .enumerate()
        {
            record["sessionId"] = SID.into();
            record["cwd"] = "/work/elsewhere".into();
            record["version"] = "2.1.356".into();
            record["timestamp"] = format!("2026-12-22T10:00:0{s}.000Z").into();
            lines += &format!("{record}\n");
        }
        std::fs::write(project.join(format!("{SID}.jsonl")), lines).unwrap();
        let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
        assert!(ok, "{err}");
        assert!(err.contains("scanning 1 transcript"), "{err}");
        let mut found: Vec<String> = rows(&out)
            .iter()
            .map(|r| {
                format!(
                    "{} {} {}",
                    r["where"].as_str().unwrap(),
                    r["name"].as_str().unwrap(),
                    r["count"]
                )
            })
            .collect();
        found.sort();
        found
    };
    let sweep = |name: &str, status: &str, mode: &str| {
        end(name, status, mode, "failed with exit code 3", 3, true)
    };
    assert_eq!(
        sweep("end-known", "completed", "task-notification"),
        Vec::<String>::new()
    );
    assert_eq!(
        sweep("end-killed", "killed", "task-notification"),
        [
            "record.key user.taskDelivery 1",
            "text.envelope task_delivery 1"
        ]
    );
    assert_eq!(
        sweep("end-typed", "completed", "prompt"),
        [
            "record.key attachment.yieldCallId 1",
            "text.envelope task_delivery 1"
        ]
    );
    // #s1248: an exit the client calls no failure is known by its flag and the notice's phrase
    // together (2.1.356); either alone, or a phrase for another exit, is news.
    let none = "completed (exit code 1: No matches found)";
    let news = [
        "record.key user.taskDelivery 1",
        "text.envelope task_delivery 1",
    ];
    for (name, how, code, failed, want) in [
        ("end-none", none, 1, false, &[][..]),
        ("end-no-phrase", "failed with exit code 1", 1, false, &news),
        ("end-phrase-alone", none, 1, true, &news),
        ("end-other-code", none, 2, false, &news),
    ] {
        let found = end(name, "completed", "task-notification", how, code, failed);
        assert_eq!(found, want, "{name}");
    }
}

/// #s1164: the note Claude Code 2.1.354 writes the model after a slow command, whole: one fixed
/// client text, copied by a script from a real record. A copy of its own, so the case also holds
/// the adapter's.
const SLOW_NOTE: &str = "\
    One of your commands was slow. From now on, make slow commands finish sooner. Still run \
    every test and check you normally would, just as often, including the slow ones. Split \
    slow commands, such as test suites, into parts that don't depend on each other and run \
    them at the same time in one tool call. When you write a script to check or measure \
    something, make it finish in about a minute, unless you need a longer run to get a \
    reliable answer. Don't save time in a way that could overload the computer, damage the \
    user's project, or make the results less reliable. Before deleting something you didn't \
    create, look at what it contains, and ask first if it holds anything the user didn't \
    mention. Still ask for authorization when you normally would, and keep working if the \
    user asked you to.";

/// #s1208: the note clients 2.1.354 and 2.1.355 write the model after some of a person's prompts,
/// whole. A copy of its own, as `SLOW_NOTE` is.
const CORRECTIONS_NOTE: &str = "\
    Before your next step, check it against what the user corrected or asked for earlier in this \
    session, and keep to it.";

/// The same note as 2.1.358 words it (#s1405).
const CORRECTIONS_NOTE_2: &str = "\
    Before your next step, check it against what the user corrected or asked for about the work \
    earlier in this session, and keep to it. This doesn't change how you judge the user's safety.";

/// Where a client's `critical_system_reminder` sits, and which keys it carries there.
#[derive(Clone, Copy, PartialEq)]
enum Sits {
    /// Between a call's result and the answer, with `slowTurn: true` (#s1164).
    AfterAResult,
    /// Right after the prompt, at its timestamp, with no `slowTurn` (#s1208).
    AfterAPrompt,
}

/// A Claude store under `root` whose one session makes a Bash call and answers after it, with one
/// `critical_system_reminder` per `notes` where it `sits`, as 2.1.354 writes it.
fn store_with_reminders(root: &Path, sits: Sits, notes: &[&str]) -> PathBuf {
    let project = root.join("claude").join("-work-elsewhere");
    std::fs::create_dir_all(&project).unwrap();
    let record = |uuid: &str, parent: Option<&str>, more: serde_json::Value| {
        let mut r = serde_json::json!({
            "cwd": "/work/elsewhere", "sessionId": SID, "version": "2.1.354", "uuid": uuid,
            "parentUuid": parent, "isSidechain": false, "timestamp": "2026-12-22T01:00:00.000Z",
        });
        r.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        r.to_string()
    };
    let mut lines = vec![
        record(
            "u1",
            None,
            serde_json::json!({"type": "user",
                "message": {"role": "user", "content": "tally the plover counts"}}),
        ),
        record(
            "a1",
            Some("u1"),
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "role": "assistant",
                "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "toolu_s1",
                "name": "Bash", "input": {"command": "./tally"}}]}}),
        ),
        record(
            "r1",
            Some("a1"),
            serde_json::json!({"type": "user", "message": {"role": "user", "content":
                [{"type": "tool_result", "tool_use_id": "toolu_s1", "content": "41"}]}}),
        ),
    ];
    let (parent, at) = match sits {
        Sits::AfterAResult => ("r1", lines.len()),
        Sits::AfterAPrompt => ("u1", 1),
    };
    for (i, note) in notes.iter().enumerate() {
        let mut attachment = serde_json::json!({"type": "critical_system_reminder",
            "onlyAsSystemMessage": true, "content": note});
        if sits == Sits::AfterAResult {
            attachment["slowTurn"] = true.into();
        }
        let note = record(
            &format!("n{i}"),
            Some(parent),
            serde_json::json!({"type": "attachment", "attachment": attachment,
                "rendered": [{"content": format!("<system-reminder>{note}</system-reminder>")}],
                "renderedRole": "system"}),
        );
        lines.insert(at + i, note);
    }
    lines.push(record(
        "a2",
        Some("r1"),
        serde_json::json!({"type": "assistant", "message": {"id": "m2", "role": "assistant",
            "content": [{"type": "text", "text": "The counts are in."}]}}),
    ));
    let path = project.join(format!("{SID}.jsonl"));
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

/// A `critical_system_reminder` holding `note` is known by its WHOLE text: not reported, and the
/// session draws exactly what it draws without the record. The same record holding any of `changed`
/// is reported each time and draws nothing either.
fn assert_known_by_its_whole_text(name: &str, sits: Sits, note: &str, changed: &[String]) {
    let drawn = |root: &Path, path: &Path| {
        let (out, err, ok) = run(
            root,
            root,
            &[path.to_str().unwrap(), "--dump", "-", "--json", "--full"],
        );
        assert!(ok, "{err}");
        assert!(out.contains("The counts are in."), "{out}");
        out
    };
    let bare = scratch(&format!("{name}-bare"));
    let without = drawn(&bare, &store_with_reminders(&bare, sits, &[]));

    let root = scratch(name);
    let path = store_with_reminders(&root, sits, &[note]);
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 1 transcript"), "{err}");
    assert_eq!(out, "", "the note is known");
    assert_eq!(drawn(&root, &path), without, "and draws nothing");

    let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
    assert!(!changed.contains(&note), "each one is changed");
    let root = scratch(&format!("{name}-changed"));
    let path = store_with_reminders(&root, sits, &changed);
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    let rows = rows(&out);
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(rows[0]["where"], "attachment.type");
    assert_eq!(rows[0]["name"], "critical_system_reminder");
    assert_eq!(rows[0]["count"], changed.len(), "every changed text: {out}");
    assert_eq!(rows[0]["version"], "2.1.354");
    assert_eq!(
        drawn(&root, &path),
        without,
        "reported, and still not drawn"
    );
}

/// #s1164: the client's slow-command note. Every changed text keeps `slowTurn` true. Here rather
/// than beside the type's unit case, whose example and counts in the process-wide registry a second
/// case would race.
///
/// Dropping the text from the attachment arm turns the first half red; matching a prefix of it, or
/// `slowTurn` alone, or listing the type in `ATTACHMENT_TYPES_KNOWN`, turns the second.
#[test]
fn the_slow_turn_note_is_known_by_its_whole_text() {
    let opening = SLOW_NOTE.split_once(" Still ").unwrap().0;
    let changed = [
        // Its first two sentences alone, the whole with more after or before it, and one short.
        opening.to_string(),
        format!("{SLOW_NOTE} And more."),
        format!("First. {SLOW_NOTE}"),
        SLOW_NOTE.strip_suffix('.').unwrap().to_string(),
        // A word changed in the middle, and a text that names the command and its time.
        SLOW_NOTE.replacen("about a minute", "about an hour", 1),
        SLOW_NOTE.replacen("One of your commands was", "./tally took 17 s, which is", 1),
        String::new(),
    ];
    assert_known_by_its_whole_text("slow-turn", Sits::AfterAResult, SLOW_NOTE, &changed);
}

/// #s1208: the client's note to keep to what the person corrected, after their prompt. Dropping the
/// text from the attachment arm turns the first half red; matching a prefix of it turns the second.
#[test]
fn the_corrections_note_is_known_by_its_whole_text() {
    let changed = [
        // Cut short, one short, and the whole with more after or before it.
        CORRECTIONS_NOTE.split_once(',').unwrap().0.to_string(),
        CORRECTIONS_NOTE.strip_suffix('.').unwrap().to_string(),
        format!("{CORRECTIONS_NOTE} And more."),
        format!("First. {CORRECTIONS_NOTE}"),
        // A word changed in the middle, and a text that names the correction.
        CORRECTIONS_NOTE.replacen("earlier", "just now", 1),
        CORRECTIONS_NOTE.replacen(
            "what the user corrected or asked for",
            "\"count the plovers, not the terns\", as the user said",
            1,
        ),
    ];
    assert_known_by_its_whole_text(
        "corrections",
        Sits::AfterAPrompt,
        CORRECTIONS_NOTE,
        &changed,
    );
}

/// #s1405: the same note in 2.1.358's words. Dropping that text from the attachment arm turns the
/// first half red; matching a prefix of it, or either sentence alone, turns the second.
#[test]
fn the_corrections_notes_second_wording_is_known_by_its_whole_text() {
    let (first, second) = CORRECTIONS_NOTE_2.split_once(" This ").unwrap();
    let changed = [
        // The same words with other spaces: around them, and between the two sentences.
        format!(" {CORRECTIONS_NOTE_2}"),
        format!("{CORRECTIONS_NOTE_2}\n"),
        format!("{first}  This {second}"),
        // Each sentence alone, and the first wording with the new sentence after it.
        first.to_string(),
        format!("This {second}"),
        format!("{CORRECTIONS_NOTE} This {second}"),
        // One short, and the whole with more after or before it.
        CORRECTIONS_NOTE_2.strip_suffix('.').unwrap().to_string(),
        format!("{CORRECTIONS_NOTE_2} And more."),
        format!("First. {CORRECTIONS_NOTE_2}"),
        // A text that names the correction, and one that says something of the person.
        CORRECTIONS_NOTE_2.replacen(
            "what the user corrected or asked for",
            "\"count the plovers, not the terns\", as the user said",
            1,
        ),
        CORRECTIONS_NOTE_2.replacen(
            "This doesn't change",
            "The terns alarmed them. This changes",
            1,
        ),
    ];
    assert_known_by_its_whole_text(
        "corrections-2",
        Sits::AfterAPrompt,
        CORRECTIONS_NOTE_2,
        &changed,
    );
}

/// #s1210: a line that is `{}` holds nothing, so a file of it says nothing. A record with any key
/// and no type still reports as `(absent)`, and so does a line that is no object at all.
///
/// Taking the empty object out of the last arm, `(absent)` onto a known list, or a line that is no
/// object into the quiet arm turns this red.
#[test]
fn an_empty_object_is_no_record_type() {
    let root = scratch("empty-object");
    let write = |project: &str, id: &str, body: &str| {
        let project = root.join("claude").join(project);
        std::fs::create_dir_all(&project).unwrap();
        let path = project.join(format!("{id}.jsonl"));
        std::fs::write(path, body).unwrap();
    };
    let ordinary = r#"{"type":"user","cwd":"/work/elsewhere","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-09-25T00:00:00Z"}"#;
    write("-work-elsewhere", SID, &format!("{ordinary}\n"));
    write(
        "-work-empty",
        "11111111-2222-4333-8444-555555555555",
        "{}\n",
    );
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 2 transcript"), "{err}");
    assert_eq!(out, "", "an empty object is nothing new");

    write(
        "-work-odd",
        "22222222-3333-4444-8555-666666666666",
        "{\"plovers\":41}\n",
    );
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 3 transcript"), "{err}");
    let rows = rows(&out);
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(rows[0]["where"], "record.type");
    assert_eq!(rows[0]["name"], "(absent)");
    assert_eq!(rows[0]["count"], 1, "the empty object is not one of them");

    write(
        "-work-no-object",
        "33333333-4444-4555-8666-777777777777",
        "[]\n0\n",
    );
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 4 transcript"), "{err}");
    let rows = self::rows(&out);
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(rows[0]["name"], "(absent)");
    assert_eq!(
        rows[0]["count"], 3,
        "a list and a number are no records either"
    );
}

/// #s882: a key inside `message.usage` outside its census is a `record.key` row named
/// `assistant.usage.<key>`; the known keys beside it, and a null `fallback_credit`, are not.
#[test]
fn a_new_key_inside_usage_is_reported_and_the_known_ones_are_not() {
    let root = scratch("usage-key");
    let project = root.join("claude").join("-work-elsewhere");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(format!("{SID}.jsonl")),
        format!(
            "{}\n{}\n",
            r#"{"type":"user","cwd":"/work/elsewhere","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-09-25T00:00:00Z"}"#,
            r#"{"type":"assistant","cwd":"/work/elsewhere","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","uuid":"a1","message":{"id":"m1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":1,"service_tier":"standard","cache_creation":{"ephemeral_1h_input_tokens":0,"ephemeral_5m_input_tokens":0},"inference_geo":"global","speed":"standard","output_tokens_details":{"thinking_tokens":0},"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0},"iterations":[{"type":"message"}],"fallback_credit":null,"aUsageKeyNobodyHasSeen":0},"content":[{"type":"text","text":"hello"}]},"timestamp":"2026-09-25T00:00:01Z"}"#,
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    let rows: Vec<_> = rows(&out)
        .into_iter()
        .filter(|r| r["where"] == "record.key")
        .collect();
    assert_eq!(rows.len(), 1, "one new key inside usage: {out}");
    assert_eq!(rows[0]["agent"], "claude");
    assert_eq!(rows[0]["name"], "assistant.usage.aUsageKeyNobodyHasSeen");
    assert_eq!(rows[0]["version"], "9.9.9");
    assert_eq!(rows[0]["example"], SID);
}

#[test]
fn since_trims_by_mtime_and_json_says_nothing_when_nothing_is_new() {
    let root = scratch("since");
    let path = store_with_a_new_shape(&root);
    let two_days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86400);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(two_days_ago)
        .unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--since", "1d", "--json"]);
    assert!(ok, "{err}");
    assert!(
        err.contains("scanning 0 transcript"),
        "outside the window: {err}"
    );
    assert_eq!(out, "", "nothing new: nothing on stdout");
    let (out, _, ok) = run(&root, &root, &["--unknown", "--since", "3d", "--json"]);
    assert!(ok && out.contains("a_record_nobody_has_seen"), "{out}");
}

#[test]
fn json_and_since_are_refused_where_they_mean_nothing() {
    let root = scratch("refused");
    for (args, says) in [
        (&["--json"][..], "--json goes with"),
        (&["--since", "1d"][..], "--since goes with"),
    ] {
        let (_, err, ok) = run(&root, &root, args);
        assert!(!ok, "{args:?} ran");
        assert!(err.contains(says), "{args:?}: {err}");
    }
}

/// A model that produced tokens with no price is reported — its cost is dropped, and the session
/// reads as a lower bound — while a priced model in the same session is not.
#[test]
fn a_model_with_no_price_is_reported_and_a_priced_one_is_not() {
    let root = scratch("unpriced");
    let project = root.join("claude").join("-work-models");
    std::fs::create_dir_all(&project).unwrap();
    let assistant = |model: &str, ts: &str| {
        format!(
            r#"{{"type":"assistant","sessionId":"{SID}","version":"9.9.9","message":{{"role":"assistant","model":"{model}","content":[{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":10,"output_tokens":5}}}},"timestamp":"{ts}"}}"#
        )
    };
    std::fs::write(
        project.join(format!("{SID}.jsonl")),
        format!(
            "{}\n{}\n{}\n",
            r#"{"type":"user","cwd":"/work/models","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-09-25T00:00:00Z"}"#,
            assistant("claude-imaginary-9", "2026-09-25T00:00:01Z"),
            assistant("claude-opus-4-8", "2026-09-25T00:00:02Z"),
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    let rows = rows(&out);
    let unpriced: Vec<_> = rows
        .iter()
        .filter(|r| r["where"] == "model.unpriced")
        .collect();
    assert_eq!(unpriced.len(), 1, "{out}");
    assert_eq!(unpriced[0]["name"], "claude-imaginary-9");
    assert_eq!(unpriced[0]["agent"], "claude");
    assert_eq!(unpriced[0]["count"], 1, "sessions");
    assert_eq!(unpriced[0]["example"], SID);
}

/// #s671: a Qwenwork routing mode (`mode-` and 32 hex digits) is a model id the Qwenwork gateway
/// resolves to a backend model it never names, so no catalog can price it and the daily review
/// should not report it every day. The skip is the family's: the same id from a Claude session is
/// still news. The id is built from its shape; a real one never enters this repository.
#[test]
fn a_qwenwork_routing_mode_is_not_reported_unpriced_and_a_claude_model_still_is() {
    let root = scratch("routing-mode");
    let mode = format!("mode-{}", "0123456789abcdef".repeat(2));
    let qsid = "0f0e0d0c-0000-4000-8000-000000000671";
    let record = |sid: &str, version: &str, kind: &str, body: &str, ts: &str| {
        format!(
            r#"{{"type":"{kind}","cwd":"/work/models","sessionId":"{sid}","version":"{version}","message":{body},"timestamp":"{ts}"}}"#
        )
    };
    let assistant = format!(
        r#"{{"role":"assistant","model":"{mode}","content":[{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":10,"output_tokens":5}}}}"#
    );
    // Over the family's 4 KB floor, so the store lists it as a session.
    let prompt = format!(
        r#"{{"role":"user","content":[{{"type":"text","text":"{}"}}]}}"#,
        "count the terns ".repeat(300)
    );
    let qproject = root
        .join("qwenwork")
        .join("-Users-someone--qwenwork-workspace-models");
    std::fs::create_dir_all(&qproject).unwrap();
    std::fs::write(
        qproject.join(format!("{qsid}.jsonl")),
        format!(
            "{}\n{}\n",
            record(qsid, "1.1.71", "user", &prompt, "2026-09-25T00:00:00Z"),
            record(
                qsid,
                "1.1.71",
                "assistant",
                &assistant,
                "2026-09-25T00:00:01Z"
            ),
        ),
    )
    .unwrap();
    // A near miss in the same store (uppercase hex) is still reported: the Qwenwork files are
    // swept, read as Qwenwork's and priced, so the one left out is left out by the rule.
    let near = mode.to_uppercase().replacen("MODE-", "mode-", 1);
    let nsid = "0f0e0d0c-0000-4000-8000-000000000672";
    std::fs::write(
        qproject.join(format!("{nsid}.jsonl")),
        format!(
            "{}\n{}\n",
            record(nsid, "1.1.71", "user", &prompt, "2026-09-25T00:00:00Z"),
            record(
                nsid,
                "1.1.71",
                "assistant",
                &assistant.replace(&mode, &near),
                "2026-09-25T00:00:01Z"
            ),
        ),
    )
    .unwrap();
    let cproject = root.join("claude").join("-work-models");
    std::fs::create_dir_all(&cproject).unwrap();
    std::fs::write(
        cproject.join(format!("{SID}.jsonl")),
        format!(
            "{}\n{}\n",
            record(SID, "9.9.9", "user", &prompt, "2026-09-25T00:00:00Z"),
            record(
                SID,
                "9.9.9",
                "assistant",
                &assistant,
                "2026-09-25T00:00:01Z"
            ),
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 3 transcript"), "{err}");
    let mut unpriced: Vec<_> = rows(&out)
        .into_iter()
        .filter(|r| r["where"] == "model.unpriced")
        .map(|r| (r["agent"].clone(), r["name"].clone(), r["example"].clone()))
        .collect();
    unpriced.sort_by_key(|r| r.0.to_string());
    assert_eq!(
        unpriced,
        [
            ("claude".into(), mode.as_str().into(), SID.into()),
            ("qwenwork".into(), near.as_str().into(), nsid.into()),
        ],
        "{out}"
    );
}

/// #s1095: a Qoder CLI session's answers write their counts at 0 beside their credits, but a
/// compaction writes real counts beside its own, credited to the session's model. The Qoder
/// store's two credit-billed ids, `qmodel_latest` and the router `auto`, are not reported for
/// it, while the picker's dated `qmodel_38max` still is, and so is `qmodel_latest` from a Claude
/// session: the skip is the Qoder adapter's. Without it every Qoder session that compacted was
/// reported each day.
#[test]
fn a_compacted_qoder_session_on_a_credit_alias_is_not_reported_unpriced_and_a_dated_model_is() {
    let root = scratch("qoder-alias");
    let session = |sid: &str, model: &str| {
        let head = format!(
            r#"{{"type":"runtime-config","sessionId":"{sid}","model":"{model}","reasoningEffort":null,"contextWindow":null,"timestamp":1797400000000}}"#
        );
        let prompt = format!(
            r#"{{"type":"user","cwd":"/work/models","sessionId":"{sid}","version":"1.1.102-hotfix.6","message":{{"role":"user","content":[{{"type":"text","text":"hi"}}]}},"timestamp":"2026-12-17T01:00:00.000Z"}}"#
        );
        let answer = format!(
            r#"{{"type":"assistant","cwd":"/work/models","sessionId":"{sid}","version":"1.1.102-hotfix.6","message":{{"role":"assistant","id":"m1","model":"{model}","content":[{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"inference_geo":"","credits":1.5,"original_credits":1.5,"billable":true,"context_usage_ratio":0.1}}}},"timestamp":"2026-12-17T01:00:01.000Z"}}"#
        );
        let compaction = format!(
            r#"{{"type":"system","subtype":"compact_boundary","cwd":"/work/models","sessionId":"{sid}","version":"1.1.102-hotfix.6","uuid":"c-{sid}","compactMetadata":{{"trigger":"auto","preTokens":176000,"postTokens":9000}},"compactUsage":{{"input_tokens":175000,"output_tokens":6000,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"credits":17.0,"context_usage_ratio":0.88}},"timestamp":"2026-12-17T01:05:00.000Z"}}"#
        );
        format!("{head}\n{prompt}\n{answer}\n{compaction}\n")
    };
    let qproject = root.join("qoder").join("-work-models");
    std::fs::create_dir_all(&qproject).unwrap();
    let latest = "0f0e0d0c-0000-4000-8000-000000001095";
    let auto = "0f0e0d0c-0000-4000-8000-000000001096";
    let dated = "0f0e0d0c-0000-4000-8000-000000001097";
    for (sid, model) in [
        (latest, "qmodel_latest"),
        (auto, "auto"),
        (dated, "qmodel_38max"),
    ] {
        std::fs::write(qproject.join(format!("{sid}.jsonl")), session(sid, model)).unwrap();
    }
    let cproject = root.join("claude").join("-work-models");
    std::fs::create_dir_all(&cproject).unwrap();
    let claude = format!(
        "{}\n{}\n",
        r#"{"type":"user","cwd":"/work/models","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-12-17T01:00:00Z"}"#,
        r#"{"type":"assistant","cwd":"/work/models","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"assistant","model":"qmodel_latest","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":10,"output_tokens":5}},"timestamp":"2026-12-17T01:00:01Z"}"#,
    );
    std::fs::write(cproject.join(format!("{SID}.jsonl")), claude).unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 4 transcript"), "{err}");
    let mut unpriced: Vec<_> = rows(&out)
        .into_iter()
        .filter(|r| r["where"] == "model.unpriced")
        .map(|r| (r["agent"].clone(), r["name"].clone(), r["example"].clone()))
        .collect();
    unpriced.sort_by_key(|r| r.0.to_string());
    assert_eq!(
        unpriced,
        [
            ("claude".into(), "qmodel_latest".into(), SID.into()),
            ("qoder".into(), "qmodel_38max".into(), dated.into()),
        ],
        "{out}"
    );
}

/// A Claude store whose one session spawned one sub-agent, in the session's own `subagents/` dir,
/// the sub-agent's records carrying the root session's id as Claude Code writes them. `main` and
/// `sub` are extra lines for each transcript.
fn store_with_a_sub_agent(root: &Path, main: &[String], sub: &[String]) -> (PathBuf, PathBuf) {
    let project = root.join("claude").join("-work-tern");
    let subs = project.join(SID).join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    let head = r#"{"type":"user","cwd":"/work/tern","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"count the terns"}]},"timestamp":"2026-09-25T00:00:00Z"}"#;
    let sub_head = r#"{"type":"user","cwd":"/work/tern","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","isSidechain":true,"agentId":"a1","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"count the north colony"}]},"timestamp":"2026-09-25T00:00:01Z"}"#;
    let main_path = project.join(format!("{SID}.jsonl"));
    let sub_path = subs.join("agent-a1.jsonl");
    let lines = |first: &str, rest: &[String]| {
        std::iter::once(first.to_string())
            .chain(rest.iter().cloned())
            .map(|l| l + "\n")
            .collect::<String>()
    };
    std::fs::write(&main_path, lines(head, main)).unwrap();
    std::fs::write(&sub_path, lines(sub_head, sub)).unwrap();
    (main_path, sub_path)
}

/// #s370: a shape that only a SUB-AGENT transcript carries is reported. The sweep listed main
/// sessions alone, so 3 of 6 refusal notes and 4 of 8 sandbox attachments on one machine went
/// unseen, and a 2.1.310 shape stayed unreported for two weeks. The row's example is the root
/// session's id, which the sub-agent's records carry, and `--paths` resolves it to that session.
#[test]
fn a_shape_only_a_sub_agent_writes_is_reported_under_its_root_session() {
    let root = scratch("sub-agent");
    let (main_path, _) = store_with_a_sub_agent(
        &root,
        &[],
        &[r#"{"type":"a_record_only_sub_agents_write","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","isSidechain":true,"agentId":"a1","version":"9.9.9","timestamp":"2026-09-25T00:00:02Z"}"#.to_string()],
    );
    for window in [&[][..], &["--since", "1d"][..]] {
        let mut args = vec!["--unknown", "--json"];
        args.extend_from_slice(window);
        let (out, err, ok) = run(&root, &root, &args);
        assert!(ok, "{err}");
        assert!(
            err.contains("scanning 2 transcript"),
            "the session and its sub-agent, {window:?}: {err}"
        );
        let rows = rows(&out);
        assert_eq!(rows.len(), 1, "{window:?}: {out}");
        assert_eq!(rows[0]["where"], "record.type");
        assert_eq!(rows[0]["name"], "a_record_only_sub_agents_write");
        assert_eq!(rows[0]["count"], 1);
        assert_eq!(
            rows[0]["example"], SID,
            "the root session to go and look in"
        );
    }
    let (paths, err, ok) = run(&root, &root, &["--paths", SID]);
    assert!(ok, "the example resolves: {err}");
    assert!(
        paths.contains(&main_path.display().to_string()),
        "to the root session: {paths}"
    );
}

/// #s370: a model with no price used by a session AND its sub-agent is one session, not two:
/// the count says how many sessions read as a lower bound.
#[test]
fn a_model_with_no_price_counts_a_session_and_its_sub_agents_once() {
    let root = scratch("unpriced-sub");
    let assistant = |side: &str, ts: &str| {
        format!(
            r#"{{"type":"assistant","sessionId":"{SID}",{side}"version":"9.9.9","message":{{"role":"assistant","model":"claude-imaginary-9","content":[{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":10,"output_tokens":5}}}},"timestamp":"{ts}"}}"#
        )
    };
    store_with_a_sub_agent(
        &root,
        &[assistant("", "2026-09-25T00:00:03Z")],
        &[assistant(
            r#""isSidechain":true,"agentId":"a1","#,
            "2026-09-25T00:00:02Z",
        )],
    );
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 2 transcript"), "{err}");
    let rows = rows(&out);
    let unpriced: Vec<_> = rows
        .iter()
        .filter(|r| r["where"] == "model.unpriced")
        .collect();
    assert_eq!(unpriced.len(), 1, "{out}");
    assert_eq!(unpriced[0]["count"], 1, "one session: {out}");
    assert_eq!(unpriced[0]["example"], SID);
}

/// #s373: the QoderWork family's sub-agent transcripts are swept too. The family wrote them as
/// Claude Code does, `<project>/<session>/subagents/agent-*.jsonl`, but listed none, so a shape
/// only a Qwenwork or QoderWork sub-agent carried went unreported (aries-black held 42 such
/// Qwenwork files and 412 QoderWork ones). A symlinked project dir pointing at the same workspace
/// is a duplicate the family's walk skips, so the one sub-agent is read once, not twice. The
/// session's own transcript is under the family's size floor, so the sub-agent is all there is.
#[test]
fn a_shape_only_a_qwenwork_sub_agent_writes_is_reported_once() {
    let root = scratch("qwenwork-sub");
    let project = root
        .join("qwenwork")
        .join("-Users-someone--qwenwork-workspace-tern");
    let subs = project.join(SID).join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    std::fs::write(
        project.join(format!("{SID}.jsonl")),
        concat!(
            r#"{"type":"user","cwd":"/work/tern","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"1.1.71","message":{"role":"user","content":[{"type":"text","text":"count the terns"}]},"timestamp":"2026-09-25T00:00:00Z"}"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        subs.join("agent-a1.jsonl"),
        concat!(
            r#"{"type":"user","cwd":"/work/tern","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","isSidechain":true,"agentId":"a1","version":"1.1.71","message":{"role":"user","content":[{"type":"text","text":"count the north colony"}]},"timestamp":"2026-09-25T00:00:01Z"}"#,
            "\n",
            r#"{"type":"a_record_only_family_sub_agents_write","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","isSidechain":true,"agentId":"a1","version":"1.1.71","timestamp":"2026-09-25T00:00:02Z"}"#,
            "\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        &project,
        root.join("qwenwork")
            .join("-Users-someone--qwenwork-workspace-tern2"),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    assert!(
        err.contains("scanning 1 transcript"),
        "the sub-agent alone, once: {err}"
    );
    let rows = rows(&out);
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(
        rows[0]["agent"], "claude",
        "the family decodes with Claude's decoder, which is what dropped it"
    );
    assert_eq!(rows[0]["where"], "record.type");
    assert_eq!(rows[0]["name"], "a_record_only_family_sub_agents_write");
    assert_eq!(rows[0]["count"], 1);
    assert_eq!(
        rows[0]["example"], SID,
        "the root session to go and look in"
    );
}

/// #s385 (Hong's choice on #s384): a Codex store's file that no reader can open is a
/// `store.unread` row: a rollout with an ending nothing reads, named by that ending, and a
/// `.jsonl.zst` that does not decode, each counted in files with one path to go and look at.
/// Codex's own temporaries, a `.zst` beside its plain file and a `.zst` that decodes are not.
/// The sweep listed none of these before: a store's unreadable files were silent.
#[test]
fn a_codex_store_file_no_reader_can_open_is_reported() {
    let root = scratch("store-unread");
    let day = root.join("codex").join("sessions").join("2026/09/25");
    std::fs::create_dir_all(&day).unwrap();
    let head = |id: &str| {
        format!(
            r#"{{"timestamp":"2026-09-25T00:00:00Z","type":"session_meta","payload":{{"id":"{id}","cwd":"/work/skua","originator":"codex_cli_rs","cli_version":"0.170.0"}}}}"#
        ) + "\n"
    };
    let compress = claude_replay_core::source::compress_for_tests;
    // Read: a plain rollout, a compressed one that decodes, a .zst beside its plain twin.
    std::fs::write(day.join("rollout-a1.jsonl"), head("a1")).unwrap();
    std::fs::write(
        day.join("rollout-a2.jsonl.zst"),
        compress(head("a2").as_bytes()),
    )
    .unwrap();
    std::fs::write(day.join("rollout-a3.jsonl"), head("a3")).unwrap();
    std::fs::write(
        day.join("rollout-a3.jsonl.zst"),
        compress(head("a3").as_bytes()),
    )
    .unwrap();
    // Codex's own temporaries.
    std::fs::write(day.join("rollout-compress-x1.tmp"), b"partial").unwrap();
    std::fs::write(day.join(".rollout-materialize-x2"), b"partial").unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json", "--agent", "codex"]);
    assert!(ok, "{err}");
    let unread = |out: &str| -> Vec<serde_json::Value> {
        rows(out)
            .into_iter()
            .filter(|r| r["where"] == "store.unread")
            .collect()
    };
    assert!(
        unread(&out).is_empty(),
        "a store it can read reports nothing: {out}"
    );

    // Unreadable: a form nothing reads, and a compressed one that does not decode.
    let new_form = day.join("rollout-b1.jsonl.br");
    std::fs::write(&new_form, b"\x0b\x05\x80brotli bytes").unwrap();
    let broken = day.join("rollout-b2.jsonl.zst");
    let mut bytes = compress(head("b2").as_bytes());
    bytes.extend_from_slice(b"and then bytes that are no frame");
    std::fs::write(&broken, bytes).unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--json", "--agent", "codex"]);
    assert!(ok, "{err}");
    let mut got: Vec<(String, u64, String)> = unread(&out)
        .into_iter()
        .map(|r| {
            assert_eq!(r["agent"], "codex", "{r}");
            (
                r["name"].as_str().unwrap().to_string(),
                r["count"].as_u64().unwrap(),
                r["example"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            (".jsonl.br".to_string(), 1, new_form.display().to_string()),
            (
                ".jsonl.zst (does not decode)".to_string(),
                1,
                broken.display().to_string()
            ),
        ],
        "{out}"
    );
    // A person's table says the same.
    let (table, _, _) = run(&root, &root, &["--unknown", "--agent", "codex"]);
    assert!(
        table.contains("store.unread") && table.contains(".jsonl.br"),
        "{table}"
    );
}

#[test]
fn antigravity_reports_projection_drift_from_its_isolated_store() {
    let root = scratch("antigravity");
    let path = root
        .join("antigravity/brain")
        .join(SID)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(
        path.join("transcript.jsonl"),
        concat!(
            r#"{"step_index":0,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:00Z","truncated_fields":["thinking"],"input_tokens":7,"model":42,"tool_calls":[{"name":"read_file","args":{"Path":"notes.md"}}]}"#, "\n",
            r#"{"step_index":1,"type":"GENERIC","source":"SYSTEM","status":"DONE","created_at":"2026-10-07T10:00:01Z"}"#, "\n",
            r#"{"step_index":2,"type":"GENERIC","source":"MODEL","created_at":"2026-10-07T10:00:02Z"}"#, "\n",
            r#"{"step_index":3,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:03Z","content":"Unpaired result text"}"#, "\n",
        ),
    ).unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--agent", "agy", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("scanning 1 transcript(s)"), "{err}");
    let rows = rows(&out);
    for name in [
        "PLANNER_RESPONSE.truncated_fields",
        "PLANNER_RESPONSE.model (unexpected type)",
        "GENERIC with unexpected source",
        "GENERIC outside expected tool result positions",
        "invalid step envelope",
    ] {
        assert!(
            rows.iter()
                .any(|row| row["name"] == name && row["agent"] == "antigravity"),
            "{name}: {out}"
        );
    }
    let mismatch = rows
        .iter()
        .find(|row| row["name"] == "GENERIC outside expected tool result positions")
        .unwrap();
    assert_eq!(mismatch["count"], 1);
    assert!(
        rows.iter().any(|row| {
            row["agent"] == "antigravity"
                && row["where"] == "model.unpriced"
                && row["name"] == "(no model)"
                && row["example"] == SID
        }),
        "{out}"
    );

    let session = claude_replay_core::parse_session_as(
        claude_replay_core::Agent::ANTIGRAVITY,
        &path.join("transcript.jsonl"),
    )
    .unwrap();
    assert!(session.blocks().iter().any(|block| matches!(
        block, claude_replay_core::Block::ToolResult(text) if text == "Unpaired result text"
    )));
    std::fs::remove_dir_all(root).unwrap();
}

/// #s1274: agy 1.6.4 writes a command's exit code as a key of its result, which the adapter reads. A
/// whole number is no news, whatever its sign; a value the adapter cannot read is still reported.
#[test]
fn an_antigravity_exit_code_is_known_only_as_a_whole_number() {
    let root = scratch("antigravity-exit-code");
    let logs = root
        .join("antigravity/brain")
        .join(SID)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let swept = |codes: &[&str]| -> Vec<serde_json::Value> {
        let calls = vec![r#"{"name":"run_command","args":{"CommandLine":"x"}}"#; codes.len()];
        let mut lines = format!(
            r#"{{"step_index":0,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-12-25T10:00:00Z","tool_calls":[{}]}}"#,
            calls.join(",")
        );
        for (i, code) in codes.iter().enumerate() {
            lines += &format!(
                "\n{{\"step_index\":{},\"type\":\"GENERIC\",\"source\":\"MODEL\",\"status\":\"DONE\",\"created_at\":\"2026-12-25T10:00:01Z\",\"content\":\"x\",\"exit_code\":{code}}}",
                i + 1
            );
        }
        std::fs::write(logs.join("transcript.jsonl"), lines + "\n").unwrap();
        let (out, err, ok) = run(&root, &root, &["--unknown", "--agent", "agy", "--json"]);
        assert!(ok, "{err}");
        assert!(err.contains("scanning 1 transcript(s)"), "{err}");
        rows(&out)
            .into_iter()
            .filter(|row| row["name"].as_str().unwrap_or("").contains("exit_code"))
            .collect()
    };
    let known = swept(&["0", "126", "-1"]);
    assert!(known.is_empty(), "a whole number is read: {known:?}");
    let odd = swept(&[r#""126""#, "null", "1.5", "4294967296", "0"]);
    assert_eq!(odd.len(), 1, "{odd:?}");
    assert_eq!(odd[0]["name"], "GENERIC.exit_code (unexpected type)");
    assert_eq!(odd[0]["where"], "record.key");
    assert_eq!(
        odd[0]["count"], 4,
        "each value that cannot be read: {odd:?}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// #s1279: the end of a command an Antigravity session ran in the background is read by its wording,
/// so another wording must show here (#s1331, #s1335). Those measured are no news, and neither is a
/// message in which the task says nothing of itself.
#[test]
fn an_antigravity_background_end_worded_another_way_is_reported() {
    let root = scratch("antigravity-background-end");
    let logs = root
        .join("antigravity/brain")
        .join(SID)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let swept_from = |sender: &str, text: &str| -> Vec<serde_json::Value> {
        let task = format!("{SID}/task-1");
        let step = |step: u32, kind: &str, source: &str, status: &str, content: &str| {
            serde_json::json!({"step_index": step, "type": kind, "source": source, "status": status,
                "created_at": "2026-12-26T10:00:00Z", "content": content})
        };
        let mut planner = step(0, "PLANNER_RESPONSE", "MODEL", "DONE", "");
        planner["tool_calls"] =
            serde_json::json!([{"name": "run_command", "args": {"CommandLine": "x"}}]);
        let lines = [
            planner,
            step(1, "GENERIC", "MODEL", "RUNNING", &format!("Created At: x\nTool is running as a background task with task id: {task}\nTask Description: x\nTask logs are available at: file:///x.log")),
            step(2, "SYSTEM_MESSAGE", "SYSTEM", "DONE", &format!("<SYSTEM_MESSAGE>\n[Message] timestamp=x sender={sender} priority=x content={}\n</SYSTEM_MESSAGE>", text.replace("TASK", sender))),
        ];
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(logs.join("transcript.jsonl"), text).unwrap();
        let (out, err, ok) = run(&root, &root, &["--unknown", "--agent", "agy", "--json"]);
        assert!(ok, "{err}");
        assert!(err.contains("scanning 1 transcript(s)"), "{err}");
        rows(&out)
    };
    let swept = |text: &str| swept_from(&format!("{SID}/task-1"), text);
    const BODY: &str = "Duration: 5s\nCommand exited with code 3.\n\nNo output from the command.";
    for known in [
        format!("Task id \"TASK\" finished with result:\n{BODY}"),
        "Task id \"TASK\" was canceled with result:\nTool execution was canceled".to_string(),
        "Task id \"TASK\" finished with result:\nDuration: 0s\nCommand exited with code 0.\n\nNo output from the command.".to_string(),
        "Something else the client says.".to_string(),
        // Another task's name, and this one's below the first line, as a text it quotes would have it.
        "Task id \"another/task-9\" finished.".to_string(),
        "Something else the client says.\nTask id \"TASK\" finished.".to_string(),
        "The log of task \"TASK\" is long.".to_string(),
    ] {
        assert_eq!(swept(&known), Vec::<serde_json::Value>::new(), "{known}");
    }
    // The client's notice that it stopped everything, and one worded another way (#s1337).
    for (notice, reported) in [
        (
            "[Notice] All your background tasks have been stopped due to it.",
            false,
        ),
        (
            "[Notice] All your subagents and background tasks have been stopped due to it.",
            false,
        ),
        ("[Notice] Something else.", false),
        ("[Notice] All your tasks went away.", true),
    ] {
        let found = swept_from("system", notice);
        assert_eq!(!found.is_empty(), reported, "{notice}: {found:?}");
    }
    // One agent's words to another, sent under its conversation's id.
    let words = "Task 2: check the parser too, and send what you find to \"TASK\".";
    assert_eq!(swept_from(SID, words), Vec::<serde_json::Value>::new());
    const OTHER_WORDS: &str =
        "SYSTEM_MESSAGE of a background task that neither finished nor was canceled";
    for (odd, name) in [
        (
            format!("Task id \"TASK\" was put aside with result:\n{BODY}"),
            OTHER_WORDS,
        ),
        ("Task id \"TASK\" finished.".to_string(), OTHER_WORDS),
        (
            "Task id \"TASK\" was killed by signal 9.".to_string(),
            OTHER_WORDS,
        ),
        (
            format!("Task id \"TASK\" finished with output:\n{BODY}"),
            OTHER_WORDS,
        ),
        (
            format!("Task \"TASK\" finished with result:\n{BODY}"),
            OTHER_WORDS,
        ),
        (
            "Task id \"TASK\" finished with result:\nIt ended.".to_string(),
            "SYSTEM_MESSAGE of a background command's end in another shape",
        ),
        // The time and the output's own line as measured, and no exit code to be read above it.
        (
            "Task id \"TASK\" finished with result:\nDuration: 5s\nCommand was killed by signal 9.\n\nCommand output:\nhalf".to_string(),
            "SYSTEM_MESSAGE of a background command's end in another shape",
        ),
        (
            "Task id \"TASK\" finished with result:\nDuration: 5s\nCommand exited with code 4294967295.\n\nNo output from the command.".to_string(),
            "SYSTEM_MESSAGE of a background command's end in another shape",
        ),
        // The exit code as measured, and a time that can't be read, or none.
        (
            "Task id \"TASK\" finished with result:\nDuration: 1.5s\nCommand exited with code 0.\n\nNo output from the command.".to_string(),
            "SYSTEM_MESSAGE of a background command's end in another shape",
        ),
        (
            "Task id \"TASK\" finished with result:\nCommand exited with code 0.\n\nNo output from the command.".to_string(),
            "SYSTEM_MESSAGE of a background command's end in another shape",
        ),
    ] {
        let rows = swept(&odd);
        assert_eq!(rows.len(), 1, "{odd}: {rows:?}");
        assert_eq!(rows[0]["name"], name);
        assert_eq!(rows[0]["where"], "record.type");
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// Where each token of a header starts and ends, counted in CHARS because that is the unit
/// `{:<N$}` pads by (as `tests/field_coverage.rs` reads its own table). The header's cells carry
/// no spaces, so these are its column boundaries; a ROW's name may carry spaces (`GENERIC outside
/// expected tool result positions`), so rows are read against the header, never tokenised.
fn starts(line: &str) -> Vec<usize> {
    let mut v = Vec::new();
    let mut inside = false;
    for (i, c) in line.chars().enumerate() {
        if c == ' ' {
            inside = false;
        } else if !inside {
            v.push(i);
            inside = true;
        }
    }
    v
}

fn ends(line: &str) -> Vec<usize> {
    let mut v = Vec::new();
    let mut inside = false;
    for (i, c) in line.chars().enumerate() {
        if c == ' ' {
            if inside {
                v.push(i);
            }
            inside = false;
        } else {
            inside = true;
        }
    }
    if inside {
        v.push(line.chars().count());
    }
    v
}

/// #s875: every cell of `--unknown`'s table sits where its header's column does. Each row is
/// checked against the `--json` row it prints (the same rows in the same order), so a cell is
/// found by its own value, spaces and all: the count ends where `count` ends, and each other cell
/// starts where its header word starts, after a space, and is followed by one. Returns the rows.
fn assert_cells_line_up(table: &str, json: &str) -> Vec<serde_json::Value> {
    let rows = rows(json);
    let mut lines = table.lines();
    let head = lines.next().unwrap_or_else(|| panic!("no header: {table}"));
    let (hs, he) = (starts(head), ends(head));
    assert_eq!(hs.len(), 6, "six header words: {head:?}");
    let lines: Vec<&str> = lines.collect();
    assert_eq!(
        lines.len(),
        rows.len(),
        "one table row per --json row\n{table}\n{json}"
    );
    for (line, row) in lines.iter().zip(&rows) {
        let chars: Vec<char> = line.chars().collect();
        let count = row["count"].to_string();
        let before: String = chars.iter().take(he[0]).collect();
        assert!(
            before.trim_start() == count && chars.get(he[0]) == Some(&' '),
            "the count of {line:?} does not end where the header's does\n{table}"
        );
        for (col, key) in [
            (1, "agent"),
            (2, "where"),
            (3, "name"),
            (4, "version"),
            (5, "example"),
        ] {
            let want = row[key].as_str().unwrap_or("-");
            let at: String = chars.iter().skip(hs[col]).collect();
            let rest = at.strip_prefix(want);
            let ends_right = match rest {
                Some(rest) if col == 5 => rest.is_empty(),
                Some(rest) => rest.starts_with(' '),
                None => false,
            };
            assert!(
                chars.get(hs[col] - 1) == Some(&' ') && ends_right,
                "the {key} {want:?} of {line:?} does not start where the header's does, so \
                 this row is out of line with its neighbours'\n{table}"
            );
        }
    }
    rows
}

/// The Antigravity transcript `antigravity_reports_projection_drift_from_its_isolated_store`
/// sweeps: its names are the adapter's own, the longest 46 characters.
fn antigravity_store(root: &Path) {
    let path = root
        .join("antigravity/brain")
        .join("1d2f3a4b-0000-4000-8000-000000000875")
        .join(".system_generated/logs");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(
        path.join("transcript.jsonl"),
        concat!(
            r#"{"step_index":0,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:00Z","truncated_fields":["thinking"],"input_tokens":7,"model":42,"tool_calls":[{"name":"read_file","args":{"Path":"notes.md"}}]}"#, "\n",
            r#"{"step_index":1,"type":"GENERIC","source":"SYSTEM","status":"DONE","created_at":"2026-10-07T10:00:01Z"}"#, "\n",
            r#"{"step_index":2,"type":"GENERIC","source":"MODEL","created_at":"2026-10-07T10:00:02Z"}"#, "\n",
            r#"{"step_index":3,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:03Z","content":"Unpaired result text"}"#, "\n",
        ),
    )
    .unwrap();
}

/// #s875: the agent column was a fixed 10 and `antigravity` is 11, reportable since #s850; and
/// the name column a fixed 28, while that adapter's own names run to 46
/// (`GENERIC outside expected tool result positions`). So a box holding an Antigravity store
/// beside a Claude one printed rows out of line with each other and with the header.
#[test]
fn the_table_columns_line_up_for_a_box_whose_agents_are_named_differently() {
    let root = scratch("columns-two-agents");
    store_with_a_new_shape(&root);
    antigravity_store(&root);
    let (table, err, ok) = run(&root, &root, &["--unknown"]);
    assert!(ok, "{err}");
    let (json, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    let rows = assert_cells_line_up(&table, &json);
    // The premise, so this cannot pass by printing nothing of the kind it is about.
    let agent = |r: &serde_json::Value| r["agent"].as_str().unwrap_or_default().to_string();
    assert!(
        rows.iter().any(|r| agent(r) == "antigravity") && rows.iter().any(|r| agent(r) == "claude"),
        "two agents whose names are not the same length: {table}"
    );
    assert!(
        rows.iter()
            .any(|r| r["name"].as_str().unwrap_or_default().chars().count() > 28),
        "and a name longer than the 28 the column used to be: {table}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// #s875: the version column was a fixed 10, and a Qwenwork chat on its opencode engine is
/// mirrored at the ENGINE's version (#s657), 21 characters on the owner's box. The mirror here is
/// one of ours as `tests/field_coverage.rs` writes them, beside a Claude session at a version
/// that fits.
#[test]
fn the_table_columns_line_up_for_an_engine_version_longer_than_its_column() {
    const ENGINE: &str = "1.18.18-beta-26111701";
    let root = scratch("columns-engine-version");
    store_with_a_new_shape(&root);
    let mirror = root.join("opencode-mirror").join("-work-mirror");
    std::fs::create_dir_all(&mirror).unwrap();
    let msid = "0f0e0d0c-0000-4000-8000-000000000875";
    let mut body = format!(
        r#"{{"type":"runtime-config","sessionId":"{msid}","timestamp":"2026-12-05T00:00:00Z","model":"qwen-mode","reasoningEffort":null,"contextWindow":null}}"#
    ) + "\n";
    // A prompt over the family's 4 KiB floor, so the store lists the mirror as a session.
    body += &format!(
        r#"{{"type":"user","cwd":"/work","sessionId":"{msid}","version":"{ENGINE}","message":{{"role":"user","content":[{{"type":"text","text":"{}"}}]}},"timestamp":"2026-12-05T00:00:01Z"}}"#,
        "count the terns ".repeat(300)
    );
    body.push('\n');
    body += &format!(
        r#"{{"type":"a_record_the_engine_wrote","cwd":"/work","sessionId":"{msid}","version":"{ENGINE}","timestamp":"2026-12-05T00:00:02Z"}}"#
    );
    body.push('\n');
    std::fs::write(mirror.join(format!("{msid}.jsonl")), body).unwrap();
    let (table, err, ok) = run(&root, &root, &["--unknown"]);
    assert!(ok, "{err}");
    let (json, err, ok) = run(&root, &root, &["--unknown", "--json"]);
    assert!(ok, "{err}");
    let rows = assert_cells_line_up(&table, &json);
    let version = |r: &serde_json::Value| r["version"].as_str().unwrap_or_default().to_string();
    assert!(
        rows.iter().any(|r| version(r) == ENGINE) && rows.iter().any(|r| version(r) == "9.9.9"),
        "the engine's version beside one that fits: {table}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// The other half of #s875: the floors ARE the widths this table always printed, so a box whose
/// cells all fit prints exactly what it printed before. The whole table is compared byte for
/// byte against the old format strings, a new shape's row and an unpriced model's both, so each
/// floor (10, 28 and 10) fails this case when removed alone.
#[test]
fn a_table_whose_cells_fit_prints_what_it_always_did() {
    let root = scratch("columns-fit");
    let project = root.join("claude").join("-work-elsewhere");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(format!("{SID}.jsonl")),
        format!(
            "{}\n{}\n{}\n",
            r#"{"type":"user","cwd":"/work/elsewhere","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-09-25T00:00:00Z"}"#,
            r#"{"type":"a_record_nobody_has_seen","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","timestamp":"2026-09-25T00:00:01Z"}"#,
            r#"{"type":"assistant","sessionId":"0f0e0d0c-0000-4000-8000-000000000276","version":"9.9.9","message":{"role":"assistant","model":"claude-imaginary-9","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":10,"output_tokens":5}},"timestamp":"2026-09-25T00:00:02Z"}"#,
        ),
    )
    .unwrap();
    let (table, err, ok) = run(&root, &root, &["--unknown"]);
    assert!(ok, "{err}");
    let want = format!(
        "{:>8}  {:<10} {:<18} {:<28} {:<10} example\n\
         {:>8}  {:<10} {:<18} {:<28} {:<10} {}\n\
         {:>8}  {:<10} {:<18} {:<28} {:<10} {}\n",
        "count",
        "agent",
        "where",
        "name",
        "version",
        1,
        "claude",
        "record.type",
        "a_record_nobody_has_seen",
        "9.9.9",
        SID,
        1,
        "claude",
        "model.unpriced",
        "claude-imaginary-9",
        "-",
        SID,
    );
    assert_eq!(table, want, "a box whose cells all fit keeps its widths");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn codex_still_reports_unpriced_usage_with_an_empty_model_name() {
    let root = scratch("codex-empty-model");
    let day = root.join("codex/sessions/2026/10/07");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(day.join("rollout-missing-model.jsonl"), concat!(
        r#"{"timestamp":"2026-10-07T10:00:00Z","type":"session_meta","payload":{"id":"local-model-test","cwd":"/work/models","originator":"codex_cli_rs"}}"#, "\n",
        r#"{"timestamp":"2026-10-07T10:00:01Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":7,"output_tokens":3}}}}"#, "\n",
    )).unwrap();
    let (out, err, ok) = run(&root, &root, &["--unknown", "--agent", "codex", "--json"]);
    assert!(ok, "{err}");
    let rows = rows(&out);
    assert!(
        rows.iter().any(|row| {
            row["agent"] == "codex" && row["where"] == "model.unpriced" && row["name"] == ""
        }),
        "{out}"
    );
    std::fs::remove_dir_all(root).unwrap();
}
