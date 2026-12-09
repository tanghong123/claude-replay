//! `agent-replay --field-coverage` (#363): a KNOWN field the newest client version stopped writing
//! is flagged, through the real binary, over a hermetic store — `--unknown` cannot see this, since
//! nothing NEW appears when a field merely goes empty.
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cr-coverage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(root: &Path, args: &[&str]) -> (String, String, bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_agent-replay"))
        .args(args)
        .current_dir(root)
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

/// A Qwenwork session of `n` answers at `version`, with or without their usage block, written
/// into `dir` — the app's own store, or one of the opencode mirrors this crate writes (#s657) —
/// and padded past the family's 4 KiB floor with `system` records no row is asked of.
fn qwork_session(dir: &Path, sid: &str, version: &str, n: usize, usage: bool) {
    std::fs::create_dir_all(dir).unwrap();
    // The family's own head row: no message, so no answer is asked of it.
    let mut body = format!(
        r#"{{"type":"runtime-config","sessionId":"{sid}","timestamp":"2026-12-05T00:00:00Z","model":"qwen-mode","reasoningEffort":null,"contextWindow":null}}"#
    );
    body.push('\n');
    for i in 0..n {
        let usage = if usage {
            r#","usage":{"input_tokens":4,"output_tokens":6}"#
        } else {
            ""
        };
        body += &format!(
            r#"{{"type":"assistant","cwd":"/work","sessionId":"{sid}","version":"{version}","timestamp":"2026-12-05T00:01:{:02}Z","message":{{"id":"q{i}","model":"qwen3-max","role":"assistant","content":[{{"type":"text","text":"ok"}}]{usage}}}}}"#,
            i % 60
        );
        body.push('\n');
    }
    while body.len() < 5 * 1024 {
        body += &format!(
            r#"{{"type":"system","sessionId":"{sid}","version":"{version}","timestamp":"2026-12-05T00:00:04Z","content":"padding past the family 4 KiB floor"}}"#
        );
        body.push('\n');
    }
    std::fs::write(dir.join(format!("{sid}.jsonl")), body).unwrap();
}

/// #s855: a box holding BOTH of this family's engine lines — a native chat and one of our
/// opencode mirrors — reports no drop whose whole meaning is that two engines are pooled.
///
/// Qwenwork picks an engine per chat, so a mirrored chat carries the ENGINE's version and a
/// native chat the CLIENT's: two version lines of one agent with very different field rates.
/// The direction written here is the one that fires. Today the engine line sorts newest (18
/// beats 1 at the second component) so the pooled comparison runs harmlessly; it flips the
/// moment a native line outranks the engine's, which a client 1.19 does.
///
/// The `--json` row's keys are asserted whole, because the decision this implements required
/// that they not change.
#[test]
fn two_engine_lines_of_one_family_are_not_each_others_past() {
    let root = scratch("engine-lines");
    // A mirror of ours, at the engine's version, writing usage on every answer.
    qwork_session(
        &root.join("opencode-mirror").join("-work-mirror"),
        "0f0e0d0c-0000-4000-8000-000000000855",
        "1.18.18-beta-26111701",
        40,
        true,
    );
    // The app's own store, at a client version that outranks the engine's, writing none.
    qwork_session(
        &root.join("qwenwork").join("-work-native"),
        "0f0e0d0c-0000-4000-8000-000000000856",
        "1.19.0",
        40,
        false,
    );
    let (out, err, ok) = run(
        &root,
        &["--field-coverage", "--json", "--agent", "qwenwork"],
    );
    assert!(ok, "{err}");
    assert!(
        err.contains("read 2 transcript"),
        "both lines are read, or this case proves nothing: {err}"
    );
    let rows = rows(&out);
    let usage: Vec<_> = rows
        .iter()
        .filter(|r| r["field"] == "assistant.message.usage")
        .collect();
    assert!(
        !usage.iter().any(|r| r["dropped"] == true),
        "a native line at 0% is not the engine line's successor: {usage:?}"
    );
    for v in ["1.18.18-beta-26111701", "1.19.0"] {
        assert!(
            usage.iter().any(|r| r["version"] == v),
            "both version lines are still reported, {v} among them: {usage:?}"
        );
    }
    let keys: Vec<&str> = usage[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["agent", "dropped", "field", "present", "rate", "records", "usual", "version"],
        "the line groups the comparison and is not reported: {:?}",
        usage[0]
    );
}

/// #s855: and the table a person reads still shows a REAL drop inside one line, even when the
/// other line's row for that field is healthy and sorts ahead of it.
///
/// That table shows one row per agent and field. Grouping the comparison by line means a mixed
/// box can hold one judged row per line for the same field, so without a preference the healthy
/// sibling wins by sort order alone and the drop is invisible — the one thing the table is read
/// for. Here the drop is in the MIRROR line, which sorts after the native line, so the
/// preference is what makes it visible.
#[test]
fn a_drop_inside_one_engine_line_is_still_shown_to_a_person() {
    let root = scratch("engine-lines-drop");
    let mirror = root.join("opencode-mirror").join("-work-mirror");
    // The mirror line's own past, then the engine version that stopped writing usage.
    qwork_session(
        &mirror,
        "0f0e0d0c-0000-4000-8000-000000000857",
        "1.18.18-beta-26111701",
        40,
        true,
    );
    qwork_session(
        &mirror,
        "0f0e0d0c-0000-4000-8000-000000000858",
        "1.19.0-beta-26120101",
        40,
        false,
    );
    // A healthy native line, which sorts ahead of the mirror's.
    qwork_session(
        &root.join("qwenwork").join("-work-native"),
        "0f0e0d0c-0000-4000-8000-000000000859",
        "1.1.71",
        40,
        true,
    );
    let (out, err, ok) = run(&root, &["--field-coverage", "--agent", "qwenwork"]);
    assert!(ok, "{err}");
    // Both lines get a row for the field, and the mirror's carries the drop. Found by its LINE
    // label rather than by position: the native line sorts first, so a search for the first row
    // naming the field would answer about the healthy client.
    let row_of = |line: &str| {
        out.lines()
            .find(|l| l.contains("assistant.message.usage ") && l.contains(line))
            .unwrap_or_default()
            .to_string()
    };
    let mirrored = row_of("qwenwork/opencode");
    assert!(
        mirrored.contains("DROPPED") && mirrored.contains("1.19.0-beta-26120101"),
        "the engine version that stopped writing usage is shown, and flagged: {out}"
    );
    let native = row_of("qwenwork ");
    assert!(
        native.contains("1.1.71") && !native.contains("DROPPED"),
        "and the healthy native line keeps its own row, unflagged: {out}"
    );
}

/// With NO drop in either line, a person still sees BOTH (#s855 review).
///
/// The regression this holds: one row per (agent, field) picked by map order, so the native
/// line — `None`, which sorts first — won whatever its version or record count, and on the
/// owner's own box that printed 0.0% of 1,058 records under a column headed NEWEST while the
/// same field was written 45.4% of 4,246 on the mirrored line. Neither drop case covers it,
/// both having a drop to prefer.
#[test]
fn two_engine_lines_with_no_drop_both_reach_a_person() {
    let root = scratch("engine-lines-both");
    qwork_session(
        &root.join("opencode-mirror").join("-work-mirror"),
        "0f0e0d0c-0000-4000-8000-00000000085a",
        "1.18.18-beta-26111701",
        40,
        true,
    );
    // The app's own store: a version that sorts FIRST here, fewer records, nothing written.
    qwork_session(
        &root.join("qwenwork").join("-work-native"),
        "0f0e0d0c-0000-4000-8000-00000000085b",
        "1.1.71",
        25,
        false,
    );
    let (out, err, ok) = run(&root, &["--field-coverage", "--agent", "qwenwork"]);
    assert!(ok, "{err}");
    let usage: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("assistant.message.usage "))
        .collect();
    assert_eq!(
        usage.len(),
        2,
        "one row per line, neither hiding the other: {out}"
    );
    assert!(
        usage
            .iter()
            .any(|l| l.contains("qwenwork/opencode") && l.contains("1.18.18-beta-26111701")),
        "the mirrored line's own newest version, with its own rate: {out}"
    );
    assert!(
        usage
            .iter()
            .any(|l| l.contains("1.1.71") && !l.contains("opencode")),
        "and the native line's, named apart from it: {out}"
    );
}

/// A session of `n` replies written by `version`, each with or without its usage block.
fn session(root: &Path, sid: &str, version: &str, n: usize, usage: bool) {
    let project = root.join("claude").join("-work-coverage");
    std::fs::create_dir_all(&project).unwrap();
    let mut out = String::new();
    for i in 0..n {
        let usage = if usage {
            r#","usage":{"input_tokens":3,"output_tokens":5}"#
        } else {
            ""
        };
        out += &format!(
            r#"{{"type":"assistant","cwd":"/work","sessionId":"{sid}","version":"{version}","requestId":"r{i}","timestamp":"2026-09-25T00:00:{:02}Z","message":{{"id":"m{i}","model":"claude-sonnet-5","role":"assistant","content":[{{"type":"text","text":"ok"}}]{usage}}}}}"#,
            i % 60
        );
        out.push('\n');
    }
    std::fs::write(project.join(format!("{sid}.jsonl")), out).unwrap();
}

#[test]
fn a_field_the_newest_version_stopped_writing_is_flagged() {
    let root = scratch("drop");
    session(
        &root,
        "0f0e0d0c-0000-4000-8000-000000000363",
        "2.1.1",
        25,
        true,
    );
    session(
        &root,
        "0f0e0d0c-0000-4000-8000-000000000364",
        "2.1.2",
        25,
        false,
    );
    let (out, err, ok) = run(&root, &["--field-coverage", "--json"]);
    assert!(ok, "{err}");
    let rows: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect();
    let usage = |version: &str| {
        rows.iter()
            .find(|r| r["field"] == "assistant.message.usage" && r["version"] == version)
            .unwrap_or_else(|| panic!("no usage row for {version}: {out}"))
            .clone()
    };
    let newest = usage("2.1.2");
    assert_eq!(newest["dropped"], true, "{newest}");
    assert_eq!(newest["rate"], 0.0);
    assert_eq!(
        newest["usual"], 1.0,
        "the version before it wrote usage on every reply"
    );
    assert_eq!(usage("2.1.1")["dropped"], false, "the past is not flagged");
    assert!(
        rows.iter().filter(|r| r["dropped"] == true).count() == 1,
        "the model, the ids and the timestamps did not move: {out}"
    );
    // A person's table says the same.
    let (table, _, _) = run(&root, &["--field-coverage"]);
    assert!(
        table
            .lines()
            .any(|l| l.contains("assistant.message.usage ") && l.contains("DROPPED")),
        "{table}"
    );
}

#[test]
fn the_mode_takes_since_and_json_and_refuses_unknown_beside_it() {
    let root = scratch("flags");
    let (_, err, ok) = run(&root, &["--field-coverage", "--since", "1d", "--json"]);
    assert!(ok, "--since and --json go with it: {err}");
    let (_, _, ok) = run(&root, &["--field-coverage", "--unknown"]);
    assert!(!ok, "one sweep at a time");
}

fn rows(out: &str) -> Vec<serde_json::Value> {
    out.lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

/// #s370: a sub-agent's records are counted with its session's. A Claude sub-agent lives in its
/// session's `subagents/` dir, and the sweep read main sessions alone, so a field only sub-agents
/// stopped writing went unseen.
#[test]
fn a_sub_agent_s_records_are_counted() {
    let root = scratch("sub-agent");
    let sid = "0f0e0d0c-0000-4000-8000-000000000370";
    session(&root, sid, "2.1.3", 3, true);
    let subs = root
        .join("claude")
        .join("-work-coverage")
        .join(sid)
        .join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    let mut sub = String::new();
    for i in 0..4 {
        sub += &format!(
            r#"{{"type":"assistant","cwd":"/work","sessionId":"{sid}","isSidechain":true,"agentId":"a1","version":"2.1.3","requestId":"s{i}","timestamp":"2026-09-25T00:01:{i:02}Z","message":{{"id":"sm{i}","model":"claude-sonnet-5","role":"assistant","content":[{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":3,"output_tokens":5}}}}}}"#
        );
        sub.push('\n');
    }
    std::fs::write(subs.join("agent-a1.jsonl"), sub).unwrap();
    let (out, err, ok) = run(&root, &["--field-coverage", "--json"]);
    assert!(ok, "{err}");
    assert!(err.contains("read 2 transcript"), "{err}");
    let usage = rows(&out)
        .into_iter()
        .find(|r| r["field"] == "assistant.message.usage" && r["version"] == "2.1.3")
        .unwrap_or_else(|| panic!("no usage row: {out}"));
    assert_eq!(
        usage["records"], 7,
        "3 replies in the session, 4 in its sub-agent: {usage}"
    );
}

/// #s370: Codex keeps a sub-agent in a rollout of its own, which its head marks; it is counted too.
#[test]
fn a_codex_sub_agent_rollout_is_counted() {
    let root = scratch("codex-sub-agent");
    let day = root.join("codex").join("sessions").join("2026/09/25");
    std::fs::create_dir_all(&day).unwrap();
    let head = |id: &str, lineage: &str| {
        format!(
            r#"{{"timestamp":"2026-09-25T00:00:00Z","type":"session_meta","payload":{{"id":"{id}","cwd":"/work/skua",{lineage}"originator":"codex_cli_rs","cli_version":"0.170.0"}}}}"#
        ) + "\n"
    };
    std::fs::write(day.join("rollout-m370.jsonl"), head("m370", "")).unwrap();
    std::fs::write(
        day.join("rollout-s370.jsonl"),
        head(
            "s370",
            r#""session_id":"m370","thread_source":"subagent","parent_thread_id":"m370","#,
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &["--field-coverage", "--json", "--agent", "codex"]);
    assert!(ok, "{err}");
    assert!(
        err.contains("read 2 transcript"),
        "the main rollout and its sub-agent's: {err}"
    );
    let cwd = rows(&out)
        .into_iter()
        .find(|r| r["agent"] == "codex" && r["field"] == "session_meta.cwd")
        .unwrap_or_else(|| panic!("no cwd row: {out}"));
    assert_eq!(cwd["records"], 2, "{cwd}");
}

/// #s383: a Codex rollout compressed to `.jsonl.zst` (Codex does so once one has gone seven days
/// untouched, so a 14-day window holds them) is counted as its JSONL. Read as raw bytes, it was
/// counted as a transcript read and gave no record at all.
#[test]
fn a_compressed_codex_rollout_is_counted() {
    let root = scratch("codex-zst");
    let day = root.join("codex").join("sessions").join("2026/09/25");
    std::fs::create_dir_all(&day).unwrap();
    let plain = day.join("rollout-z383.jsonl");
    std::fs::write(
        &plain,
        concat!(
            r#"{"timestamp":"2026-09-25T00:00:00Z","type":"session_meta","payload":{"id":"z383","cwd":"/work/skua","originator":"codex_cli_rs","cli_version":"0.170.0"}}"#,
            "\n",
            r#"{"timestamp":"2026-09-25T00:00:01Z","type":"turn_context","payload":{"cwd":"/work/skua","model":"gpt-5.6"}}"#,
            "\n",
        ),
    )
    .unwrap();
    claude_replay_core::source::compress_in_place_for_tests(&plain).unwrap();
    let (out, err, ok) = run(&root, &["--field-coverage", "--json", "--agent", "codex"]);
    assert!(ok, "{err}");
    assert!(err.contains("read 1 transcript"), "{err}");
    let rows = rows(&out);
    for field in ["session_meta.cwd", "turn_context.model"] {
        let row = rows
            .iter()
            .find(|r| r["agent"] == "codex" && r["field"] == field)
            .unwrap_or_else(|| panic!("no {field} row: {out}"));
        assert_eq!(row["records"], 1, "{row}");
        assert_eq!(row["rate"], 1.0, "{row}");
    }
}

/// #s850: the Antigravity adapter declares what its cost and cards read, so the sweep READS an agy
/// transcript. Until it did, Claude's and Codex's were the only declarations, and a transcript
/// whose adapter declares nothing is skipped before it is counted: `--field-coverage` over an agy
/// path answered `read 0 transcript(s)` and nothing watched a field of that format going empty.
/// The counts here are the whole claim — which records each row is asked of is what decides what
/// the row can catch.
#[test]
fn an_antigravity_transcript_is_read_and_its_fields_counted() {
    let root = scratch("antigravity");
    let logs = root
        .join("antigravity/brain")
        .join("1d2f3a4b-0000-4000-8000-000000000850")
        .join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(
        logs.join("transcript_full.jsonl"),
        concat!(
            r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-11-23T01:43:40Z","content":"Check two things"}"#,
            "\n",
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-11-23T01:43:41Z","model":"gemini-3.8-flash-medium","input_tokens":9689,"output_tokens":1,"cache_read_tokens":0}"#,
            "\n",
            r#"{"step_index":2,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-11-23T01:43:42Z","input_tokens":23728,"output_tokens":17784,"cache_read_tokens":0}"#,
            "\n",
            r#"{"step_index":3,"type":"PLANNER_RESPONSE","source":"MODEL","status":"ERROR","created_at":"2026-11-23T01:43:43Z"}"#,
            "\n",
            // No `created_at`, so `decode_line` drops it whole: a record that never renders.
            r#"{"step_index":4,"type":"GENERIC","source":"MODEL","status":"DONE","content":"ok"}"#,
            "\n",
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &["--field-coverage", "--json", "--agent", "agy"]);
    assert!(ok, "{err}");
    assert!(
        err.contains("read 1 transcript"),
        "the declaration is what makes the sweep read it: {err}"
    );
    let rows = rows(&out);
    let row = |field: &str| {
        rows.iter()
            .find(|r| r["agent"] == "antigravity" && r["field"] == field)
            .unwrap_or_else(|| panic!("no {field} row: {out}"))
            .clone()
    };

    // Asked of every model step, so usage that stops arriving falls to 0 instead of vanishing.
    for field in [
        "PLANNER_RESPONSE.input_tokens",
        "PLANNER_RESPONSE.output_tokens",
    ] {
        let counted = row(field);
        assert_eq!(
            counted["records"], 3,
            "every model step, the one that spent nothing included: {counted}"
        );
        assert_eq!(counted["present"], 2, "{counted}");
    }
    // Asked of a step that reports usage: which model spent it, and which part was cached.
    let model = row("PLANNER_RESPONSE.model");
    assert_eq!(
        model["records"], 2,
        "only the two steps that report usage: {model}"
    );
    assert_eq!(model["present"], 1, "{model}");
    let reads = row("PLANNER_RESPONSE.cache_read_tokens");
    assert_eq!(
        (reads["records"].clone(), reads["present"].clone()),
        (serde_json::json!(2), serde_json::json!(2)),
        "{reads}"
    );
    let writes = row("PLANNER_RESPONSE.cache_write_tokens");
    assert_eq!(
        (writes["records"].clone(), writes["present"].clone()),
        (serde_json::json!(2), serde_json::json!(0)),
        "this client has not been seen to record a cache write, which the catalog prices: {writes}"
    );
    let content = row("USER_INPUT.content");
    assert_eq!(content["records"], 1, "{content}");
    assert_eq!(content["present"], 1, "{content}");
    let stamp = row("step.created_at");
    assert_eq!(
        (stamp["records"].clone(), stamp["present"].clone()),
        (serde_json::json!(5), serde_json::json!(4)),
        "every step is asked, the undated one included, which is what asking through is_step \
         could not do: {stamp}"
    );

    // An agy step states no client version, so every row keys under `?` and none can be flagged.
    for r in rows.iter().filter(|r| r["agent"] == "antigravity") {
        assert_eq!(r["version"], "?", "{r}");
        assert_eq!(r["dropped"], false, "{r}");
        assert!(r["usual"].is_null(), "{r}");
    }
}

/// #s851: the Qoder leg. Its money is `usage.credits` — the model aliases are opaque and cannot be
/// priced from token counts — and the fold reads those credits in TWO places, so both are rows:
/// an answer's own usage, and a compaction's `compactUsage`, where on CLI >= 1.1.86 the credits
/// live ONLY there. The counts are the claim, and what each row is ASKED of is the whole of it:
/// `usage` and `usage.credits` are asked of every answer, and the compaction's credits of every
/// `compact_boundary` — never of a record that already carries the thing being watched, which is
/// how the two credits rows came to hold no records at all on the store that was measured, and so
/// were never reported, while `usage` beside them had its 28 and was reported at 0%. A row with no
/// records is invisible, and invisible is indistinguishable from an adapter that declares nothing.
#[test]
fn a_qoder_transcript_is_read_and_its_credits_counted() {
    let root = scratch("qoder");
    let project = root.join("qoder").join("-work-credits");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("0f0e0d0c-0000-4000-8000-000000000851.jsonl"),
        concat!(
            // An answer that reports usage AND says what it cost, carrying the TOP-LEVEL
            // `requestId` the fold's dedup key reads (`metrics.rs`, `message.id` + this).
            r#"{"type":"assistant","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","requestId":"req_0","timestamp":"2026-11-01T00:00:00Z","message":{"id":"m0","model":"qoder-opaque-alias","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":0,"output_tokens":0,"credits":1.25,"context_usage_ratio":0.07}}}"#,
            "\n",
            // Usage, but no credits: the money is the thing that went missing. Its request id
            // sits at `requestTokenAnchor.requestId`, which is where the ONE store measured puts
            // it on all 28 of its answers, with no top-level key at all — so this record is not
            // counted as present, and that is the point: the row watches the path the fold reads,
            // never the nested id, since watching the nested one would read 100% while telling a
            // reader the dedup key is satisfied on a client where the fold never builds one (the
            // key is built only inside the `message.usage` branch, which this client never writes).
            r#"{"type":"assistant","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","requestTokenAnchor":{"requestId":"req_1"},"timestamp":"2026-11-01T00:00:01Z","message":{"id":"m1","model":"qoder-opaque-alias","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":7,"output_tokens":9}}}"#,
            "\n",
            // No usage at all — the shape the measured client actually writes, and the one that
            // used to EMPTY the credits row rather than move it. Asked for credits all the same.
            r#"{"type":"assistant","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","timestamp":"2026-11-01T00:00:02Z","message":{"id":"m2","model":"qoder-opaque-alias","role":"assistant","content":[{"type":"text","text":"ok"}]}}"#,
            "\n",
            // A compaction that kept its credits, and one that did not. `subtype` is what makes
            // these compactions: the fold reads `compactUsage` only inside the `compact_boundary`
            // gate, so a record carrying the object WITHOUT the subtype is money the fold never
            // sees, and the family's census finds every `compactUsage` on a boundary line.
            r#"{"type":"system","subtype":"compact_boundary","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","timestamp":"2026-11-01T00:00:03Z","compactMetadata":{"trigger":"manual","preTokens":1000,"postTokens":100},"compactUsage":{"input_tokens":10,"output_tokens":2,"credits":0.5}}"#,
            "\n",
            r#"{"type":"system","subtype":"compact_boundary","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","timestamp":"2026-11-01T00:00:04Z","compactMetadata":{"trigger":"auto","preTokens":2000,"postTokens":200},"compactUsage":{"input_tokens":10,"output_tokens":2}}"#,
            "\n",
            // A boundary with NO `compactUsage` at all: the population is the fold's gate, so
            // this is counted and unmet. Asked the old way — of a record already carrying the
            // object — it would have been invisible, and a client that stopped writing the object
            // would have deleted the row instead of moving its rate.
            r#"{"type":"system","subtype":"compact_boundary","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","timestamp":"2026-11-01T00:00:05Z","compactMetadata":{"trigger":"auto","preTokens":3000,"postTokens":300}}"#,
            "\n",
            r#"{"type":"user","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000851","version":"1.1.86","timestamp":"2026-11-01T00:00:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t0","content":"done"}]},"toolUseResult":{"stdout":"done"}}"#,
            "\n",
        ),
    )
    .unwrap();
    let (out, err, ok) = run(&root, &["--field-coverage", "--json", "--agent", "qoder"]);
    assert!(ok, "{err}");
    assert!(
        err.contains("read 1 transcript"),
        "the declaration is what makes the sweep read it at all: {err}"
    );
    let rows = rows(&out);
    let row = |field: &str| {
        rows.iter()
            .find(|r| r["agent"] == "qoder" && r["field"] == field)
            .unwrap_or_else(|| panic!("no {field} row: {out}"))
            .clone()
    };
    let counts = |field: &str| {
        let r = row(field);
        (r["records"].clone(), r["present"].clone())
    };
    let n = |a: u64, b: u64| (serde_json::json!(a), serde_json::json!(b));

    // Asked of EVERY answer, so usage that stops arriving falls toward 0 rather than vanishing.
    assert_eq!(
        counts("assistant.message.usage"),
        n(3, 2),
        "every answer, the one reporting nothing included"
    );
    // THE money, and asked of every answer for the same reason as usage itself: on the client
    // that was measured no answer reports usage at all, and asked only of the ones that do, this
    // row held no records and was never reported — invisible, which reads exactly like an adapter
    // that declares nothing.
    assert_eq!(
        counts("assistant.message.usage.credits"),
        n(3, 1),
        "every answer asked, the one reporting no usage included"
    );
    // The other half of the same money, which a compaction keeps somewhere else entirely. The
    // population is the fold's own gate — every `compact_boundary` — so the boundary carrying no
    // `compactUsage` is counted and unmet instead of leaving the row empty.
    assert_eq!(
        counts("system.compactUsage.credits"),
        n(3, 1),
        "all three boundaries asked, one of them kept its credits"
    );
    // #s950: the context row's one fact, asked as every part of `usage` is, of the two answers
    // that report usage; the one carrying it is counted, and the answer with no usage is not asked.
    assert_eq!(
        counts("assistant.message.usage.context_usage_ratio"),
        n(2, 1)
    );
    assert_eq!(counts("assistant.message.model"), n(3, 3));
    assert_eq!(counts("assistant.message.id"), n(3, 3));
    // Declared for THIS agent though the qwork list leaves it out, and asked of every answer: the
    // fold builds its usage dedup key from `message.id` plus this, at the top level. One of the
    // three carries it there; one puts its id at `requestTokenAnchor.requestId`, the shape the
    // measured store writes on all 28 of its answers; one carries neither. So the row reads a
    // share rather than 100%, which is what a row watching the cost's own path does when the
    // client writes the id somewhere else.
    assert_eq!(counts("assistant.requestId"), n(3, 1));
    assert_eq!(
        counts("record.timestamp"),
        n(4, 4),
        "the three answers and the user record, never the system lines"
    );
    assert_eq!(counts("user.cwd"), n(1, 1));
    assert_eq!(counts("user.toolUseResult"), n(1, 1));

    // Left out for a reason of this agent's own, written in the declaration: Qoder's money is
    // credits and its aliases are unpriced, so the one-hour cache split moves nothing its cost
    // reads. (The qwork justification — 0 of 1,100 records — is MIRROR evidence and cannot speak
    // for this agent, which is why `requestId` is declared above rather than left out with it.)
    let absent = "assistant.message.usage.cache_creation";
    assert!(
        !rows
            .iter()
            .any(|r| r["agent"] == "qoder" && r["field"] == absent),
        "{absent} is not declared for this agent: {out}"
    );

    // Unlike an agy step (#s850), this client states its version, so a drop CAN be flagged here.
    for r in rows.iter().filter(|r| r["agent"] == "qoder") {
        assert_eq!(r["version"], "1.1.86", "{r}");
    }
}

/// #s851: the QoderWork family's leg, exercised on the shapes the Qwenwork MIRROR writes — which
/// is what a reader of this agent actually has, since every Qwenwork transcript measured was one
/// this crate projected from the opencode SQLite log (#s657). The claim that matters: the model
/// row tests a NON-EMPTY name, because the projector writes the empty string for a model it does
/// not know, and a presence test would read that as written and hide the one move the report
/// exists to catch.
#[test]
fn a_qwenwork_transcript_is_read_and_an_unnamed_model_is_not_counted() {
    let root = scratch("qwenwork");
    let project = root.join("qwenwork").join("-work-mirror");
    std::fs::create_dir_all(&project).unwrap();
    let mut body = String::from(concat!(
        // The family's own head row: no message, so no answer and no user row is asked of it.
        r#"{"type":"runtime-config","sessionId":"0f0e0d0c-0000-4000-8000-000000000852","timestamp":"2026-11-02T00:00:00Z","model":"qwen-mode","reasoningEffort":null,"contextWindow":null}"#,
        "\n",
        // What the projector writes when it does not know the model: present, and empty.
        r#"{"type":"assistant","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000852","version":"1.0.0","timestamp":"2026-11-02T00:00:01Z","message":{"id":"q0","model":"","role":"assistant","content":[{"type":"text","text":"ok"}]}}"#,
        "\n",
        r#"{"type":"assistant","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000852","version":"1.0.0","timestamp":"2026-11-02T00:00:02Z","message":{"id":"q1","model":"qwen3-max","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":4,"output_tokens":6,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
        "\n",
        // Reports usage AND what the agent figured it cost: the family's own money (#s662).
        r#"{"type":"assistant","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000852","version":"1.0.0","timestamp":"2026-11-02T00:00:03Z","message":{"id":"q2","model":"qwen3-max","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":4,"output_tokens":6,"cost_usd":0.0012}}}"#,
        "\n",
        r#"{"type":"user","cwd":"/work","sessionId":"0f0e0d0c-0000-4000-8000-000000000852","version":"1.0.0","timestamp":"2026-11-02T00:00:05Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t0","content":"done"}]},"toolUseResult":{"stdout":"done"}}"#,
        "\n",
    ));
    // The family's store scan skips a transcript under `MIN_TRANSCRIPT_BYTES` (4 KiB) as
    // single-prompt junk, so the fixture is padded past that floor with records NO row is asked
    // of: a `system` line carrying no `compactUsage` is neither a conversation record nor a
    // compaction, so every count asserted below is still the four records above. The floor is
    // worth knowing in its own right — coverage for this family never sees a smaller session,
    // and a fixture under it reads exactly like an adapter that declares nothing.
    while body.len() < 5 * 1024 {
        body += r#"{"type":"system","sessionId":"0f0e0d0c-0000-4000-8000-000000000852","version":"1.0.0","timestamp":"2026-11-02T00:00:04Z","content":"padding past the family's 4 KiB floor"}"#;
        body.push('\n');
    }
    std::fs::write(
        project.join("0f0e0d0c-0000-4000-8000-000000000852.jsonl"),
        body,
    )
    .unwrap();
    let (out, err, ok) = run(
        &root,
        &["--field-coverage", "--json", "--agent", "qwenwork"],
    );
    assert!(ok, "{err}");
    assert!(
        err.contains("read 1 transcript"),
        "the declaration is what makes the sweep read it at all: {err}"
    );
    let rows = rows(&out);
    let row = |field: &str| {
        rows.iter()
            .find(|r| r["agent"] == "qwenwork" && r["field"] == field)
            .unwrap_or_else(|| panic!("no {field} row: {out}"))
            .clone()
    };
    let counts = |field: &str| {
        let r = row(field);
        (r["records"].clone(), r["present"].clone())
    };
    let n = |a: u64, b: u64| (serde_json::json!(a), serde_json::json!(b));

    // THE claim: an empty model is asked and not counted. A presence test would read (3, 3).
    assert_eq!(
        counts("assistant.message.model"),
        n(3, 2),
        "the projector writes the empty string for a model it does not know"
    );
    assert_eq!(
        counts("assistant.message.usage"),
        n(3, 2),
        "asked of every answer; the projector writes usage only where the message has it"
    );
    // The family's money: asked of EVERY answer, because asked only of answers that report usage
    // it vanished on a native store where none do. The projector writes it only above zero, so an
    // absent one is a step that reported no cost rather than a key that moved.
    assert_eq!(
        counts("assistant.message.usage.cost_usd"),
        n(3, 1),
        "every answer asked, including the one with no usage; one step priced itself"
    );
    assert_eq!(counts("assistant.message.id"), n(3, 3));
    assert_eq!(
        counts("record.timestamp"),
        n(4, 4),
        "the three answers and the user record, never the runtime-config head"
    );
    assert_eq!(counts("user.cwd"), n(1, 1));
    assert_eq!(counts("user.toolUseResult"), n(1, 1));

    // Measured absent on 1,100 real mirror records, so declaring them would give this agent rows
    // that can only read 0% — a permanent accusation against a client that never wrote them.
    for absent in [
        "assistant.requestId",
        "assistant.message.usage.cache_creation",
        "assistant.message.usage.credits",
    ] {
        assert!(
            !rows
                .iter()
                .any(|r| r["agent"] == "qwenwork" && r["field"] == absent),
            "{absent} is not declared for this family: {out}"
        );
    }

    // The projector carries the client version through, so a drop can be flagged here too.
    for r in rows.iter().filter(|r| r["agent"] == "qwenwork") {
        assert_eq!(r["version"], "1.0.0", "{r}");
    }
}

/// The start offset of each whitespace-separated token in a line, and the end offset of each,
/// counted in CHARS because that is the unit `{:<N$}` pads by. The table's cells carry no
/// spaces, so these ARE its column boundaries: a left column lines up by its tokens' starts, a
/// right-aligned one by their ends. (Every cell printed today is ASCII, so chars and bytes agree;
/// counting chars is what keeps that an observation rather than an assumption.)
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

/// #s865: a box holding both of this family's engine lines printed rows that did not line up.
/// NEWEST is 12 and a mirrored chat carries the ENGINE's version, 21 characters on the owner's
/// own box, so every mirrored row pushed RECORDS, RATE and USUAL nine characters right of the
/// native row beside it. The overflow predates #s855; what #s855 changed is that both lines now
/// print, so the two shapes sit next to each other where only one used to.
///
/// The store is `two_engine_lines_with_no_drop_both_reach_a_person`'s, unchanged, because the
/// defect needs nothing synthetic: it is the real pair of rows.
#[test]
fn the_table_columns_line_up_for_a_box_with_two_engine_lines() {
    let root = scratch("columns-two-lines");
    qwork_session(
        &root.join("opencode-mirror").join("-work-mirror"),
        "0f0e0d0c-0000-4000-8000-000000000865",
        "1.18.18-beta-26111701",
        40,
        true,
    );
    qwork_session(
        &root.join("qwenwork").join("-work-native"),
        "0f0e0d0c-0000-4000-8000-000000000866",
        "1.1.71",
        25,
        false,
    );
    let (table, err, ok) = run(&root, &["--field-coverage", "--agent", "qwenwork"]);
    assert!(ok, "{err}");
    let mut lines = table.lines();
    let head = lines.next().unwrap_or_else(|| panic!("no header: {table}"));
    let (hs, he) = (starts(head), ends(head));
    let (mut mirrored, mut native) = (0, 0);
    for line in lines {
        let (s, e) = (starts(line), ends(line));
        assert!(s.len() >= 6, "not a row of the table: {line:?}");
        for col in [1usize, 2] {
            assert_eq!(
                s[col], hs[col],
                "left column {col} of {line:?} does not start where the header's does, so this \
                 row is out of line with its neighbours'\n{table}"
            );
        }
        assert_eq!(
            e[3], he[3],
            "the RECORDS column of {line:?} does not end where the header's does, so a cell \
             wider than its column pushed the right-aligned columns out\n{table}"
        );
        if line.starts_with("qwenwork/opencode") {
            mirrored += 1;
        } else if line.starts_with("qwenwork ") {
            native += 1;
        }
    }
    // The premise, so this cannot pass by printing nothing of the kind it is about.
    assert!(
        mirrored > 0 && native > 0,
        "both engine lines have to print for the rows to be out of line: {table}"
    );
    assert!(
        table.contains("1.18.18-beta-26111701"),
        "and the long version is what overflows NEWEST: {table}"
    );
}

/// The other half of #s865: the floors ARE the widths this table has always printed, so a box
/// whose cells all fit is byte-identical. It compares the whole header byte for byte, so it pins
/// ALL FOUR floors — 8 where no adapter names an engine line, 18 where one does, 12 for NEWEST
/// and 46 for FIELD, each of which fails this case when removed alone — because a widening that
/// crept in unasked would be just as wrong as the misalignment, and nothing else would catch it.
#[test]
fn a_table_whose_cells_fit_prints_the_width_it_always_did() {
    let head_of = |root: &Path, args: &[&str]| {
        let (out, err, ok) = run(root, args);
        assert!(ok, "{err}");
        out.lines().next().unwrap_or_default().to_string()
    };

    let plain = scratch("columns-fit-unnamed");
    session(&plain, "s1", "2.1.337", 4, true);
    assert_eq!(
        head_of(&plain, &["--field-coverage", "--agent", "claude"]),
        format!(
            "{:<8} {:<46} {:<12} {:>8} {:>7} {:>7}",
            "AGENT", "FIELD", "NEWEST", "RECORDS", "RATE", "USUAL"
        ),
        "a box whose adapters name no engine line keeps the 8"
    );

    let named = scratch("columns-fit-named");
    qwork_session(
        &named.join("opencode-mirror").join("-work-mirror"),
        "0f0e0d0c-0000-4000-8000-000000000867",
        "1.1.71",
        40,
        true,
    );
    assert_eq!(
        head_of(&named, &["--field-coverage", "--agent", "qwenwork"]),
        format!(
            "{:<18} {:<46} {:<12} {:>8} {:>7} {:>7}",
            "AGENT", "FIELD", "NEWEST", "RECORDS", "RATE", "USUAL"
        ),
        "and one that names a line keeps the 18, since qwenwork/opencode fits it"
    );
}

/// The other overflow, and the one that needs no engine line at all: where no adapter names a
/// line the AGENT column is 8, and `antigravity` is 11 with `qoderwork` at 9 behind it. So a box
/// running two agents of different name lengths printed rows out of line with each other, which
/// is #s865's other example. The task names `qoderwork` at 9; this builds `antigravity` at 11,
/// because QoderWork is declared but unmeasured here — neither box holds such a store — so a
/// qoderwork row is not a row any case can print. Reachable only since #s850 and #s851 of
/// 2026-12-05 gave these agents declared fields, though the 8-wide column dates from #363.
///
/// It also records what this change does NOT keep: such a box's table is not byte-identical, and
/// cannot be. Its column goes from 8 to 11, because 8 never fitted `antigravity` — the old output
/// was the misaligned one. Byte-identity holds exactly where every cell fits its floor, which
/// `a_table_whose_cells_fit_prints_the_width_it_always_did` is the pin for.
#[test]
fn the_table_columns_line_up_for_a_box_whose_agents_are_named_differently() {
    let root = scratch("columns-two-agents");
    session(&root, "s1", "2.1.337", 4, true);
    let logs = root
        .join("antigravity/brain")
        .join("1d2f3a4b-0000-4000-8000-000000000865")
        .join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(
        logs.join("transcript_full.jsonl"),
        concat!(
            r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-11-23T01:43:40Z","content":"hi"}"#,
            "\n",
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-11-23T01:43:41Z","model":"gemini-3.8-flash-medium","input_tokens":9689,"output_tokens":1,"cache_read_tokens":0}"#,
            "\n",
        ),
    )
    .unwrap();

    let (table, err, ok) = run(&root, &["--field-coverage"]);
    assert!(ok, "{err}");
    let mut lines = table.lines();
    let head = lines.next().unwrap_or_else(|| panic!("no header: {table}"));
    let (hs, he) = (starts(head), ends(head));
    let (mut long, mut short) = (0, 0);
    for line in lines {
        let (s, e) = (starts(line), ends(line));
        assert!(s.len() >= 6, "not a row of the table: {line:?}");
        for col in [1usize, 2] {
            assert_eq!(
                s[col], hs[col],
                "left column {col} of {line:?} does not start where the header's does, so this \
                 row is out of line with its neighbours'\n{table}"
            );
        }
        assert_eq!(
            e[3], he[3],
            "the RECORDS column of {line:?} does not end where the header's does\n{table}"
        );
        if line.starts_with("antigravity") {
            long += 1;
        } else if line.starts_with("claude") {
            short += 1;
        }
    }
    assert!(
        long > 0 && short > 0,
        "the premise is two agents whose names are not the same length: {table}"
    );
    assert_eq!(
        hs[1], 12,
        "and the column is as wide as `antigravity`, not the 8 it used to be: {table}"
    );
}
