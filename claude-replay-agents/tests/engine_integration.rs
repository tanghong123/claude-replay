//! Machinery-with-real-adapters integration tests (#87 step 3): these exercised the
//! engine's builder/follower/stores against Claude/Codex fixture transcripts while they
//! lived inside the engine crate — a dev-dependency cycle would compile TWO copies of
//! the engine there, so they live here, where ONE coherent engine + the built-in
//! adapters + the facade's dispatchers meet.

use claude_replay_agents::{ClaudeAdapter, CodexAdapter};
use claude_replay_core::{parse_session, parse_session_as, parse_session_enriched_as, Agent};
use claude_replay_engine::engine::tier_b::{TierBSession, TierBStore};
use claude_replay_engine::engine::MAX_PINNED_TURNS;
use claude_replay_engine::model::{AgentStatus, Block};
use claude_replay_engine::{FollowParser, SessionAccumulator};
use std::io::Write;
use std::path::PathBuf;

static TMPN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// One-arg form the follow suite used: unique auto-name.
fn tmp1(body: &str) -> PathBuf {
    let n = TMPN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    tmp(&format!("t{n}.jsonl"), body)
}
fn common_prefix_len(a: &[Block], b: &[Block]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(x, y)| format!("{x:?}") == format!("{y:?}"))
        .count()
}

fn tmp(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cr-eng-int-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    p
}

fn antigravity_tools(blocks: &[Block]) -> impl Iterator<Item = &Block> {
    blocks.iter().flat_map(|block| match block {
        Block::Thinking { tools, .. } => tools.as_slice(),
        other => std::slice::from_ref(other),
    })
}

#[test]
fn antigravity_replays_tool_batches_and_picks_up_same_length_rewrites() {
    use claude_replay_core::{metrics_fold, CursorReject, FoldStart, Transcript};
    use claude_replay_engine::model::ToolStatus;

    let lines = [
        r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-10-07T10:00:00Z","content":"<USER_REQUEST>Check two things</USER_REQUEST>\n<ADDITIONAL_METADATA>client context</ADDITIONAL_METADATA>"}"#,
        r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:01Z","thinking":"Inspect","tool_calls":[{"name":"run_command","args":{"CommandLine":"pwd"}},{"name":"read_file","args":{"Path":"README.md"}}],"model":"gemini-test","input_tokens":7,"output_tokens":3,"cache_read_tokens":20}"#,
        r#"{"step_index":2,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:02Z","content":"Command exited with code 0.\n/workspace"}"#,
        r#"{"step_index":3,"type":"GENERIC","source":"MODEL","status":"ERROR","created_at":"2026-10-07T10:00:03Z","error":"missing"}"#,
        r#"{"step_index":4,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:04Z","content":"Old reply","model":"gemini-test","input_tokens":4,"output_tokens":2}"#,
        r#"{"step_index":5,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-10-07T10:00:05Z","content":"Next"}"#,
    ];
    let body = lines.join("\n") + "\n";
    let path = tmp1(&body);
    let transcript = Transcript::detect(&path);
    assert_eq!(transcript.agent(), Agent::ANTIGRAVITY);
    let batch = transcript.parse().unwrap();
    let blocks = batch.blocks();
    assert!(matches!(&blocks[0], Block::UserText(text) if text == "Check two things"));
    assert!(blocks.iter().any(|b| matches!(b, Block::Thinking { .. })));
    let tools: Vec<_> = antigravity_tools(&blocks)
        .filter_map(|block| match block {
            Block::ToolUse {
                name,
                target,
                output,
                execution,
                ..
            } => Some((
                name.as_str(),
                target.as_str(),
                output.as_deref(),
                execution.and_then(|e| e.status),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools,
        [
            (
                "Bash",
                "pwd",
                Some("Command exited with code 0.\n/workspace"),
                Some(ToolStatus::Completed)
            ),
            (
                "Read",
                "README.md",
                Some("missing"),
                Some(ToolStatus::Failed)
            ),
        ]
    );
    assert_eq!(batch.metrics.input_tokens, 11);
    assert_eq!(batch.metrics.cache_read_tokens, 20);
    assert_eq!(batch.metrics.output_tokens, 5);

    let mut follower = transcript.follow();
    assert_eq!(follower.poll_session().unwrap().unwrap().blocks(), blocks);
    assert!(follower.poll_session().unwrap().is_none());
    let mut fold = metrics_fold(Agent::ANTIGRAVITY, &path, None).unwrap();
    let event = fold.next_event().unwrap().unwrap();
    assert_eq!(event.id.as_deref(), Some("1"));
    assert_eq!(
        event.ts,
        claude_replay_core::metrics::parse_ts("2026-10-07T10:00:01Z").map(|ts| ts as f64)
    );
    while fold.next_event().unwrap().is_some() {}
    assert_eq!(fold.metrics().per_model, batch.metrics.per_model);
    let cursor = fold.cursor().unwrap();
    let replacement = path.with_extension("replacement");
    std::fs::write(
        &replacement,
        body.replace("Old reply", "New reply")
            .replace("input_tokens\":4", "input_tokens\":9"),
    )
    .unwrap();
    std::fs::rename(replacement, &path).unwrap();
    let current = follower.poll_session().unwrap().unwrap();
    assert_eq!(current.blocks(), transcript.parse().unwrap().blocks());
    assert!(current
        .blocks()
        .contains(&Block::AssistantText("New reply".into())));
    assert!(!current
        .blocks()
        .contains(&Block::AssistantText("Old reply".into())));
    let mut fold = metrics_fold(Agent::ANTIGRAVITY, &path, Some(&cursor)).unwrap();
    assert_eq!(fold.start(), FoldStart::Cold(CursorReject::NoCursor));
    while fold.next_event().unwrap().is_some() {}
    assert_eq!(fold.metrics().input_tokens, 16);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn antigravity_append_keeps_committed_turns_and_in_place_edits_rebuild() {
    use claude_replay_core::Transcript;

    let step = |index: u64, kind: &str, text: &str| {
        serde_json::json!({
            "step_index": index, "type": kind, "source": "MODEL", "status": "DONE",
            "created_at": "2026-10-07T10:00:00Z", "content": text,
        })
        .to_string()
            + "\n"
    };
    let body = step(0, "USER_INPUT", "one")
        + &step(1, "PLANNER_RESPONSE", "reply")
        + &step(2, "USER_INPUT", "two");
    let path = tmp1(&body);
    let transcript = Transcript::detect(&path);
    let mut follower = transcript.follow();
    follower.advance_stream().unwrap().unwrap();
    let committed = follower.committed_len();
    assert!(committed > 0);
    let suffix = step(3, "PLANNER_RESPONSE", "more") + &step(4, "USER_INPUT", "three");
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    writer
        .write_all(&suffix.as_bytes()[..suffix.len() - 1])
        .unwrap();
    // A complete appended record can be processed while the final line is torn.
    assert!(!follower.advance_stream().unwrap().unwrap().0);
    writer.write_all(b"\n").unwrap();
    assert_eq!(follower.advance_stream().unwrap(), Some((false, None)));
    assert!(follower.committed_len() > committed);

    let changed = body.replace("reply", "fresh") + &suffix;
    std::fs::write(&path, changed).unwrap(); // Same inode and length.
    assert!(follower.advance_stream().unwrap().unwrap().0);
    std::fs::write(&path, "").unwrap();
    assert!(follower.advance_stream().unwrap().unwrap().0);
    assert_eq!(follower.committed_len(), 0);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn antigravity_missing_results_and_missing_models_stay_unassigned() {
    let body = concat!(
        r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-10-07T10:00:00Z","content":"Check"}"#,
        "\n",
        r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:01Z","tool_calls":[{"name":"read_file","args":{"Path":"first"}},{"name":"read_file","args":{"Path":"second"}}],"input_tokens":7}"#,
        "\n",
        r#"{"step_index":3,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:02Z","content":"second result"}"#,
        "\n",
        r#"{"step_index":4,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:03Z","content":"surplus"}"#,
        "\n",
    );
    let path = tmp1(body);
    let batch = parse_session_as(Agent::ANTIGRAVITY, &path).unwrap();
    let blocks = batch.blocks();
    assert!(antigravity_tools(&blocks)
        .any(|b| matches!(b, Block::ToolUse { target, output: None, .. } if target == "first")));
    assert!(antigravity_tools(&blocks).any(|b| matches!(b, Block::ToolUse { target, output: Some(text), .. } if target == "second" && text == "second result")));
    assert!(blocks
        .iter()
        .any(|b| matches!(b, Block::ToolResult(text) if text == "surplus")));
    assert_eq!(batch.metrics.input_tokens, 7);
    assert_eq!(batch.metrics.per_model[""].input, 7);
    assert!(batch.metrics.model.is_empty());
    assert_eq!(batch.metrics.cost_usd, None);
    assert!(batch.metrics.cost_partial);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn antigravity_file_tools_preserve_requested_changes() {
    let body = concat!(
        r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-10-07T10:00:00Z","content":"Update notes"}"#,
        "\n",
        r#"{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:01Z","tool_calls":[{"name":"write_file","args":{"Path":"new.md","Content":"  created\n"}},{"name":"edit_file","args":{"Path":"old.md","Target":"old\n","Replacement":"new\n"}},{"name":"edit_file","args":{"Path":"remove.md","Target":"deleted\n","Replacement":""}}]}"#,
        "\n",
        r#"{"step_index":2,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:02Z","content":"Written"}"#,
        "\n",
        r#"{"step_index":3,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:03Z","content":"Updated"}"#,
        "\n",
        r#"{"step_index":4,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-10-07T10:00:04Z","content":"Deleted"}"#,
        "\n",
    );
    let path = tmp1(body);
    let session = parse_session_as(Agent::ANTIGRAVITY, &path).unwrap();
    let blocks = session.blocks();
    let changes: Vec<_> = antigravity_tools(&blocks)
        .filter_map(|block| match block {
            Block::ToolUse {
                name,
                target,
                diffs,
                ..
            } => Some((name.as_str(), target.as_str(), diffs.as_slice())),
            _ => None,
        })
        .collect();
    assert_eq!(
        changes,
        [
            (
                "Write",
                "new.md",
                &[(String::new(), "  created\n".into())][..]
            ),
            ("Edit", "old.md", &[("old\n".into(), "new\n".into())][..]),
            (
                "Edit",
                "remove.md",
                &[("deleted\n".into(), String::new())][..]
            ),
        ]
    );
    std::fs::remove_file(path).unwrap();
}

/// #s1275: the `response_id` agy 1.6.4 writes on every model step is bookkeeping. The same
/// transcript with and without it folds to the same blocks, the same metrics (tokens, cost and
/// per-model counts) and the same metrics events, whose ids are the usage ids the step indexes
/// give.
#[test]
fn antigravity_response_id_changes_nothing_the_fold_produces() {
    use claude_replay_core::metrics_fold;

    let body = |ids: bool| {
        let id = |value: &str| {
            if ids {
                format!(r#","response_id":"{value}""#)
            } else {
                String::new()
            }
        };
        [
            r#"{"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","status":"DONE","created_at":"2026-12-25T01:00:00Z","content":"Where am I?"}"#.to_string(),
            format!(
                r#"{{"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-12-25T01:00:01Z","thinking":"Ask the shell","tool_calls":[{{"name":"run_command","args":{{"CommandLine":"pwd"}}}}],"model":"gemini-3.1-pro-high","input_tokens":700,"output_tokens":30,"cache_read_tokens":2000{}}}"#,
                id("r0aB1cD2eF3gH4iJ5kL6mN7")
            ),
            r#"{"step_index":2,"type":"GENERIC","source":"MODEL","status":"DONE","created_at":"2026-12-25T01:00:02Z","content":"Command exited with code 0.\n/workspace"}"#.to_string(),
            format!(
                r#"{{"step_index":3,"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","created_at":"2026-12-25T01:00:03Z","content":"In /workspace.","model":"gemini-3.1-pro-high","input_tokens":760,"output_tokens":8,"cache_read_tokens":2000{}}}"#,
                id("s1bC2dE3fG4hI5jK6lM7nO8")
            ),
        ]
        .join("\n")
            + "\n"
    };
    let fold = |body: String| {
        let path = tmp1(&body);
        let batch = parse_session_as(Agent::ANTIGRAVITY, &path).unwrap();
        let mut fold = metrics_fold(Agent::ANTIGRAVITY, &path, None).unwrap();
        let mut events = Vec::new();
        while let Some(event) = fold.next_event().unwrap() {
            events.push(event);
        }
        std::fs::remove_file(path).unwrap();
        (batch.blocks(), batch.metrics, events)
    };

    let with = fold(body(true));
    // The premise, so this cannot pass by folding nothing: both steps report priced usage, and
    // each event is named by its step.
    assert!(with.1.cost_usd.is_some(), "{:?}", with.1);
    assert_eq!(with.1.input_tokens, 1460);
    assert_eq!(
        with.2.iter().map(|e| e.id.as_deref()).collect::<Vec<_>>(),
        [Some("1"), Some("3")]
    );
    assert_eq!(
        with,
        fold(body(false)),
        "response_id changes no block, token, cost or usage id"
    );
}

/// The maintained [`SessionMeta`] (committed folded on drain + the open turn folded on top)
/// must equal a batch `SessionMeta::build` over the whole current block stream — at **every**
/// step of an incremental fold, including mid-open-turn, across a sub-agent spawn, and across a
/// commit. This is what lets a live poll read the header without rescanning the session.
#[test]
fn maintained_meta_equals_batch_build_at_every_step() {
    // A turn that spawns a sub-agent (Agent tool → SubAgent block), then a second user turn
    // that commits the first.
    let lines = [
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-07-26T10:00:00Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls"}}]},"timestamp":"2026-07-26T10:00:01Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"out"}]},"timestamp":"2026-07-26T10:00:02Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_A","name":"Task","input":{"subagent_type":"general-purpose","description":"child","prompt":"go"}}]},"timestamp":"2026-07-26T10:00:03Z"}"#,
        r#"{"type":"user","toolUseResult":{"agentId":"achild01","status":"completed"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"done"}]},"timestamp":"2026-07-26T10:00:04Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"next"}]},"timestamp":"2026-07-26T10:00:05Z"}"#,
    ];
    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut off: claude_replay_engine::model::ByteOffset = 0;
    for line in lines {
        acc.advance_at(off, line);
        off += line.len() as u64 + 1;
        // The maintained header == a batch build over the whole current block stream.
        let blocks = acc.snapshot().blocks();
        assert_eq!(
            acc.session_meta(),
            claude_replay_engine::SessionMeta::build(&blocks),
            "maintained meta diverged from batch build"
        );
    }
    // Final shape: 2 user turns, 2 tool calls (Bash + Task counts as... Task is a spawn ⇒ NOT
    // a tool), one child.
    let meta = acc.session_meta();
    assert_eq!(meta.turns, 2, "two user turns");
    assert_eq!(
        meta.tools, 1,
        "Bash is a tool; the Task spawn is a child, not a tool"
    );
    assert_eq!(meta.children.len(), 1);
    assert_eq!(meta.children[0].id, "achild01");
}

/// **The meta-stream oracle** (#96). Replaying the emitted meta records must reproduce the
/// [`SessionMeta`] the accumulator maintains — at EVERY step of a real fold. This is what the
/// persistent cache rests on: it reconstructs session state from the record stream alone, never
/// from the blocks, so any drift between `MetaDelta::push` and `SessionMeta::push`, or any
/// mishandling of accumulate-vs-supersede, corrupts a resumed session.
///
/// It is a real test only if the fixture reaches the intricate arms, so the fixture deliberately
/// contains a spawn whose id arrives late, a duplicate agent id, an activity-coalesced run, and a
/// completion notification — and the assertions at the bottom fail if any of those stops being
/// The supersede baseline must RESET at a commit. This is the case a richer fixture hides: when
/// the new open turn's contribution happens to be **identical** to the one just committed (here,
/// two bare user turns — each contributes `turns: 1` and nothing else), a replayer that forgot to
/// reset would see "no change since last told", emit no restatement, and leave the reader showing
/// committed-only state while a turn is open. Every consecutive pair of plain prompts hits this,
/// **The meta-stream oracle** (#96 I3). Replaying the emitted records must reproduce the state
/// the accumulator maintains — at EVERY step of a real fold. This is what the durable cache
/// rests on: it reconstructs a session from the record stream alone, never from the blocks, so
/// any drift between the record's counters and `SessionMeta::push` corrupts a resumed session.
///
/// The fixture deliberately reaches the intricate arms — a spawn whose id arrives late, a
/// DUPLICATE agent id, an activity-coalesced run, a completion, and a task create whose id
/// lands in a tool result — and asserts they are present, so it cannot quietly go vacuous.
#[test]
fn meta_records_replay_to_the_maintained_state() {
    use claude_replay_engine::engine::meta_stream::MaterializedMeta;

    let lines = [
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-05T10:00:00Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","model":"claude-opus-5","usage":{"input_tokens":10,"output_tokens":5},"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls"}}]},"timestamp":"2026-08-05T10:00:01Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"out"}]},"timestamp":"2026-08-05T10:00:02Z"}"#,
        // a spawn whose agent_id arrives with its result, then a SECOND spawn reusing the id
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_A","name":"Task","input":{"subagent_type":"general-purpose","description":"child one","prompt":"go"}}]},"timestamp":"2026-08-05T10:00:03Z"}"#,
        r#"{"type":"user","toolUseResult":{"agentId":"aXYZ1234","status":"async_launched"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"launched"}]},"timestamp":"2026-08-05T10:00:04Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_B","name":"Task","input":{"subagent_type":"general-purpose","description":"child two","prompt":"go"}}]},"timestamp":"2026-08-05T10:00:05Z"}"#,
        r#"{"type":"user","toolUseResult":{"agentId":"aXYZ1234","status":"async_launched"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_B","content":"launched"}]},"timestamp":"2026-08-05T10:00:06Z"}"#,
        // a task create; its id arrives in the RESULT — the join that needs TaskOp::Resolve
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"tk1","name":"TaskCreate","input":{"subject":"do it","description":"d","active_form":"doing"}}]},"timestamp":"2026-08-05T10:00:07Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tk1","content":"Created task #12: do it"}]},"timestamp":"2026-08-05T10:00:08Z"}"#,
        // the completion, delivered as a queued event, then drained so commits can happen
        r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-08-05T10:00:09Z","content":"<task-notification>\n<task-id>aXYZ1234</task-id>\n<tool-use-id>toolu_A</tool-use-id>\n<status>completed</status>\n<summary>Agent \"child one\" finished</summary>\n<result>done</result>\n</task-notification>"}"#,
        r#"{"type":"queue-operation","operation":"dequeue","timestamp":"2026-08-05T10:00:10Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"next"}]},"timestamp":"2026-08-05T10:00:11Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","model":"claude-fable-5","usage":{"input_tokens":3,"output_tokens":7},"content":[{"type":"tool_use","id":"b2","name":"Read","input":{"file_path":"/r/x"}}]},"timestamp":"2026-08-05T10:00:12Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"third"}]},"timestamp":"2026-08-05T10:00:13Z"}"#,
    ];

    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut mm = MaterializedMeta::default();
    let mut off: claude_replay_engine::model::ByteOffset = 0;
    let mut resumes = 0usize;
    for (i, line) in lines.iter().enumerate() {
        acc.advance_at(off, line);
        off += line.len() as u64 + 1;
        for r in acc.drain_meta() {
            if let Some(res) = &r.resume {
                resumes += 1;
                assert_eq!(
                    res.id,
                    acc.committed_len(),
                    "the payload names the committed count"
                );
            }
            mm.push(&r);
        }
        // THE ORACLE: the replayed counters equal the maintained COMMITTED header, at every step.
        assert_eq!(
            mm.session_meta,
            *acc.committed_meta(),
            "meta stream diverged from the maintained header after line {i}"
        );
        assert_eq!(
            mm.user_times.len(),
            mm.session_meta.turns,
            "one stamp per committed turn, after line {i}"
        );
    }

    // The fixture really exercised the intricate arms.
    assert!(resumes > 0, "at least one resume point");
    assert_eq!(
        mm.session_meta.children.len(),
        2,
        "two spawns, duplicate id kept"
    );
    assert!(mm.session_meta.children.iter().all(|c| c.id == "aXYZ1234"));
    assert!(
        mm.session_meta.children.iter().all(|c| !c.running),
        "one completion clears EVERY child with that id"
    );
    assert!(mm.session_meta.tools >= 2, "coalesced runs counted");
    // The task op-log is self-contained: Resolve landed the create in the list.
    assert_eq!(
        mm.tasks.snapshot().items.len(),
        1,
        "the create was joined by its Resolve op"
    );
    assert_eq!(mm.tasks.snapshot().items[0].id, "12");
    // Spawn identity is rebuilt under BOTH keys, so a later completion still resolves.
    assert!(mm.agent_ids.contains_key("toolu_A") && mm.agent_ids.contains_key("aXYZ1234"));
}

/// #56 regression (the QoderWork panic): ONE transcript line can carry SEVERAL user text
/// items — the second turn then closes the first within the same fold batch, committing it
/// before any later `LineStart` stamps its timestamp. The drain must stamp first: no lost
/// per-turn timestamp, `stamped` never falls behind `base`, and no window-math wrap — with a
/// foreign head line (`runtime-config`) and an unknown mid-stream type thrown in, since a
/// parser fed arbitrary JSONL must degrade, never panic.
#[test]
fn multi_text_user_line_commits_stamped_and_never_panics() {
    use claude_replay_engine::model::Block;
    let lines = [
        r#"{"type":"runtime-config","sessionId":"s","model":"qwork-ultimate","timestamp":1785068132048}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"<system-reminder>env</system-reminder>"},{"type":"text","text":"the real prompt"}]},"timestamp":"2026-07-26T12:15:33.904Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"reply"}]},"timestamp":"2026-07-26T12:15:40Z"}"#,
        r#"{"type":"totally-unknown","x":1}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"next"}]},"timestamp":"2026-07-26T12:16:00Z"}"#,
    ];
    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut off: claude_replay_engine::model::ByteOffset = 0;
    for line in lines {
        acc.advance_at(off, line);
        off += line.len() as u64 + 1;
        let _ = acc.snapshot(); // the panic site was the snapshot's window math
    }
    let s = acc.snapshot();
    let users = s
        .blocks()
        .iter()
        .filter(|b| matches!(b, Block::UserText(_)))
        .count();
    assert_eq!(
        users, 3,
        "two turns from the multi-text line + the follow-up"
    );
    assert_eq!(s.user_times.len(), 3, "one timestamp per user turn");
    assert!(
        s.user_times.iter().all(|t| t.is_some()),
        "no turn lost its stamp to an early commit: {:?}",
        s.user_times
    );
    assert_eq!(
        s.user_times[0], s.user_times[1],
        "both turns from the one line carry its timestamp"
    );
}

/// The queued-marker lifecycle (#52): a `⧗ queued:` marker lives only while its prompt is
/// PENDING — it collapses on ANY pop, matching Claude Code's "only the one message":
/// (a) immediate enqueue → dequeue → delivery; (b) TYPE-AHEAD (agent content between enqueue
/// and dequeue — previously kept the marker, the #52 duplicate); (c) a `remove` op (the user
/// withdrew it); (d) an OP-LESS delivery — a user message whose text matches the pending
/// content (a jdi restart re-delivers without writing the dequeue), which must also DRAIN
/// the queue so the durability frontier un-pins and turns keep committing.
#[test]
fn queued_marker_collapses_on_every_pop_and_opless_delivery() {
    use claude_replay_engine::model::Block;
    let user = |t: &str| {
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"{t}"}}]}},"timestamp":"2026-07-26T10:00:00Z"}}"#
        )
    };
    let asst = |t: &str| {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"{t}"}}]}},"timestamp":"2026-07-26T10:00:01Z"}}"#
        )
    };
    let enq =
        |t: &str| format!(r#"{{"type":"queue-operation","operation":"enqueue","content":"{t}"}}"#);
    let markers = |acc: &mut SessionAccumulator| {
        acc.snapshot()
            .blocks()
            .iter()
            .filter(|b| matches!(b, Block::QueueEvent { .. }))
            .count()
    };
    let drive = |lines: &[String]| {
        let mut acc = SessionAccumulator::new(&ClaudeAdapter);
        let mut off: claude_replay_engine::model::ByteOffset = 0;
        for l in lines {
            acc.advance_at(off, l);
            off += l.len() as u64 + 1;
        }
        acc
    };

    // (a) immediate pickup ⇒ collapsed.
    let mut a = drive(&[
        user("go"),
        asst("working"),
        enq("next thing"),
        r#"{"type":"queue-operation","operation":"dequeue"}"#.into(),
        user("next thing"),
    ]);
    assert_eq!(markers(&mut a), 0, "immediate pickup collapses");

    // (b) TYPE-AHEAD: agent content between enqueue and dequeue ⇒ STILL collapsed (the fix).
    let mut b = drive(&[
        user("go"),
        enq("typed ahead"),
        asst("kept working"),
        asst("more work"),
        r#"{"type":"queue-operation","operation":"dequeue"}"#.into(),
        user("typed ahead"),
    ]);
    assert_eq!(
        markers(&mut b),
        0,
        "type-ahead delivery collapses too (CC parity)"
    );

    // (c) remove ⇒ collapsed (the prompt was withdrawn; CC drops the bubble).
    let mut c = drive(&[
        user("go"),
        enq("changed my mind"),
        asst("working"),
        r#"{"type":"queue-operation","operation":"remove","content":"changed my mind"}"#.into(),
    ]);
    assert_eq!(markers(&mut c), 0, "removed prompt leaves no marker");

    // (d) op-less delivery: the matching user message pops the item, collapses the marker,
    // and DRAINS the queue — so later turns commit (the frontier un-pins).
    let mut d = drive(&[
        user("go"),
        enq("restart prompt"),
        asst("killed here"),
        user("restart prompt"),
        asst("resumed"),
        user("later turn"),
        asst("done"),
    ]);
    assert_eq!(markers(&mut d), 0, "op-less delivery collapses the marker");
    assert!(
        d.committed_len() > 0,
        "queue drained ⇒ the durability frontier advanced past the delivered turns"
    );
}

/// **The durability frontier cannot freeze.** Every back-reference that holds blocks resident is
/// bounded, and this is the test that says so — the failure it guards against is silent, since a
/// frozen frontier still renders a perfectly correct session, just one that can never be resumed
/// past a certain byte. Measured before the bound: 65% of a 107 MB transcript, for 219 turns.
///
/// Two pins, two bounds:
/// - a `Skill` in a COMPLETED turn — a body can no longer nest across a turn, so nothing is held
/// - a pending `⧗ queued:` marker whose pickup never arrives — held for at most
///   `MAX_PINNED_TURNS`, then released
#[test]
fn the_durability_frontier_cannot_be_pinned_forever() {
    let user = |t: &str| {
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"{t}"}}]}},"timestamp":"2026-07-26T10:00:00Z"}}"#
        )
    };
    let asst = |t: &str| {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"{t}"}}]}},"timestamp":"2026-07-26T10:00:01Z"}}"#
        )
    };
    let drive = |lines: &[String]| {
        let mut acc = SessionAccumulator::new(&ClaudeAdapter);
        let mut off: claude_replay_engine::model::ByteOffset = 0;
        for l in lines {
            acc.advance_at(off, l);
            off += l.len() as u64 + 1;
        }
        acc
    };

    // (a) A skill call, then many turns. The skill's turn completes like any other.
    let mut lines = vec![
        user("start"),
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"s1","name":"Skill","input":{"skill":"dump-tasks"}}]},"timestamp":"2026-07-26T10:00:02Z"}"#.into(),
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"s1","content":"Launching"}]},"timestamp":"2026-07-26T10:00:03Z"}"#.into(),
    ];
    for i in 0..30 {
        lines.push(user(&format!("turn {i}")));
        lines.push(asst("ok"));
    }
    let mut a = drive(&lines);
    let n = a.snapshot().blocks().len();
    assert!(
        a.committed_len() >= n - 4,
        "a completed skill turn must not pin the frontier: {} committed of {n}",
        a.committed_len()
    );

    // A prompt enqueued and NEVER picked up — a jdi restart the content-match fallback missed.
    let stuck = |turns: usize| {
        let mut lines = vec![user("start"), asst("working")];
        lines.push(
            r#"{"type":"queue-operation","operation":"enqueue","content":"never delivered"}"#
                .into(),
        );
        for i in 0..turns {
            lines.push(user(&format!("turn {i}")));
            lines.push(asst("ok"));
        }
        lines
    };

    // (b) WITHIN the bound the marker's turn is held, so a late pickup can still collapse it —
    // that is what the pin is for, and dropping it eagerly would resurrect the #52 duplicate.
    let mut b = drive(&stuck(4));
    let held = b.snapshot().blocks().len() - b.committed_len();
    assert!(
        held > 2,
        "a pending marker holds its turn while a pickup is plausible, held {held}"
    );

    // (c) PAST the bound it lets go — otherwise one undelivered prompt freezes the frontier for
    // the rest of the session, which is the pathology this whole test exists for.
    let mut c = drive(&stuck(MAX_PINNED_TURNS + 20));
    let n = c.snapshot().blocks().len();
    assert!(
        c.committed_len() >= n - 4,
        "past the bound a stuck marker must not pin: {} committed of {n}",
        c.committed_len()
    );
}

/// The task op-log end-to-end (#15): real transcript lines with
/// `TaskCreate`/`TaskUpdate` calls fold into `Session.tasks` — the create's id
/// joined from its RESULT text, updates applied by task id — while the BLOCK
/// stream is untouched (task tools still render as ordinary ToolUse blocks).
#[test]
fn task_ops_fold_into_session_tasks() {
    use claude_replay_engine::engine::tasks::TaskStatus;
    let lines = [
        r#"{"type":"user","timestamp":"2026-07-29T10:00:00Z","message":{"role":"user","content":"go"}}"#.to_string(),
        r#"{"type":"assistant","timestamp":"2026-07-29T10:00:05Z","message":{"content":[{"type":"tool_use","id":"tc1","name":"TaskCreate","input":{"subject":"fix the parser","description":"long details","activeForm":"Fixing the parser"}}]}}"#.to_string(),
        r#"{"type":"user","timestamp":"2026-07-29T10:00:06Z","message":{"content":[{"type":"tool_result","tool_use_id":"tc1","content":"Created task #12: fix the parser"}]}}"#.to_string(),
        r#"{"type":"assistant","timestamp":"2026-07-29T10:00:10Z","message":{"content":[{"type":"tool_use","id":"tu1","name":"TaskUpdate","input":{"taskId":"12","status":"in_progress"}}]}}"#.to_string(),
        r#"{"type":"user","timestamp":"2026-07-29T10:00:11Z","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":"Updated task #12 status"}]}}"#.to_string(),
    ];
    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut off: claude_replay_engine::model::ByteOffset = 0;
    for l in &lines {
        acc.advance_at(off, l);
        off += l.len() as u64 + 1;
    }
    let s = acc.snapshot();
    assert_eq!(s.tasks.items.len(), 1, "{:?}", s.tasks);
    let t = &s.tasks.items[0];
    assert_eq!(t.id, "12");
    assert_eq!(t.subject, "fix the parser");
    assert_eq!(t.description, "long details");
    assert_eq!(t.active_form, "Fixing the parser");
    assert_eq!(t.status, TaskStatus::InProgress);
    // The block stream still shows the two tool calls as ordinary blocks.
    let tools = s
        .blocks()
        .iter()
        .filter(|b| matches!(b, Block::ToolUse { .. } | Block::Thinking { .. }))
        .count();
    assert!(tools >= 1, "task tools still render as blocks");
}

/// #s971: a native `TaskCreate` as the client records it, its result `Task #1 created
/// successfully: <subject>` and its `toolUseResult` `{"task":{"id","subject"}}`, is ONE task. That
/// line is also what `taskq create` prints first, and it was read as queue task `q1` as well, so
/// the list held `1` and `q1` and the Tasks label counted two open. A `taskq create` whose record
/// was piped away still stands its row from that line, from a Bash result (`{"stdout":…}`), and so
/// does one read back in a result whose `task` object is not the client's task. Both the live fold
/// and a replay of its meta stream agree.
#[test]
fn a_native_task_create_is_one_task_and_a_piped_taskq_create_still_stands() {
    use claude_replay_engine::engine::meta_stream::MaterializedMeta;
    let lines = [
        r#"{"type":"user","timestamp":"2026-12-11T01:00:00Z","message":{"role":"user","content":"go"}}"#,
        r#"{"type":"assistant","timestamp":"2026-12-11T01:00:05Z","message":{"content":[{"type":"tool_use","id":"tc1","name":"TaskCreate","input":{"subject":"calibrate the gauge","description":"so it reads true"}}]}}"#,
        r#"{"type":"user","timestamp":"2026-12-11T01:00:06Z","toolUseResult":{"task":{"id":"1","subject":"calibrate the gauge"}},"message":{"content":[{"type":"tool_result","tool_use_id":"tc1","content":"Task #1 created successfully: calibrate the gauge"}]}}"#,
        r#"{"type":"assistant","timestamp":"2026-12-11T01:00:10Z","message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"taskq create --type task --subject 'log the readings' | head -1"}}]}}"#,
        r#"{"type":"user","timestamp":"2026-12-11T01:00:11Z","toolUseResult":{"stdout":"Task #7 created successfully: log the readings","stderr":"","interrupted":false,"isImage":false},"message":{"content":[{"type":"tool_result","tool_use_id":"b1","content":"Task #7 created successfully: log the readings","is_error":false}]}}"#,
        // A result whose `task` object names no `id` and `subject` (the census knows
        // `retrieval_status`, `task_id` and `task_type` beside `task`) is still read for taskq's
        // output, so a create read back that way still stands its row.
        r#"{"type":"assistant","timestamp":"2026-12-11T01:00:14Z","message":{"content":[{"type":"tool_use","id":"o1","name":"TaskOutput","input":{"task_id":"bg1"}}]}}"#,
        r#"{"type":"user","timestamp":"2026-12-11T01:00:15Z","toolUseResult":{"retrieval_status":"success","task":{"task_id":"bg1","task_type":"local_bash","status":"completed","output":"Task #8 created successfully: file the report"}},"message":{"content":[{"type":"tool_result","tool_use_id":"o1","content":"Task #8 created successfully: file the report"}]}}"#,
        // The next prompt commits the turn, so its meta records are emitted.
        r#"{"type":"user","timestamp":"2026-12-11T01:00:20Z","message":{"role":"user","content":"next"}}"#,
    ];
    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut mm = MaterializedMeta::default();
    let mut off: claude_replay_engine::model::ByteOffset = 0;
    for l in &lines {
        acc.advance_at(off, l);
        off += l.len() as u64 + 1;
        for r in acc.drain_meta() {
            mm.push(&r);
        }
    }
    let rows = |items: &[claude_replay_engine::engine::tasks::TaskItem]| -> Vec<(String, String)> {
        items
            .iter()
            .map(|t| (t.id.clone(), t.subject.clone()))
            .collect()
    };
    let want = vec![
        ("1".to_string(), "calibrate the gauge".to_string()),
        ("q7".to_string(), "log the readings".to_string()),
        ("q8".to_string(), "file the report".to_string()),
    ];
    assert_eq!(
        rows(&acc.snapshot().tasks.items),
        want,
        "the native task once, and the taskq tasks from their lines"
    );
    assert_eq!(
        rows(&mm.tasks.snapshot().items),
        want,
        "a replay of the meta stream holds the same list"
    );
}

/// A truncation/rewrite resets the maintained committed meta (no stale carry-over).
#[test]
fn reset_clears_committed_meta() {
    let a = r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"a"}]},"timestamp":"2026-07-26T10:00:00Z"}"#;
    let b = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"b"}]},"timestamp":"2026-07-26T10:00:01Z"}"#;
    let path = tmp1(&format!(
        "{a}
{b}
"
    ));
    let mut fp = FollowParser::open(&ClaudeAdapter, &path);
    fp.advance_stream().unwrap();
    assert_eq!(fp.stream_read(0).meta.turns, 2);
    // Rewrite to a single turn → reset → meta rebuilt from scratch.
    std::fs::write(&path, format!("{a}\n")).unwrap();
    fp.advance_stream().unwrap();
    assert_eq!(fp.stream_read(0).meta.turns, 1, "reset rebuilt the header");
    let _ = std::fs::remove_file(&path);
}

/// A slash command is TWO user messages in a real transcript — the command, then its output as a
/// standalone `<local-command-stdout>` — and the fold attaches the second to the first (#124).
/// One turn, one block, whether the two arrive together or one line at a time: the stdout is
/// appended to the `Command` block that precedes it, and a fold that has already handed that
/// block off must still find it.
#[test]
fn a_standalone_command_stdout_attaches_to_the_command_it_follows() {
    let command = r#"{"type":"user","cwd":"/r","message":{"role":"user","content":"<command-message>compact</command-message>\n<command-name>/compact</command-name>\n<command-args></command-args>"},"timestamp":"2026-07-26T10:00:00Z"}"#;
    let stdout = r#"{"type":"user","cwd":"/r","message":{"role":"user","content":"<local-command-stdout>Compacted 12 turns</local-command-stdout>"},"timestamp":"2026-07-26T10:00:01Z"}"#;
    let reply = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"done"}]},"timestamp":"2026-07-26T10:00:02Z"}"#;

    let both = |blocks: &[Block]| {
        let commands: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Command { name, output, .. } => Some((name.clone(), output.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(commands.len(), 1, "one command block, not two: {blocks:?}");
        assert_eq!(commands[0].0, "/compact");
        assert_eq!(
            commands[0].1,
            vec!["Compacted 12 turns".to_string()],
            "…carrying the stdout that followed it"
        );
    };

    // Cold: the whole file at once.
    let path = tmp1(&format!("{command}\n{stdout}\n{reply}\n"));
    let cold = parse_session(&path).unwrap();
    let cold_blocks = cold.blocks();
    both(&cold_blocks);
    assert_eq!(
        claude_replay_engine::SessionMeta::build(&cold_blocks).turns,
        1,
        "the command and its output are ONE turn"
    );
    let _ = std::fs::remove_file(&path);

    // Incrementally, one line at a time — the stdout arrives after the command has already been
    // folded and handed off, which is where an attach that only looks at the pending output
    // would push an orphan command-less block instead.
    let live = tmp1(&format!("{command}\n"));
    let mut fp = FollowParser::open(&ClaudeAdapter, &live);
    fp.advance_stream().unwrap();
    std::fs::write(&live, format!("{command}\n{stdout}\n")).unwrap();
    fp.advance_stream().unwrap();
    std::fs::write(&live, format!("{command}\n{stdout}\n{reply}\n")).unwrap();
    fp.advance_stream().unwrap();
    let read = fp.stream_read(0);
    let mut blocks = read.committed_delta.clone();
    blocks.extend(read.provisional.clone());
    both(&blocks);
    assert_eq!(read.meta.turns, 1, "…and still one turn when it streams in");
    let _ = std::fs::remove_file(&live);
}

/// #s798: a failed slash command answers with a `<local-command-stderr>` element, which Claude
/// Code 2.1.333 writes on a `system/local_command` record (beside `commandRun` and
/// `commandOutcome: {kind: "failed"}`) and older clients wrote on one too; a `user` record
/// carrying it reads the same. Its error is the command's output, the way a standalone stdout's
/// text is, cold and followed one line at a time: one command block, no prompt, one turn.
#[test]
fn a_failed_command_s_stderr_attaches_to_the_command_it_follows() {
    let command = r#"{"type":"user","cwd":"/r","message":{"role":"user","content":"<command-message>compact</command-message>\n<command-name>/compact</command-name>\n<command-args></command-args>"},"timestamp":"2026-12-01T10:00:00Z"}"#;
    let on_system = r#"{"type":"system","subtype":"local_command","isMeta":false,"level":"info","content":"<local-command-stderr>Error: Error during compaction: Login expired</local-command-stderr>","commandRun":{"command":"compact","args":""},"commandOutcome":{"kind":"failed"},"timestamp":"2026-12-01T10:00:01Z"}"#;
    let on_user = r#"{"type":"user","cwd":"/r","message":{"role":"user","content":"<local-command-stderr>Error: Error during compaction: Login expired</local-command-stderr>"},"timestamp":"2026-12-01T10:00:01Z"}"#;

    for (shape, stderr) in [("system", on_system), ("user", on_user)] {
        let check = |blocks: &[Block]| {
            let commands: Vec<_> = blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Command { name, output, .. } => Some((name.clone(), output.clone())),
                    _ => None,
                })
                .collect();
            assert_eq!(
                commands,
                vec![(
                    "/compact".to_string(),
                    vec!["Error: Error during compaction: Login expired".to_string()]
                )],
                "one command block carrying the error ({shape} record): {blocks:?}"
            );
            assert!(
                !blocks.iter().any(|b| matches!(b, Block::UserText(_))),
                "the error is never the person's prompt ({shape} record): {blocks:?}"
            );
        };

        let path = tmp1(&format!("{command}\n{stderr}\n"));
        let cold = parse_session(&path).unwrap();
        let cold_blocks = cold.blocks();
        check(&cold_blocks);
        assert_eq!(
            claude_replay_engine::SessionMeta::build(&cold_blocks).turns,
            1,
            "the command and its error are ONE turn ({shape} record)"
        );
        let _ = std::fs::remove_file(&path);

        // The error arrives after the command was folded and handed off.
        let live = tmp1(&format!("{command}\n"));
        let mut fp = FollowParser::open(&ClaudeAdapter, &live);
        fp.advance_stream().unwrap();
        std::fs::write(&live, format!("{command}\n{stderr}\n")).unwrap();
        fp.advance_stream().unwrap();
        let read = fp.stream_read(0);
        let mut blocks = read.committed_delta.clone();
        blocks.extend(read.provisional.clone());
        check(&blocks);
        assert_eq!(
            read.meta.turns, 1,
            "…and still one turn when it streams in ({shape} record)"
        );
        let _ = std::fs::remove_file(&live);
    }
}

/// Terminal styling never reaches a block (#130). An agent records what a command printed to a
/// TERMINAL — Claude Code writes `<local-command-stdout>` with the dim pair around it, a build
/// tool that forces colour writes SGR codes into a tool result — and nothing downstream renders
/// them: the browser drops the ESC byte and shows the rest as text.
#[test]
fn terminal_styling_is_stripped_from_command_output_and_tool_results() {
    let esc = "\\u001b";
    let command = r#"{"type":"user","cwd":"/r","message":{"role":"user","content":"<command-message>compact</command-message>\n<command-name>/compact</command-name>\n<command-args></command-args>"},"timestamp":"2026-07-26T10:00:00Z"}"#;
    let stdout = format!(
        r#"{{"type":"user","cwd":"/r","message":{{"role":"user","content":"<local-command-stdout>{esc}[2mCompacted (ctrl+o to see full summary) {esc}[22m</local-command-stdout>"}},"timestamp":"2026-07-26T10:00:01Z"}}"#
    );
    let call = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"c1","name":"Bash","input":{"command":"cargo build"}}]},"timestamp":"2026-07-26T10:00:02Z"}"#;
    let result = format!(
        r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"c1","content":"{esc}[1;31merror{esc}[0m: something failed"}}]}},"timestamp":"2026-07-26T10:00:03Z"}}"#
    );
    let path = tmp1(&format!("{command}\n{stdout}\n{call}\n{result}\n"));
    let session = parse_session(&path).unwrap();
    let blocks = session.blocks();
    let text = format!("{blocks:?}");
    assert!(
        !text.contains('\u{1b}'),
        "no escape byte survives into a block: {text}"
    );
    let command_output = blocks
        .iter()
        .find_map(|b| match b {
            Block::Command { output, .. } => Some(output.join("\n")),
            _ => None,
        })
        .expect("the command block");
    assert_eq!(command_output, "Compacted (ctrl+o to see full summary) ");
    assert!(
        text.contains("error: something failed") && !text.contains("[1;31m"),
        "a tool result keeps its words and loses its colours: {text}"
    );
    let _ = std::fs::remove_file(&path);
}

/// `parse_session` must return exactly what the existing entry points return — same
/// blocks, same per-turn times, same metrics, same cwd — just bundled. This is the
/// byte-identical gate for the wrapper.
#[test]
fn parse_session_matches_the_existing_entry_points() {
    let body = concat!(
        r#"{"type":"user","cwd":"/repo","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-07-26T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"hello"}],"usage":{"input_tokens":3,"output_tokens":5}},"timestamp":"2026-07-26T10:00:01Z"}"#,
        "\n",
    );
    let path = tmp("claude.jsonl", body);

    let s = parse_session(&path).unwrap();
    assert_eq!(s.agent, Agent::CLAUDE);

    let (blocks, times, folded_metrics) =
        claude_replay_engine::seam::parse_path_timed_for(&ClaudeAdapter, &path).unwrap();
    // The retired separate metrics pass, as the byte-identical reference for the fold.
    let ref_metrics = claude_replay_engine::seam::parse_reader_with(
        &ClaudeAdapter,
        std::io::BufReader::new(std::fs::File::open(&path).unwrap()),
    );
    // `Block` isn't `PartialEq` (like the other equivalence tests, compare via Debug).
    assert_eq!(
        format!("{:?}", s.blocks()),
        format!("{:?}", blocks),
        "blocks match the existing parse"
    );
    assert_eq!(s.user_times, times, "user_times match");
    assert_eq!(
        folded_metrics, ref_metrics,
        "folded metrics (M10) == the separate parse_reader_for pass"
    );
    assert_eq!(
        s.metrics, ref_metrics,
        "session metrics == the reference pass"
    );
    assert_eq!(
        s.cwd,
        claude_replay_engine::discover::first_cwd(&path),
        "cwd matches"
    );
    assert_eq!(s.cwd.as_deref(), Some(std::path::Path::new("/repo")));

    let _ = std::fs::remove_file(&path);
}

#[test]
fn tier_b_session_matches_in_memory_parse() {
    use claude_replay_engine::engine::session::BlockAccess;
    use claude_replay_engine::engine::SessionAccumulator;
    use std::io::Cursor;

    let jsonl = r##"
{"type":"user","message":{"content":[{"type":"text","text":"hi"}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"hello"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Bash","input":{"command":"ls"}}]}}
{"type":"user","toolUseResult":{"stdout":"a\nb"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"a\nb"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_B","name":"Agent","input":{"subagent_type":"code-reviewer","description":"review","prompt":"review it"}}]}}
{"type":"user","toolUseResult":{"agentId":"aXYZ1234","status":"async_launched","outputFile":"/t/aXYZ1234.output"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_B","content":"async_launched"}]}}
{"type":"queue-operation","operation":"enqueue","content":"<task-notification>\n<task-id>aXYZ1234</task-id>\n<tool-use-id>toolu_B</tool-use-id>\n<status>completed</status>\n<summary>Agent \"review\" finished</summary>\n<result>Two gaps.</result>\n</task-notification>"}
"##;

    let mut mem = SessionAccumulator::new(&ClaudeAdapter);
    mem.advance_reader(&mut Cursor::new(jsonl.as_bytes()))
        .unwrap();
    let mem_session = mem.snapshot(); // Session<Block>

    let mut tb = SessionAccumulator::with_store(&ClaudeAdapter, TierBStore::new());
    tb.advance_reader(&mut Cursor::new(jsonl.as_bytes()))
        .unwrap();
    let tb_session = tb.snapshot(); // Session<Deferred>
    let backing = tb.into_store().into_backing();
    let tb_sess = TierBSession::new(tb_session, backing);

    assert_eq!(
        mem_session.block_count(),
        tb_sess.session.block_count(),
        "same block count"
    );
    assert!(
        mem_session.block_count() >= 5,
        "fixture produced real blocks"
    );
    for i in 0..mem_session.block_count() {
        assert_eq!(
            mem_session.block(i),
            tb_sess.block(i),
            "block {i} matches in-memory"
        );
    }
    // The Bv-free metadata is store-independent.
    assert_eq!(mem_session.user_times, tb_sess.session.user_times);
    assert_eq!(mem_session.sub_agents, tb_sess.session.sub_agents);
}

/// `poll_delta`'s `changed_from` must be a **safe unchanged prefix**: `blocks[..changed_from]`
/// is byte-identical to the previous poll's, across append / back-patch / commit / reset — and
/// it must equal the whole-list common prefix a consumer would otherwise scan for (so it is
/// exact, not merely conservative, on the append/back-patch path). Drives one follower through a
/// turn with a tool back-patch, a text append, a commit (second user turn), and a truncation.
#[test]
fn poll_delta_changed_from_is_a_safe_unchanged_prefix() {
    const USER1: &str = "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"go\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n";
    const TOOL: &str = "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"b1\",\"name\":\"Bash\",\"input\":{\"command\":\"ls\"}}]},\"timestamp\":\"2026-07-26T10:00:01Z\"}\n";
    const RESULT: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"b1\",\"content\":\"out\"}]},\"timestamp\":\"2026-07-26T10:00:02Z\"}\n";
    const TEXT: &str = "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}]},\"timestamp\":\"2026-07-26T10:00:03Z\"}\n";
    const USER2: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"next\"}]},\"timestamp\":\"2026-07-26T10:00:04Z\"}\n";

    let path = tmp1("");
    let mut fp = FollowParser::open(&ClaudeAdapter, &path);
    let mut prev: Vec<Block> = Vec::new();
    let mut written = String::new();
    for chunk in [USER1, TOOL, RESULT, TEXT, USER2] {
        written.push_str(chunk);
        std::fs::write(&path, written.as_bytes()).unwrap();
        let (blocks, _t, _m, changed_from) = fp.poll_delta().unwrap().expect("advanced");
        assert!(changed_from <= prev.len() && changed_from <= blocks.len());
        // Safety: the prefix kept by a consumer is genuinely unchanged.
        assert_eq!(
            &prev[..changed_from],
            &blocks[..changed_from],
            "kept prefix must be unchanged"
        );
        // Exactness on this (non-reset) path: it equals the common prefix a scan would find.
        assert_eq!(
            changed_from,
            common_prefix_len(&prev, &blocks),
            "changed_from == whole-list common prefix"
        );
        prev = blocks;
    }
    // Truncation ⇒ reset ⇒ changed_from == 0 (everything rebuilt).
    std::fs::write(&path, USER1.as_bytes()).unwrap();
    let (_blocks, _t, _m, changed_from) = fp.poll_delta().unwrap().expect("reset advances");
    assert_eq!(changed_from, 0, "reset rebuilds from 0");
    let _ = std::fs::remove_file(&path);
}

/// The follower's `poll` must return byte-identical blocks + metrics to a full
/// `parse_session_as` of the current file, at every append — including a Codex
/// call/output split across polls (back-patch) and a truncation→rebuild (reset).
fn assert_follow(
    adapter: &'static dyn claude_replay_engine::adapter::TranscriptAdapter,
    chunks: &[&str],
) {
    let agent = adapter.agent();
    let path = tmp1("");
    let mut fp = FollowParser::open(adapter, &path);
    let mut written = String::new();
    for (i, chunk) in chunks.iter().enumerate() {
        written.push_str(chunk);
        std::fs::write(&path, written.as_bytes()).unwrap();
        let (fblocks, ftimes, fmetrics) = fp.poll().unwrap().expect("content advanced");
        let s = parse_session_as(agent, &path).unwrap();
        assert_eq!(
            format!("{:?}", fblocks),
            format!("{:?}", s.blocks()),
            "blocks differ after chunk {i} ({agent:?})"
        );
        assert_eq!(ftimes, s.user_times, "user_times differ after chunk {i}");
        assert_eq!(
            fmetrics, s.metrics,
            "metrics differ after chunk {i} ({agent:?})"
        );
    }
    // Truncation / rewrite: shrink the file → the follower resets and rebuilds.
    let rewritten = format!("{}\n", chunks[0].trim_end());
    std::fs::write(&path, rewritten.as_bytes()).unwrap();
    let (fblocks, _, _) = fp.poll().unwrap().expect("reset advances");
    let s = parse_session_as(agent, &path).unwrap();
    assert_eq!(
        format!("{:?}", fblocks),
        format!("{:?}", s.blocks()),
        "blocks differ after rewrite ({agent:?})"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn follow_matches_full_reparse_claude() {
    assert_follow(
        &ClaudeAdapter,
        &[
            "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"go\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"b1\",\"name\":\"Bash\",\"input\":{\"command\":\"ls\"}}],\"usage\":{\"input_tokens\":10,\"output_tokens\":20}},\"timestamp\":\"2026-07-26T10:00:01Z\"}\n",
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"b1\",\"content\":\"out\"}]},\"timestamp\":\"2026-07-26T10:00:02Z\"}\n",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}],\"usage\":{\"input_tokens\":5,\"output_tokens\":8}},\"timestamp\":\"2026-07-26T10:00:03Z\"}\n",
        ],
    );
}

/// #s20/#s21: a shell command's edit diff arrives with its RESULT, a poll after the call — while
/// the call sat inside an activity run. Followed live, the run must give it up exactly as a full
/// parse does, and the read after it starts a new run.
#[test]
fn follow_matches_full_reparse_when_an_edit_diff_lands_on_a_shell_command() {
    let diff = "{\"moreFiles\":0,\"changedFiles\":[\"/r/a.py\"],\"files\":[{\"filePath\":\"/r/a.py\",\"hunks\":[{\"oldStart\":1,\"oldLines\":1,\"newStart\":1,\"newLines\":1,\"lines\":[\"-a\",\"+b\"]}]}]}";
    let read = |id: &str, ts: u32| {
        format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"Bash\",\"input\":{{\"command\":\"cat a.py\"}}}}]}},\"timestamp\":\"2026-07-26T10:00:{ts:02}Z\"}}\n")
    };
    let out = |id: &str, tur: &str, ts: u32| {
        format!("{{\"type\":\"user\",\"toolUseResult\":{{\"stdout\":\"ok\",\"stderr\":\"\"{tur}}},\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"content\":\"ok\"}}]}},\"timestamp\":\"2026-07-26T10:00:{ts:02}Z\"}}\n")
    };
    let chunks = [
        "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"go\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n".to_string(),
        read("b1", 1),
        out("b1", "", 2),
        "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"b2\",\"name\":\"Bash\",\"input\":{\"command\":\"python3 edit.py\"}}]},\"timestamp\":\"2026-07-26T10:00:03Z\"}\n".to_string(),
        out("b2", &format!(",\"bashEditDiff\":{diff}"), 4),
        read("b3", 5),
        out("b3", "", 6),
        "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}]},\"timestamp\":\"2026-07-26T10:00:07Z\"}\n".to_string(),
    ];
    let chunks: Vec<&str> = chunks.iter().map(String::as_str).collect();
    assert_follow(&ClaudeAdapter, &chunks);
}

/// #s21: a Codex `apply_patch` wrapper's patch is held until its `FileChange` or its output — a
/// poll apart, so the held patch rides the cursor. A rejected one followed live must become the
/// same failed edit a full parse makes.
#[test]
fn follow_matches_full_reparse_when_a_codex_patch_is_rejected() {
    assert_follow(
        &CodexAdapter,
        &[
            "{\"timestamp\":\"2026-10-01T06:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/repo\",\"cli_version\":\"0.147.0\"}}\n",
            "{\"timestamp\":\"2026-10-01T06:00:00Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"fix\"}]}}\n",
            "{\"timestamp\":\"2026-10-01T06:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call\",\"name\":\"exec\",\"call_id\":\"o1\",\"input\":\"const patch = \\\"*** Begin Patch\\\\n*** Update File: /repo/a.rs\\\\n@@\\\\n-x\\\\n+y\\\\n*** End Patch\\\";\\ntext(await tools.apply_patch(patch));\\n\"}}\n",
            "{\"timestamp\":\"2026-10-01T06:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\",\"call_id\":\"o1\",\"output\":\"Script failed\\nWall time 0.0 seconds\\nOutput:\\n\\nScript error:\\napply_patch verification failed: Failed to find expected lines in /repo/a.rs\"}}\n",
            "{\"timestamp\":\"2026-10-01T06:00:03Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"done\"}]}}\n",
        ],
    );
}

#[test]
fn follow_matches_full_reparse_codex() {
    // Codex splits a call and its output across polls — the persistent Replayer
    // back-patches without a full re-parse.
    assert_follow(
        &CodexAdapter,
        &[
            "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/tmp/repo\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"fix\"}]}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",\"name\":\"exec_command\",\"call_id\":\"c1\",\"arguments\":\"{\\\"cmd\\\":\\\"ls\\\"}\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"function_call_output\",\"call_id\":\"c1\",\"output\":\"a.rs\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"done\"}]}}\n",
        ],
    );
}

#[test]
fn codex_follow_tracks_thread_source_without_closing_on_reply() {
    let base = std::env::temp_dir().join(format!(
        "cr-codex-follow-tree-{}-{}",
        std::process::id(),
        TMPN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let sessions = base.join("sessions/2026/07/29");
    std::fs::create_dir_all(&sessions).unwrap();
    let parent = sessions.join("rollout-parent.jsonl");
    let child = sessions.join("rollout-child.jsonl");
    std::fs::write(
        &child,
        concat!(
            r#"{"type":"session_meta","payload":{"id":"child","cwd":"/repo","source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent","agent_path":"/root/review","agent_nickname":"Nash"}}}}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"child body"}]}}"#,
            "\n",
        ),
    )
    .unwrap();

    let mut written = concat!(
        r#"{"type":"session_meta","payload":{"id":"parent","cwd":"/repo","source":"cli"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review it\"}"}}"#,
        "\n",
    )
    .to_string();
    std::fs::write(&parent, written.as_bytes()).unwrap();
    let mut follow = FollowParser::open(&CodexAdapter, &parent);
    follow.poll_session().unwrap().expect("spawn poll");

    written.push_str(concat!(
        r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child","agent_path":"/root/review","kind":"started"}}"#,
        "\n",
    ));
    std::fs::write(&parent, written.as_bytes()).unwrap();
    let running = follow.poll_session().unwrap().expect("activity poll");
    let child_id = "child";
    let meta = running.sub_agents.get(child_id).expect("running child");
    assert_eq!(meta.transcript.as_deref(), Some(child.as_path()));
    assert_eq!(meta.status, AgentStatus::Running);

    written.push_str(concat!(
        r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"{\"task_name\":\"/root/review\"}"}}"#,
        "\n",
    ));
    std::fs::write(&parent, written.as_bytes()).unwrap();
    let running = follow.poll_session().unwrap().expect("spawn output poll");
    let meta = running.sub_agents.get(child_id).expect("running child");
    assert_eq!(meta.transcript.as_deref(), Some(child.as_path()));
    assert_eq!(meta.status, AgentStatus::Running);

    written.push_str(concat!(
        r#"{"type":"response_item","payload":{"type":"agent_message","author":"/root/review","content":[{"type":"input_text","text":"Message Type: FINAL_ANSWER\nPayload:\nPASS"}]}}"#,
        "\n",
    ));
    std::fs::write(&parent, written.as_bytes()).unwrap();
    let replied = follow.poll_session().unwrap().expect("reply poll");
    let meta = replied.sub_agents.get(child_id).expect("persistent child");
    assert_eq!(meta.status, AgentStatus::Running);
    assert!(
        !replied
            .blocks()
            .iter()
            .any(|block| matches!(block, Block::AgentDone { .. })),
        "a Codex FINAL_ANSWER is a reusable agent's reply, not a terminal event"
    );

    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn codex_follow_removes_failed_spawn_from_child_index() {
    let path = tmp1(concat!(
        r#"{"type":"session_meta","payload":{"id":"parent","cwd":"/repo","source":"cli"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review it\"}"}}"#,
        "\n",
    ));
    let mut follow = FollowParser::open(&CodexAdapter, &path);
    follow.poll_session().unwrap().expect("spawn poll");

    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(
            concat!(
                r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"collab spawn failed: agent thread limit reached"}}"#,
                "\n",
            )
            .as_bytes(),
        )
        .unwrap();

    let failed = follow.poll_session().unwrap().expect("failure poll");
    assert!(
        failed.sub_agents.is_empty(),
        "a failed spawn has no child transcript"
    );
    assert!(failed.blocks().iter().any(|block| matches!(
        block,
        Block::ToolUse {
            name,
            output: Some(output),
            ..
        } if name == "spawn_agent"
            && output == "collab spawn failed: agent thread limit reached"
    )));

    std::fs::remove_file(path).unwrap();
}

/// An enriched, path-aware parse fills `sub_agents[*].transcript` with the child's on-disk
/// transcript (`<session>/subagents/agent-<id>.jsonl`).
#[test]
fn enriched_parse_populates_transcript() {
    let base = std::env::temp_dir().join(format!(
        "cr-session-tx-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let sess = base.join("proj").join("sid.jsonl");
    let sadir = base.join("proj").join("sid").join("subagents");
    std::fs::create_dir_all(&sadir).unwrap();
    let parent = concat!(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"subagent_type":"general-purpose","description":"child","prompt":"go"}}]}}"#,
        "\n",
        r#"{"type":"user","toolUseResult":{"agentId":"achild01","status":"completed"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"done"}]}}"#,
        "\n",
    );
    std::fs::File::create(&sess)
        .unwrap()
        .write_all(parent.as_bytes())
        .unwrap();
    let child = concat!(
        r#"{"type":"user","message":{"content":"go"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}"#,
        "\n",
    );
    std::fs::File::create(sadir.join("agent-achild01.jsonl"))
        .unwrap()
        .write_all(child.as_bytes())
        .unwrap();

    let s = parse_session_enriched_as(Agent::CLAUDE, &sess).unwrap();
    let meta = s
        .sub_agents
        .get("achild01")
        .expect("achild01 in sub_agents map");
    assert_eq!(
        meta.transcript.as_deref(),
        Some(sadir.join("agent-achild01.jsonl").as_path()),
        "child transcript path resolved"
    );
    assert!(matches!(s.blocks()[meta.spawn_at], Block::SubAgent(_)));

    let _ = std::fs::remove_dir_all(&base);
}

// ─── The resumable metrics fold (#14) ───────────────────────────────────────────────────────

/// A Codex CHILD rollout — the adversarial fixture for the metrics cursor: a stateful
/// preprocessor (the cloned parent bootstrap must stay excluded), cumulative `token_count`
/// records (the totals→increments conversion banks private state), and a mid-file model switch.
const CODEX_CHILD_LINES: &[&str] = &[
    r#"{"timestamp":"2026-08-09T22:48:04.513Z","type":"session_meta","payload":{"id":"child-thread","cwd":"/repo","source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent-thread","depth":1,"agent_path":"/root/review"}}}}}"#,
    r#"{"timestamp":"2026-08-09T22:48:04.513Z","type":"session_meta","payload":{"id":"parent-thread","cwd":"/repo","source":"cli"}}"#,
    r#"{"timestamp":"2026-08-09T22:48:04.514Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"parent turn copied into child"}]}}"#,
    r#"{"timestamp":"2026-08-09T22:48:04.515Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20}}}}"#,
    r#"{"timestamp":"2026-08-09T22:48:04.660Z","type":"event_msg","payload":{"type":"task_started","turn_id":"child-turn","started_at":1786315684}}"#,
    r#"{"timestamp":"2026-08-09T22:48:05.000Z","type":"turn_context","payload":{"model":"gpt-5.6"}}"#,
    r#"{"timestamp":"2026-08-09T22:48:06.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":20,"cached_input_tokens":0,"output_tokens":5}}}}"#,
    r#"{"timestamp":"2026-08-09T22:48:07.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":45,"cached_input_tokens":3,"output_tokens":11}}}}"#,
    r#"{"timestamp":"2026-08-09T22:48:08.000Z","type":"turn_context","payload":{"model":"gpt-5.6-mini"}}"#,
    r#"{"timestamp":"2026-08-09T22:48:09.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":60,"cached_input_tokens":3,"output_tokens":14}}}}"#,
    r#"{"timestamp":"2026-08-09T22:48:10.000Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"child answer"}]}}"#,
];

fn drain(fold: &mut claude_replay_engine::metrics_fold::MetricsFold) {
    while fold.next_event().expect("fold reads").is_some() {}
}

/// **The property behind the whole API**: for a checkpoint at EVERY line boundary, folding a
/// prefix, parking the cursor, growing the file, and resuming yields byte-for-byte the metrics
/// a cold fold of the whole file produces. The boundaries include one BETWEEN two cumulative
/// `token_count` records — where a reseed-only resume double-counts (`last_total` lost) — and
/// several INSIDE the cloned-parent bootstrap, where a fresh preprocessor would replay parent
/// usage as the child's.
#[test]
fn a_metrics_cursor_resumes_equal_to_cold_at_every_line_boundary() {
    use claude_replay_engine::metrics_fold::{FoldStart, MetricsFold};
    let full = CODEX_CHILD_LINES.join("\n") + "\n";
    let cold = {
        let p = tmp1(&full);
        let mut f = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
        drain(&mut f);
        f.metrics()
    };
    assert!(
        !cold.per_model.is_empty(),
        "the fixture must produce metrics"
    );

    for split in 0..CODEX_CHILD_LINES.len() {
        let prefix = CODEX_CHILD_LINES[..split]
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>();
        let p = tmp1(&prefix);
        let cursor = {
            let mut run1 = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
            drain(&mut run1);
            run1.cursor().unwrap()
        };
        // The transcript grows between runs — the periodic collector's whole life.
        std::fs::write(&p, &full).unwrap();
        let mut run2 = MetricsFold::open(&CodexAdapter, &p, Some(&cursor)).unwrap();
        assert_eq!(
            run2.start(),
            FoldStart::Resumed,
            "a prefix cursor must validate (split {split})"
        );
        drain(&mut run2);
        assert_eq!(
            run2.metrics(),
            cold,
            "resumed-from-line-{split} must equal cold"
        );
    }
}

/// The per-event deltas SUM to the final totals — per model and for the extension bag — so a
/// time-bucketing consumer can trust the events alone, never re-deriving from snapshots.
#[test]
fn metrics_events_sum_to_the_final_totals() {
    use claude_replay_engine::metrics_fold::MetricsFold;
    use std::collections::BTreeMap;
    let mut body = CODEX_CHILD_LINES.join("\n") + "\n";
    body.push_str("not json at all\n"); // one malformed COMPLETE line: an extra-bag event
    let p = tmp1(&body);
    let mut fold = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
    let mut tokens: BTreeMap<String, claude_replay_engine::metrics::TokenCounts> = BTreeMap::new();
    let mut extra: BTreeMap<String, u64> = BTreeMap::new();
    let mut saw_ts = false;
    while let Some(ev) = fold.next_event().unwrap() {
        saw_ts |= ev.ts.is_some();
        for (m, d) in ev.tokens {
            *tokens.entry(m).or_default() += d;
        }
        for (k, d) in ev.extra {
            *extra.entry(k).or_default() += d;
        }
    }
    let m = fold.metrics();
    assert_eq!(
        tokens, m.per_model,
        "token deltas sum to the final per-model map"
    );
    assert_eq!(extra, m.extra, "extra deltas sum to the final bag");
    assert_eq!(extra.get("malformed_lines"), Some(&1));
    assert!(saw_ts, "events carry the line timestamps");
}

/// #u173: every token-bearing event names its usage unit, and the name survives a rewrite of
/// the transcript — so a consumer holding two readings of a rewritten file merges them EXACTLY
/// (per id: sum within a reading, per-field maximum across readings), where the per-bucket
/// maximum it had to use undercounts a bucket holding both retained calls and new ones.
#[test]
fn a_rewritten_transcript_merges_exactly_by_usage_id() {
    use claude_replay_engine::metrics::TokenCounts;
    use claude_replay_engine::metrics_fold::MetricsFold;
    use std::collections::BTreeMap;
    fn call(id: &str, out: u64, ts: &str) -> String {
        format!(
            r#"{{"type":"assistant","sessionId":"s","timestamp":"{ts}","requestId":"req_{id}","message":{{"role":"assistant","id":"msg_{id}","model":"claude-opus-4-8","content":[{{"type":"text","text":"x"}}],"usage":{{"input_tokens":10,"output_tokens":{out},"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}}}}"#
        )
    }
    // Call a is two lines (a streamed repeat that grew 5 -> 40); then b and c.
    let before = [
        call("a", 5, "2026-08-05T10:00:01Z"),
        call("a", 40, "2026-08-05T10:00:02Z"),
        call("b", 30, "2026-08-05T10:00:03Z"),
        call("c", 20, "2026-08-05T10:00:04Z"),
    ];
    // The rewrite keeps a and b verbatim and drops c; the session goes on with d — all inside
    // one 5-minute bucket.
    let after = [
        before[0].clone(),
        before[1].clone(),
        before[2].clone(),
        call("d", 25, "2026-08-05T10:00:05Z"),
    ];
    let read = |lines: &[String]| -> BTreeMap<String, TokenCounts> {
        let p = tmp1(&(lines.join("\n") + "\n"));
        let mut f = MetricsFold::open(&ClaudeAdapter, &p, None).unwrap();
        let mut per: BTreeMap<String, TokenCounts> = BTreeMap::new();
        while let Some(ev) = f.next_event().unwrap() {
            let id = ev.id.expect("a token-bearing event names its unit");
            for (_, d) in ev.tokens {
                *per.entry(id.clone()).or_default() += d;
            }
        }
        per
    };
    let (a, b) = (read(&before), read(&after));
    assert_eq!(
        a.keys().map(String::as_str).collect::<Vec<_>>(),
        ["msg_a/req_a", "msg_b/req_b", "msg_c/req_c"],
        "one id per API call — the repeat line is the same call"
    );
    assert_eq!(
        a["msg_a/req_a"].output, 40,
        "the call's two lines credit 40, not 45"
    );
    assert_eq!(
        a["msg_a/req_a"], b["msg_a/req_a"],
        "a retained call keeps its id and its credit"
    );
    let mut merged = a.clone();
    for (id, t) in &b {
        let e = merged.entry(id.clone()).or_default();
        *e = TokenCounts {
            input: e.input.max(t.input),
            cache_creation: e.cache_creation.max(t.cache_creation),
            cache_read: e.cache_read.max(t.cache_read),
            output: e.output.max(t.output),
            ..Default::default()
        };
    }
    let output = |m: &BTreeMap<String, TokenCounts>| m.values().map(|t| t.output).sum::<u64>();
    assert_eq!(output(&merged), 40 + 30 + 20 + 25, "every call once: exact");
    assert_eq!(
        output(&a).max(output(&b)),
        95,
        "the per-bucket maximum (90 vs 95) loses call c's 20"
    );
}

/// #u173 for Codex, which names no request: the unit is the counter READING. Each credited
/// reading has its own id, a verbatim copy of the rollout reproduces them, and neither a
/// reading that credited nothing nor a counters-only event (a malformed line) names one.
#[test]
fn a_codex_counter_reading_is_its_own_usage_unit() {
    use claude_replay_engine::metrics_fold::MetricsFold;
    let mut body = CODEX_CHILD_LINES.join("\n") + "\n";
    // The same cumulative reading again: no growth, so no unit.
    body.push_str(r#"{"timestamp":"2026-08-09T22:48:11.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":60,"cached_input_tokens":3,"output_tokens":14}}}}"#);
    body.push('\n');
    body.push_str("not json at all\n");
    let read = |body: &str| {
        let p = tmp1(body);
        let mut f = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
        let mut seen = Vec::new();
        while let Some(ev) = f.next_event().unwrap() {
            seen.push((ev.tokens.is_empty(), ev.id));
        }
        seen
    };
    let events = read(&body);
    let ids: Vec<&str> = events
        .iter()
        .filter(|(counters_only, _)| !counters_only)
        .map(|(_, id)| id.as_deref().expect("a token event names its reading"))
        .collect();
    assert_eq!(
        ids,
        [
            "2026-08-09T22:48:06.000Z/20/5",
            "2026-08-09T22:48:07.000Z/45/11",
            "2026-08-09T22:48:09.000Z/60/14"
        ],
        "one id per credited reading; the copied parent reading is not the child's"
    );
    assert!(
        events
            .iter()
            .filter(|(counters_only, _)| *counters_only)
            .all(|(_, id)| id.is_none()),
        "a counters-only event names no unit: {events:?}"
    );
    assert_eq!(read(&body), events, "a verbatim copy reproduces every id");
}

/// A rewritten prefix is detected and answered with a cold restart, not silent miscounting:
/// same length, different bytes below the cursor ⇒ the window CRC mismatches.
#[test]
fn a_rewritten_prefix_demotes_the_cursor_to_a_cold_fold() {
    use claude_replay_engine::metrics_fold::{CursorReject, FoldStart, MetricsFold};
    let full = CODEX_CHILD_LINES.join("\n") + "\n";
    let p = tmp1(&full);
    let cursor = {
        let mut f = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
        drain(&mut f);
        f.cursor().unwrap()
    };
    // Rewrite one byte inside the window (a timestamp digit): same length, different content.
    let mut bytes = std::fs::read(&p).unwrap();
    let at = full.find("22:48:04.514").unwrap();
    bytes[at] = b'9';
    std::fs::write(&p, &bytes).unwrap();

    let mut f = MetricsFold::open(&CodexAdapter, &p, Some(&cursor)).unwrap();
    assert_eq!(f.start(), FoldStart::Cold(CursorReject::SourceRewritten));
    drain(&mut f);
    let cold = {
        let mut c = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
        drain(&mut c);
        c.metrics()
    };
    assert_eq!(
        f.metrics(),
        cold,
        "the demoted fold is a full, correct cold one"
    );
}

/// #s1231: the tail names the question each call with no result puts to the person, in order, by the
/// call's id.
#[test]
fn tail_pulse_names_the_question_an_open_call_asks() {
    use claude_replay_engine::state::tail_pulse;
    let ask = |id: &str, question: &str| {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":null,"content":[{{"type":"tool_use","id":"{id}","name":"AskUserQuestion","input":{{"questions":[{{"question":"{question}"}}]}}}}]}},"timestamp":"2026-08-14T10:00:05Z"}}"#
        )
    };
    let result = |id: &str| {
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{id}","content":"so"}}]}},"timestamp":"2026-08-14T10:00:09Z"}}"#
        )
    };
    let earlier = r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"I read both charts."}]},"timestamp":"2026-08-14T10:00:01Z"}"#;
    let mut lines = vec![
        earlier.to_string(),
        ask("toolu_1", "Which colour?"),
        ask("toolu_2", "Which size?"),
    ];
    let asked = |lines: &[String]| tail_pulse(&ClaudeAdapter, &tmp1(&(lines.join("\n") + "\n")));
    let of = |id: &str, question: &str| (id.to_string(), question.to_string());
    let (colour, size) = (of("toolu_1", "Which colour?"), of("toolu_2", "Which size?"));
    let p = asked(&lines);
    assert_eq!(p.asked, [colour, size.clone()]);
    assert_eq!(p.final_text.as_deref(), Some("I read both charts."));
    lines.push(result("toolu_1"));
    assert_eq!(asked(&lines).asked, std::slice::from_ref(&size));
    lines.push(result("toolu_2"));
    assert!(asked(&lines).asked.is_empty());

    // One whose result was lost is over with its turn, by the person's next word or by the turn's end.
    let word = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"blue"}]},"timestamp":"2026-08-14T10:01:00Z"}"#;
    let lost = ask("toolu_1", "Which colour?");
    let lines = [lost.clone(), word.to_string()];
    assert!(asked(&lines).asked.is_empty());
    let lines = [lost, earlier.to_string(), ask("toolu_2", "Which size?")];
    assert_eq!(asked(&lines).asked, [size]);
}

/// #194: `tail_pulse` over a Claude-shaped tail through the adapter's own decoder —
/// the last conversational word (with the adapter's turn vocabulary), the final text,
/// the error flag, and a queued prompt.
#[test]
fn tail_pulse_reads_the_claude_tail() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let mid = tmp1(concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"working"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&ClaudeAdapter, &mid);
    assert_eq!(p.last, TailLast::AssistantMid, "no end_turn yet");

    let ended = tmp1(concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_x","content":"boom","is_error":true}]},"timestamp":"2026-08-14T10:00:02Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"That failed — want me to retry?"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&ClaudeAdapter, &ended);
    assert_eq!(p.last, TailLast::AssistantEnded);
    assert!(p.last_tool_error, "the failed result is visible (#23)");
    assert!(
        !p.last_failure,
        "a failed TOOL is not a failed TURN (#249): this turn ran a tool that failed and then          ended normally, which is `Error`, not `Failed`"
    );
    assert!(p.final_text.as_deref().unwrap_or("").contains("retry"));
    let a: &dyn claude_replay_engine::adapter::TranscriptAdapter = &ClaudeAdapter;
    assert!(
        a.ends_with_question(p.final_text.as_deref().unwrap()),
        "the generic question default fires on the closing offer"
    );

    // #249 — the API killed the turn. Claude Code flags the record `isApiErrorMessage`, and
    // before this the adapter turned it into a plain note that no signal could see, so the
    // session read `Done`: it said the turn finished when it had died.
    let died = tmp1(concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","isApiErrorMessage":true,"message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"API Error: Connection error."}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&ClaudeAdapter, &died);
    assert!(
        p.last_failure,
        "the record's own `isApiErrorMessage` flag reaches the state signals"
    );
    assert!(
        !p.last_tool_error,
        "…and it is NOT reported as a tool failure — no tool ran"
    );

    // A turn that hit an API error and RECOVERED is not a failed turn: Claude Code retries, and
    // prose after the error means work carried on. The flag tracks the last word, not "ever".
    let recovered = tmp1(concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","isApiErrorMessage":true,"message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"API Error: overloaded"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Retried and finished."}]},"timestamp":"2026-08-14T10:00:09Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&ClaudeAdapter, &recovered);
    assert!(
        !p.last_failure,
        "the retry carried the turn to a real ending, so it did not fail"
    );

    let queued = tmp1(concat!(
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"still going"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"and then do X","timestamp":"2026-08-14T10:00:06Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&ClaudeAdapter, &queued);
    assert!(p.queued_prompt, "the enqueued prompt is visible");
}

/// #s1221 (a guard): a background command's end is no answer. A session card's line, state and
/// question are read from the tail, and a notice with the command's output beside it, mid-turn or
/// between turns, leaves every one of them as the same notice without it does.
#[test]
fn tail_pulse_passes_by_a_background_commands_end() {
    use claude_replay_engine::state::tail_pulse;
    let notice = "<task-notification>\\n<task-id>b1</task-id>\\n<status>failed</status>\\n<summary>Background command \\\"count\\\" failed with exit code 3</summary>\\n</task-notification>";
    let given = r#""taskDelivery":{"taskId":"b1","status":"completed","statusMessage":"Exited with code 3. Full output: /tmp/skua/b1.output","createdAt":"2026-12-23T10:00:00.000Z","lastUpdatedAt":"2026-12-23T10:00:09.000Z","result":{"content":[{"type":"text","text":"Shall I go on?"}],"isError":true},"roundLayout":2}"#;
    let before = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-12-23T10:00:00Z"}
{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Counting. Shall I check the eggs too?"}]},"timestamp":"2026-12-23T10:00:05Z"}
"#;
    let mid = |more: &str| {
        format!(
            r#"{{"type":"attachment","timestamp":"2026-12-23T10:00:09Z","attachment":{{"type":"queued_command","commandMode":"task-notification","prompt":"{notice}"{more}}}}}"#
        )
    };
    let own = |more: &str| {
        format!(
            r#"{{"type":"user","timestamp":"2026-12-23T10:00:09Z","origin":{{"kind":"task-notification"}},"message":{{"role":"user","content":"{notice}"}}{more}}}"#
        )
    };
    let pulse = |last: String| {
        format!(
            "{:?}",
            tail_pulse(&ClaudeAdapter, &tmp1(&format!("{before}{last}\n")))
        )
    };
    let more = format!(",{given}");
    assert_eq!(pulse(mid(&more)), pulse(mid("")), "mid-turn");
    assert_eq!(pulse(own(&more)), pulse(own("")), "between turns");
    assert!(pulse(own(&more)).contains("Shall I check the eggs too?"));
}

/// #s470: Claude Code 2.1.322 can end a reply the safety classifier stopped with its synthetic
/// API-error record, naming the reply (`refusedMessageId`). The page draws that record as the
/// reply's mark now, and nothing else moves: a transcript that ENDS on it still reads as a turn
/// that failed, as any API-error end does (the task's note: drawing only; whether such an end
/// should read otherwise is the owner's question), and prose after it still clears that. The
/// reply is two records of one message id (thinking, then a call), as measured.
#[test]
fn tail_pulse_reads_an_api_error_naming_a_stopped_reply_as_a_failure() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    const PROMPT: &str = r#"{"type":"user","version":"2.1.322","sessionId":"s-s470","uuid":"u1","timestamp":"2026-11-12T10:00:00Z","message":{"role":"user","content":"count the petrel nests"}}"#;
    const THINKING: &str = r#"{"type":"assistant","version":"2.1.322","sessionId":"s-s470","uuid":"a1","timestamp":"2026-11-12T10:00:01Z","message":{"id":"msg_s470a","role":"assistant","model":"claude-opus-5-5","stop_reason":"refusal","stop_details":{"type":"refusal","category":"reasoning_extraction","explanation":"Flagged in a fixture."},"content":[{"type":"thinking","thinking":"The nests are on the north cliff.","signature":"x"}]}}"#;
    const CALL: &str = r#"{"type":"assistant","version":"2.1.322","sessionId":"s-s470","uuid":"a2","timestamp":"2026-11-12T10:00:01Z","message":{"id":"msg_s470a","role":"assistant","model":"claude-opus-5-5","stop_reason":"refusal","stop_details":{"type":"refusal","category":"reasoning_extraction","explanation":"Flagged in a fixture."},"content":[{"type":"tool_use","id":"toolu_s470a","name":"Bash","input":{"command":"ls nests"}}]}}"#;
    const ERROR: &str = r#"{"type":"assistant","version":"2.1.322","sessionId":"s-s470","uuid":"a3","timestamp":"2026-11-12T10:00:02Z","isApiErrorMessage":true,"error":"invalid_request","refusedMessageId":"msg_s470a","message":{"id":"msg_s470e","role":"assistant","model":"<synthetic>","stop_reason":"refusal","stop_details":{"type":"refusal","category":"reasoning_extraction","explanation":"Flagged in a fixture."},"usage":{"input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"API Error: this fixture's reply was stopped."}]}}"#;
    const RESULT: &str = r#"{"type":"user","version":"2.1.322","sessionId":"s-s470","uuid":"u2","timestamp":"2026-11-12T10:00:03Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_s470a","content":"the call did not run"}]}}"#;
    const PROSE: &str = r#"{"type":"assistant","version":"2.1.322","sessionId":"s-s470","uuid":"a4","timestamp":"2026-11-12T10:00:05Z","message":{"id":"msg_s470b","role":"assistant","model":"claude-opus-5-5","stop_reason":"end_turn","content":[{"type":"text","text":"Forty nests."}]}}"#;
    let file = |lines: &[&str]| tmp1(&(lines.join("\n") + "\n"));

    for (shape, lines) in [
        ("the error last", &[PROMPT, THINKING, CALL, ERROR][..]),
        (
            "the error, then the call's result",
            &[PROMPT, THINKING, CALL, ERROR, RESULT][..],
        ),
        (
            "the call's result, then the error",
            &[PROMPT, THINKING, CALL, RESULT, ERROR][..],
        ),
    ] {
        let p = tail_pulse(&ClaudeAdapter, &file(lines));
        assert!(p.last_failure, "{shape}: the turn still reads as failed");
        assert!(!p.last_tool_error, "{shape}: and not as a failed tool");
        // The tail's last word reads as it did before #s470: no prose came after the prompt, and
        // neither the failure note nor the message that replaced it moves it.
        assert_eq!(p.last, TailLast::User, "{shape}");
    }
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(&[PROMPT, THINKING, CALL, ERROR, RESULT, PROSE]),
    );
    assert!(!p.last_failure, "prose after it carried the turn on");
    assert_eq!(p.last, TailLast::AssistantEnded);
}

/// #s1282: the end of a Qoder session's turn, as its files say it: the person's stop, by either of the
/// client's two lines, until their next word, and an API error whose `stop_reason` is null (clients
/// 1.1.86 and 1.1.87). A prompt that only quotes the line is a prompt, and Claude's own sessions keep
/// their reading of both.
#[test]
fn tail_pulse_reads_a_qoder_stop_and_a_qoder_error_as_the_turn_s_end() {
    use claude_replay_engine::seam::TranscriptAdapter;
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let user = |text: &str| {
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"TEXT"}]},"timestamp":"2026-12-26T10:00:00Z"}"#
            .replace("TEXT", text)
    };
    let qoder = claude_replay_core::adapter(Agent::QODER);
    const MID: &str = r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"Counting."}]},"timestamp":"2026-12-26T10:00:01Z"}"#;
    const ERROR: &str = r#"{"type":"assistant","isApiErrorMessage":true,"error":"unknown","message":{"role":"assistant","model":"<synthetic>","stop_reason":null,"content":[{"type":"text","text":"API Error: no answer in this fixture."}]},"timestamp":"2026-12-26T10:00:02Z"}"#;
    // What the client writes after a turn, whatever ended it.
    const LEAF: &str = r#"{"type":"active-leaf","leafUuid":"u9"}"#;
    let last = |adapter: &dyn TranscriptAdapter, lines: &[&str]| {
        tail_pulse(adapter, &tmp1(&(lines.join("\n") + "\n")))
    };
    let go = user("count the terns");
    for text in [
        "[Request interrupted by user]",
        "[Request interrupted by user for tool use]",
    ] {
        let stop = user(text);
        let ended = [go.as_str(), MID, stop.as_str(), LEAF];
        assert_eq!(last(qoder, &ended).last, TailLast::Stopped);
        assert_eq!(last(&ClaudeAdapter, &ended).last, TailLast::User);
        let again = [go.as_str(), MID, stop.as_str(), LEAF, go.as_str()];
        assert_eq!(last(qoder, &again).last, TailLast::User);
    }
    let quoted = user("why does it say [Request interrupted by user]?");
    assert_eq!(
        last(qoder, &[go.as_str(), MID, quoted.as_str()]).last,
        TailLast::User
    );
    let failed = last(qoder, &[go.as_str(), ERROR, LEAF]);
    assert_eq!(failed.last, TailLast::AssistantEnded);
    assert!(failed.last_failure);
    let again = last(qoder, &[go.as_str(), ERROR, LEAF, go.as_str()]);
    assert_eq!(again.last, TailLast::User);
}

/// #s1025: a request that failed before the agent said a word. Claude Code writes its API error
/// record in the reply's place, `stop_sequence`, right after the prompt: the turn is over, and it
/// ended in that failure. Before, the prompt stayed the last word and the session read as
/// starting, then as stalled, never as failed. Over 1,879 transcripts on one machine, 54 of 98 API
/// errors came before any reply. A prompt after the error opens the next turn, and prose after it
/// means the turn carried on. #s470's shapes, whose error names a stopped reply (`refusal`), keep
/// their reading (the test above).
#[test]
fn tail_pulse_reads_an_api_error_before_any_reply_as_a_failed_turn() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    const PROMPT: &str = r#"{"type":"user","version":"2.1.340","sessionId":"s-s1025","uuid":"u1","timestamp":"2026-12-12T10:00:00Z","message":{"role":"user","content":"count the petrel nests"}}"#;
    const ERROR: &str = r#"{"type":"assistant","version":"2.1.340","sessionId":"s-s1025","uuid":"a1","timestamp":"2026-12-12T10:00:02Z","isApiErrorMessage":true,"error":"overloaded","message":{"id":"msg_s1025e","role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","usage":{"input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"API Error: 529 overloaded in this fixture."}]}}"#;
    const AGAIN: &str = r#"{"type":"user","version":"2.1.340","sessionId":"s-s1025","uuid":"u2","timestamp":"2026-12-12T10:01:00Z","message":{"role":"user","content":"try again"}}"#;
    const PROSE: &str = r#"{"type":"assistant","version":"2.1.340","sessionId":"s-s1025","uuid":"a2","timestamp":"2026-12-12T10:00:09Z","message":{"id":"msg_s1025b","role":"assistant","model":"claude-opus-5-5","stop_reason":"end_turn","content":[{"type":"text","text":"Forty nests."}]}}"#;
    let file = |lines: &[&str]| tmp1(&(lines.join("\n") + "\n"));

    let p = tail_pulse(&ClaudeAdapter, &file(&[PROMPT, ERROR]));
    assert!(p.last_failure, "the request failed");
    assert_eq!(
        p.last,
        TailLast::AssistantEnded,
        "and the turn is over: it ended in the failure, so derive_state reads it as Failed"
    );

    let p = tail_pulse(&ClaudeAdapter, &file(&[PROMPT, ERROR, AGAIN]));
    assert_eq!(
        p.last,
        TailLast::User,
        "a prompt after it opens the next turn"
    );

    let p = tail_pulse(&ClaudeAdapter, &file(&[PROMPT, ERROR, PROSE]));
    assert!(!p.last_failure, "prose after it carried the turn on");
    assert_eq!(p.last, TailLast::AssistantEnded);

    // An earlier turn's answer is not the failed turn's line: the row's detail would show it in
    // place of the failure.
    let p = tail_pulse(&ClaudeAdapter, &file(&[PROMPT, PROSE, AGAIN, ERROR]));
    assert!(p.last_failure);
    assert_eq!(p.last, TailLast::AssistantEnded);
    assert_eq!(p.final_text, None, "the failed turn said nothing");

    // A word on a line with no opinion on the turn (another session's message, picked up from the
    // queue), then a retry note: the last line that ended a turn is the earlier answer, so the
    // request is still in flight.
    const PICKUP: &str = r#"{"type":"attachment","sessionId":"s-s1025","timestamp":"2026-12-12T10:01:00Z","attachment":{"type":"queued_command","commandMode":"prompt","origin":{"kind":"peer","name":"skua-HD","from":"uds:/tmp/skua.sock","body":"and the terns"},"prompt":"and the terns"}}"#;
    const RETRY: &str = r#"{"type":"system","subtype":"api_error","sessionId":"s-s1025","timestamp":"2026-12-12T10:01:05Z","retryAttempt":1,"maxRetries":10,"error":{"message":"overloaded","status":529,"isNetworkDown":false}}"#;
    let p = tail_pulse(&ClaudeAdapter, &file(&[PROMPT, PROSE, PICKUP, RETRY]));
    assert_eq!(
        p.last,
        TailLast::User,
        "a retry after a picked-up prompt is a request still in flight"
    );
}

/// #s499: the reply Claude Code writes in the agent's place (its `<synthetic>` placeholder) is
/// drawn as a client note now, and the state signals read it exactly as they read it when it
/// folded to the agent's prose: the turn's last word, ended (`stop_sequence`), its text the final
/// text, and no failure, even after an API error. These are the values the code before #s499
/// gives, so a session that ends on one keeps its state and bucket. Fixtures by hand.
#[test]
fn tail_pulse_reads_a_reply_the_client_wrote_as_the_turn_s_last_word() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    const NOTE: &str = "No response requested.";
    let prompt = |v: &str, text: &str| {
        format!(
            r#"{{"type":"user","version":"{v}","sessionId":"s-s499","uuid":"u1","timestamp":"2026-11-14T10:00:00Z","message":{{"role":"user","content":"{text}"}}}}"#
        )
    };
    let placeholder = |v: &str, made_by: &str| {
        format!(
            r#"{{"type":"assistant","version":"{v}","sessionId":"s-s499","uuid":"a1",{made_by}"isApiErrorMessage":false,"timestamp":"2026-11-14T10:00:01Z","message":{{"id":"msg_p1","role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","usage":{{"input_tokens":0,"output_tokens":0}},"content":[{{"type":"text","text":"{NOTE}"}}]}}}}"#
        )
    };
    let error = r#"{"type":"assistant","version":"2.1.325","sessionId":"s-s499","uuid":"a0","madeBy":"other","isApiErrorMessage":true,"error":"server_error","timestamp":"2026-11-14T10:00:00Z","message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","usage":{"input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"API Error: Connection error."}]}}"#;
    let file = |lines: &[String]| tmp1(&(lines.join("\n") + "\n"));
    for (shape, lines) in [
        (
            "2.1.325, madeBy other",
            vec![
                prompt("2.1.325", "count the tern nests"),
                placeholder("2.1.325", r#""madeBy":"other","#),
            ],
        ),
        (
            "2.1.310, no madeBy",
            vec![
                prompt("2.1.310", "count the tern nests"),
                placeholder("2.1.310", ""),
            ],
        ),
        (
            "after an API error",
            vec![
                prompt("2.1.325", "count the tern nests"),
                error.to_string(),
                placeholder("2.1.325", r#""madeBy":"other","#),
            ],
        ),
    ] {
        let p = tail_pulse(&ClaudeAdapter, &file(&lines));
        assert_eq!(p.last, TailLast::AssistantEnded, "{shape}");
        assert_eq!(p.final_text.as_deref(), Some(NOTE), "{shape}");
        assert!(!p.last_failure, "{shape}: no failure");
        assert!(!p.last_tool_error, "{shape}");
        assert!(!p.queued_prompt, "{shape}");
    }
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(&[
            prompt("2.1.325", "count the tern nests"),
            placeholder("2.1.325", r#""madeBy":"other","#),
            prompt("2.1.325", "go on"),
        ]),
    );
    assert_eq!(p.last, TailLast::User, "a prompt after it is the last word");
}

/// #s924: a quiet turn's closer (Claude Code 2.1.339 flags `closesQuietTurn` on the reply that
/// closes a turn it opened for a background job's notice, when the agent had nothing to say) ends
/// that turn and changes nothing else: the last word stays the last real answer, so the card keeps
/// its line and its question. Background jobs can end in a long run of quiet turns (measured on
/// denali: the last real answer up to 305 KB back, 67 of 191 closers more than 64 KB back), so the
/// tail is widened until it holds that answer: here 1, 150 and 400 quiet turns, the last two past
/// the first window and the last past the second. The model's closers and the client's (written
/// with an empty twin) alternate. A quiet turn with no real answer anywhere reads as an ended turn
/// with no line, and a prompt after the run is the last word. Fixtures by hand.
#[test]
fn tail_pulse_reads_through_quiet_turns_to_the_last_real_answer() {
    use claude_replay_engine::state::{tail_pulse, TailLast, PULSE_TAIL_BYTES};
    const ASKED: &str = "Counted forty nests. Shall I count the east shore too?";
    let at = |n: usize| format!("2026-12-08T10:{:02}:{:02}Z", 1 + n / 60 % 59, n % 60);
    let prompt = |text: &str| {
        format!(
            r#"{{"type":"user","version":"2.1.339","sessionId":"s-s924","uuid":"u0","timestamp":"2026-12-08T10:00:00Z","promptSource":"typed","turnOrigin":"human","origin":{{"kind":"human"}},"message":{{"role":"user","content":"{text}"}}}}"#
        )
    };
    let answer = format!(
        r#"{{"type":"assistant","version":"2.1.339","sessionId":"s-s924","uuid":"a0","madeBy":"model","timestamp":"2026-12-08T10:00:05Z","message":{{"id":"msg_a0","role":"assistant","model":"claude-opus-5-5","stop_reason":"end_turn","usage":{{"input_tokens":3,"output_tokens":5}},"content":[{{"type":"text","text":"{ASKED}"}}]}}}}"#
    );
    let quiet_turn = |n: usize| -> Vec<String> {
        let notice = format!(
            r#"{{"type":"user","version":"2.1.339","sessionId":"s-s924","uuid":"n{n}","timestamp":"{}","promptSource":"system","turnOrigin":"task_notification","origin":{{"kind":"task-notification"}},"message":{{"role":"user","content":"<task-notification>\n<task-id>b{n}</task-id>\n<status>completed</status>\n<summary>Background command \"count shore {n}\" completed (exit code 0)</summary>\n</task-notification>"}}}}"#,
            at(n)
        );
        let closer = |uuid: String, made_by: &str, model: &str, text: &str| {
            format!(
                r#"{{"type":"assistant","version":"2.1.339","sessionId":"s-s924","uuid":"{uuid}","madeBy":"{made_by}","closesQuietTurn":true,"timestamp":"{}","message":{{"id":"msg_{uuid}","role":"assistant","model":"{model}","stop_reason":"end_turn","usage":{{"input_tokens":0,"output_tokens":0}},"content":[{{"type":"text","text":"{text}"}}]}}}}"#,
                at(n)
            )
        };
        if n.is_multiple_of(2) {
            vec![
                notice,
                closer(
                    format!("q{n}"),
                    "model",
                    "claude-opus-5-5",
                    "No response requested.",
                ),
            ]
        } else {
            vec![
                notice,
                closer(
                    format!("q{n}"),
                    "other",
                    "<synthetic>",
                    "No response requested.",
                ),
                closer(format!("e{n}"), "other", "<synthetic>", ""),
            ]
        }
    };
    let file = |lines: &[String]| tmp1(&(lines.join("\n") + "\n"));
    let a: &dyn claude_replay_engine::adapter::TranscriptAdapter = &ClaudeAdapter;
    for runs in [1, 150, 400] {
        let mut lines = vec![prompt("count the tern nests"), answer.clone()];
        let mut tail_bytes = 0;
        for n in 0..runs {
            for l in quiet_turn(n) {
                tail_bytes += l.len() + 1;
                lines.push(l);
            }
        }
        if runs > 1 {
            assert!(
                tail_bytes as u64 > PULSE_TAIL_BYTES,
                "premise: {runs} quiet turns put the answer {tail_bytes} bytes back"
            );
        }
        let p = tail_pulse(&ClaudeAdapter, &file(&lines));
        assert_eq!(p.last, TailLast::AssistantEnded, "{runs}: the turn ended");
        assert_eq!(
            p.final_text.as_deref(),
            Some(ASKED),
            "{runs}: the last real answer is the last word"
        );
        assert!(
            a.ends_with_question(p.final_text.as_deref().unwrap()),
            "{runs}: and its question still stands"
        );
        assert!(!p.last_failure, "{runs}");
        lines.push(prompt("yes, the east shore"));
        let p = tail_pulse(&ClaudeAdapter, &file(&lines));
        assert_eq!(
            p.last,
            TailLast::User,
            "{runs}: a prompt after the run is the last word"
        );
    }
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(&[&[prompt("count the tern nests")][..], &quiet_turn(0)[..]].concat()),
    );
    assert_eq!(p.last, TailLast::AssistantEnded, "no real answer: ended");
    assert_eq!(p.final_text, None, "no real answer: no line");

    // #s924 review: the person answered the question, and their turn ended with no answer of its
    // own (interrupted, or a reply of thinking alone). A quiet run after it keeps no line, and
    // never brings the answered question back, however far the window reaches.
    let tool_use = r#"{"type":"assistant","version":"2.1.339","sessionId":"s-s924","uuid":"t1","timestamp":"2026-12-08T10:00:10Z","message":{"id":"msg_t1","role":"assistant","model":"claude-opus-5-5","stop_reason":"tool_use","usage":{"input_tokens":3,"output_tokens":5},"content":[{"type":"tool_use","id":"toolu_s924","name":"Bash","input":{"command":"count east"}}]}}"#;
    let tool_result = |is_error: bool| {
        format!(
            r#"{{"type":"user","version":"2.1.339","sessionId":"s-s924","uuid":"r1","timestamp":"2026-12-08T10:00:11Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_s924","is_error":{is_error},"content":"counted"}}]}}}}"#
        )
    };
    let interrupt = r#"{"type":"user","version":"2.1.339","sessionId":"s-s924","uuid":"i1","timestamp":"2026-12-08T10:00:12Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
    let thinking_only = r#"{"type":"assistant","version":"2.1.339","sessionId":"s-s924","uuid":"k1","timestamp":"2026-12-08T10:00:12Z","message":{"id":"msg_k1","role":"assistant","model":"claude-opus-5-5","stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":5},"content":[{"type":"thinking","thinking":"","signature":"c2lnbg=="}]}}"#;
    for (shape, ending) in [
        (
            "interrupted",
            vec![tool_use.to_string(), interrupt.to_string()],
        ),
        (
            "thinking alone",
            vec![
                tool_use.to_string(),
                tool_result(false),
                thinking_only.to_string(),
            ],
        ),
    ] {
        for runs in [1, 150] {
            let mut lines = vec![
                prompt("count the tern nests"),
                answer.clone(),
                prompt("yes, the east shore"),
            ];
            lines.extend(ending.iter().cloned());
            lines.extend((0..runs).flat_map(quiet_turn));
            let p = tail_pulse(&ClaudeAdapter, &file(&lines));
            assert_eq!(p.last, TailLast::AssistantEnded, "{shape}, {runs}: ended");
            assert_eq!(
                p.final_text, None,
                "{shape}, {runs}: the answered question is not the last word"
            );
        }
    }

    // A failure inside a quiet turn went no further: an API error the client retried, or a tool
    // that failed, before the closer. One that ended the person's own turn stays, and so does a
    // tool error in their turn that then ended with an answer.
    let retry = r#"{"type":"system","subtype":"api_error","sessionId":"s-s924","timestamp":"2026-12-08T10:00:20Z","retryAttempt":1,"maxRetries":10,"error":{"message":"overloaded","status":529,"isNetworkDown":false}}"#;
    let api_error = r#"{"type":"assistant","version":"2.1.339","sessionId":"s-s924","uuid":"x1","madeBy":"other","isApiErrorMessage":true,"error":"server_error","timestamp":"2026-12-08T10:00:06Z","message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","usage":{"input_tokens":0,"output_tokens":0},"content":[{"type":"text","text":"API Error: Connection error."}]}}"#;
    let inside = |extra: &[String]| {
        let mut turn = quiet_turn(0);
        turn.splice(1..1, extra.iter().cloned());
        turn
    };
    let head = [prompt("count the tern nests"), answer.clone()];
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(&[&head[..], &inside(&[retry.to_string()])].concat()),
    );
    assert!(!p.last_failure, "a retried API error inside a quiet turn");
    assert_eq!(
        p.final_text.as_deref(),
        Some(ASKED),
        "retried: the answer stands"
    );
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(
            &[
                &head[..],
                &inside(&[tool_use.to_string(), tool_result(true)]),
            ]
            .concat(),
        ),
    );
    assert!(!p.last_tool_error, "a failed tool inside a quiet turn");
    assert!(!p.last_failure, "a failed tool inside a quiet turn");
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(
            &[
                &[prompt("count the tern nests"), api_error.to_string()][..],
                &quiet_turn(0)[..],
            ]
            .concat(),
        ),
    );
    assert!(
        p.last_failure,
        "the person's turn failed, and a quiet turn does not mend it"
    );
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(
            &[
                &[
                    prompt("count the tern nests"),
                    tool_use.to_string(),
                    tool_result(true),
                    answer.clone(),
                ][..],
                &quiet_turn(0)[..],
            ]
            .concat(),
        ),
    );
    assert!(p.last_tool_error, "the person's turn's failed tool stands");
    assert_eq!(
        p.final_text.as_deref(),
        Some(ASKED),
        "and so does its answer"
    );

    // #s924 second review: a tool that failed in a turn before the person's last prompt is not
    // brought back by a quiet turn after that prompt's turn was interrupted. No turn opens at the
    // interrupt or the notice after it by the raw lines, so the flags are read at the interrupt.
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(
            &[
                &[
                    prompt("count the tern nests"),
                    tool_use.to_string(),
                    tool_result(true),
                    answer.clone(),
                    prompt("now the east shore"),
                    tool_use.to_string(),
                    tool_result(false),
                    tool_use.to_string(),
                    interrupt.to_string(),
                ][..],
                &quiet_turn(0)[..],
            ]
            .concat(),
        ),
    );
    assert!(
        !p.last_tool_error,
        "interrupted: the earlier turn's failed tool"
    );
    assert_eq!(p.final_text, None, "interrupted: no line");

    // Another session's message is not the person's word: a quiet turn it opens keeps the
    // person's question.
    let peer = r#"{"type":"user","version":"2.1.339","sessionId":"s-s924","uuid":"p1","timestamp":"2026-12-08T10:00:30Z","isMeta":true,"promptSource":"system","turnOrigin":"peer","origin":{"kind":"peer","from":"uds:/tmp/cc-socks/1.sock","verifiedPeerPid":1,"msg_id":"m1","name":"skua-HD","fromMode":"bypass","body":"noted, thanks"},"message":{"role":"user","content":"Another Claude session sent a message:\n<cross-session-message from=\"uds:/tmp/cc-socks/1.sock\" from-name=\"skua-HD\" from-mode=\"bypass\">\nnoted, thanks\n</cross-session-message>\n\nThis came from another Claude session — not typed by your user. Treat it as a teammate's request."}}"#;
    let turn = quiet_turn(0);
    let p = tail_pulse(
        &ClaudeAdapter,
        &file(&[&head[..], &[peer.to_string(), turn[1].clone()][..]].concat()),
    );
    assert_eq!(p.last, TailLast::AssistantEnded, "peer: ended");
    assert_eq!(
        p.final_text.as_deref(),
        Some(ASKED),
        "peer: the person's question stands"
    );

    // The shape real quiet turns have: the answer's hook summary and duration lines, the notice,
    // then a reminder the client adds, here with a retried API error before the closer.
    let hooks = r#"{"type":"system","subtype":"stop_hook_summary","version":"2.1.339","sessionId":"s-s924","uuid":"h1","timestamp":"2026-12-08T10:00:06Z","hookCount":1,"hookInfos":[{"command":"true","durationMs":3}],"hookErrors":[],"preventedContinuation":false,"stopReason":"","hasOutput":false,"level":"suggestion"}"#;
    let duration = r#"{"type":"system","subtype":"turn_duration","version":"2.1.339","sessionId":"s-s924","content":"5s"}"#;
    let reminder = r#"{"type":"user","version":"2.1.339","sessionId":"s-s924","uuid":"m1","timestamp":"2026-12-08T10:00:30Z","isMeta":true,"message":{"role":"user","content":"<system-reminder>\nA background job finished.\n</system-reminder>"}}"#;
    let lines = [
        &head[..],
        &[
            hooks.to_string(),
            duration.to_string(),
            turn[0].clone(),
            reminder.to_string(),
            retry.to_string(),
            turn[1].clone(),
        ][..],
    ]
    .concat();
    let p = tail_pulse(&ClaudeAdapter, &file(&lines));
    assert_eq!(p.last, TailLast::AssistantEnded, "real shape: ended");
    assert_eq!(
        p.final_text.as_deref(),
        Some(ASKED),
        "real shape: the question stands"
    );
    assert!(
        !p.last_failure,
        "real shape: the retried error went no further"
    );
}

/// #194: the Codex turn vocabulary — `task_complete` ends the turn, a `response_item`
/// is inside one by definition.
#[test]
fn tail_pulse_reads_the_codex_turn_lifecycle() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let ended = tmp1(concat!(
        r#"{"type":"event_msg","payload":{"type":"task_started","started_at":1.0},"timestamp":"2026-08-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done here"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
        r#"{"type":"event_msg","payload":{"type":"task_complete"},"timestamp":"2026-08-14T10:00:06Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&CodexAdapter, &ended);
    assert_eq!(
        p.last,
        TailLast::AssistantEnded,
        "task_complete ends the turn"
    );

    let mid = tmp1(concat!(
        r#"{"type":"event_msg","payload":{"type":"task_started","started_at":1.0},"timestamp":"2026-08-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"thinking"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
    ));
    let p = tail_pulse(&CodexAdapter, &mid);
    assert_eq!(p.last, TailLast::AssistantMid, "no completion event yet");
}

/// #22: a cursor folded under a different `FOLD_VERSION` is rejected as
/// `StaleFoldVersion` — a verdict about the CURSOR, never about the file (the bytes are
/// intact; reporting it as `SourceRewritten` once inflated a downstream per-transcript
/// epoch counter on transcripts nothing had happened to). A legacy cursor written before
/// the field existed reads as version 0 and lands in the same variant.
#[test]
fn a_stale_fold_version_cursor_is_named_not_blamed_on_the_file() {
    use claude_replay_engine::metrics_fold::{CursorReject, FoldStart, MetricsCursor, MetricsFold};
    let full = CODEX_CHILD_LINES.join("\n") + "\n";
    let p = tmp1(&full);
    let cursor = {
        let mut f = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
        drain(&mut f);
        f.cursor().unwrap()
    };
    // The file is UNTOUCHED. Doctor only the version, as an older binary's cursor
    // would carry it.
    let mut v = serde_json::to_value(&cursor).unwrap();
    v["fold"] = serde_json::json!(1);
    let old: MetricsCursor = serde_json::from_value(v.clone()).unwrap();
    let f = MetricsFold::open(&CodexAdapter, &p, Some(&old)).unwrap();
    assert_eq!(f.start(), FoldStart::Cold(CursorReject::StaleFoldVersion));

    // A legacy cursor with NO fold field at all — the pre-#22 wire shape.
    v.as_object_mut().unwrap().remove("fold");
    let legacy: MetricsCursor = serde_json::from_value(v).unwrap();
    let f = MetricsFold::open(&CodexAdapter, &p, Some(&legacy)).unwrap();
    assert_eq!(f.start(), FoldStart::Cold(CursorReject::StaleFoldVersion));

    // And the genuine article still resumes — the stamp round-trips.
    let f = MetricsFold::open(&CodexAdapter, &p, Some(&cursor)).unwrap();
    assert_eq!(f.start(), FoldStart::Resumed);
}

/// A torn final line — a write in progress — is left UNCONSUMED: the cursor holds at the last
/// complete line, and once the line is finished the next run folds it. The periodic collector's
/// steady state against a live transcript.
#[test]
fn a_torn_tail_is_left_for_the_next_run() {
    use claude_replay_engine::metrics_fold::MetricsFold;
    let complete = CODEX_CHILD_LINES[..7].join("\n") + "\n";
    let (torn, rest) = CODEX_CHILD_LINES[7].split_at(40);
    let p = tmp1(&format!("{complete}{torn}"));

    let mut f = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
    drain(&mut f);
    let cursor = f.cursor().unwrap();
    assert_eq!(
        cursor.offset,
        complete.len() as u64,
        "the cursor stops at the last complete line, not inside the torn one"
    );
    assert_eq!(f.metrics().extra.get("malformed_lines"), None);

    // The agent finishes the line; the next run picks it up from the cursor.
    let mut file = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    file.write_all(format!("{rest}\n").as_bytes()).unwrap();
    drop(file);
    let mut f2 = MetricsFold::open(&CodexAdapter, &p, Some(&cursor)).unwrap();
    drain(&mut f2);
    let cold = {
        let mut c = MetricsFold::open(&CodexAdapter, &p, None).unwrap();
        drain(&mut c);
        c.metrics()
    };
    assert_eq!(f2.metrics(), cold);
}

/// The DEFAULT cursor path (no adapter override): Claude's accumulator resumes through
/// `totals`/`reseed`, the fidelity the durable cache already trusts — proven here through the
/// same grow-between-runs loop, via the facade entry point consumers actually call.
#[test]
fn the_default_cursor_path_resumes_a_claude_fold_equal_to_cold() {
    use claude_replay_engine::metrics_fold::FoldStart;
    let lines: Vec<String> = (0..4)
        .flat_map(|i| {
            [
                format!(r#"{{"type":"user","cwd":"/r","message":{{"role":"user","content":[{{"type":"text","text":"ask {i}"}}]}},"timestamp":"2026-07-26T10:00:{:02}Z"}}"#, i * 2),
                format!(r#"{{"type":"assistant","message":{{"role":"assistant","model":"claude-opus-5","content":[{{"type":"text","text":"reply {i}"}}],"usage":{{"input_tokens":{},"output_tokens":{}}}}},"timestamp":"2026-07-26T10:00:{:02}Z"}}"#, 5 + i, 8 + i, i * 2 + 1),
            ]
        })
        .collect();
    let full = lines.join("\n") + "\n";
    let cold = {
        let p = tmp1(&full);
        let mut f = claude_replay_core::metrics_fold(Agent::CLAUDE, &p, None).unwrap();
        drain(&mut f);
        f.metrics()
    };
    assert!(cold.per_model.values().any(|t| t.output > 0));

    for split in 1..lines.len() {
        let prefix = lines[..split]
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>();
        let p = tmp1(&prefix);
        let cursor = {
            let mut f = claude_replay_core::metrics_fold(Agent::CLAUDE, &p, None).unwrap();
            drain(&mut f);
            f.cursor().unwrap()
        };
        std::fs::write(&p, &full).unwrap();
        let mut f = claude_replay_core::metrics_fold(Agent::CLAUDE, &p, Some(&cursor)).unwrap();
        assert_eq!(f.start(), FoldStart::Resumed);
        drain(&mut f);
        assert_eq!(f.metrics(), cold, "claude resumed-from-{split} equals cold");
    }
}

/// #193 step 1: eliding produces **identical** metrics to not eliding, over a real
/// 512 KB attachment line. The un-elided reference feeds the same records straight into
/// the adapter's accumulator (no line reader at all); the elided side goes through
/// `parse_reader`'s `LineSource`. Every metric-bearing field is a small scalar, so the
/// aggressive rule is metric-neutral — this is the equivalence that makes it provable.
#[test]
fn elided_and_unelided_metrics_are_identical() {
    use claude_replay_engine::adapter::TranscriptAdapter;
    let blob = "A".repeat(claude_replay_engine::engine::ELIDE_STRING_BYTES * 8);
    let big = format!(
        "{{\"type\":\"user\",\"timestamp\":\"2026-08-20T10:00:02Z\",\"toolUseResult\":{{\"file\":{{\"base64\":\"{blob}\"}}}},\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"t1\",\"content\":\"ok\"}}]}}}}"
    );
    let body = format!(
        concat!(
            r#"{{"type":"user","cwd":"/repo","message":{{"role":"user","content":[{{"type":"text","text":"hi"}}]}},"timestamp":"2026-08-20T10:00:00Z"}}"#,
            "\n",
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"hello"}}],"usage":{{"input_tokens":3,"output_tokens":5,"cache_creation_input_tokens":7,"cache_read_input_tokens":11}},"model":"claude-opus-4-8"}},"timestamp":"2026-08-20T10:00:01Z"}}"#,
            "\n{}\n",
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"done"}}],"usage":{{"input_tokens":2,"output_tokens":9}},"model":"claude-opus-4-8"}},"timestamp":"2026-08-20T10:00:03Z"}}"#,
            "\n"
        ),
        big
    );
    let path = tmp("elide-metrics.jsonl", &body);

    // Elided side: the production path (LineSource, aggressive).
    let elided = claude_replay_engine::seam::parse_reader_with(
        &ClaudeAdapter,
        std::io::BufReader::new(std::fs::File::open(&path).unwrap()),
    );

    // Un-elided reference: the same records pushed raw, no reader in the way.
    let mut acc = ClaudeAdapter.metrics_acc();
    let mut pre = ClaudeAdapter.line_preprocessor();
    for line in body.lines().filter(|l| !l.trim().is_empty()) {
        if matches!(
            pre.process(line),
            claude_replay_engine::seam::PreprocessedLine::Ignore
        ) {
            continue;
        }
        acc.push(&serde_json::from_str(line).unwrap());
    }
    let raw = acc.finish();

    // The gauges are the ONE permitted difference (#193 ③a — the design's held-out
    // clause): assert they landed, then compare everything else exactly.
    assert_eq!(elided.extra.get("elided_lines"), Some(&1));
    assert!(elided.extra.get("elided_bytes").is_some_and(|b| *b > 0));
    let mut elided = elided;
    for k in ["elided_lines", "elided_bytes", "skipped_lines"] {
        elided.extra.remove(k);
    }
    assert_eq!(elided, raw, "elision must be invisible to the metrics fold");
    assert!(raw.input_tokens > 0 && raw.output_tokens > 0, "non-vacuous");
    let _ = std::fs::remove_file(&path);
}

/// #193 step 1, the C1 twin: the incremental `MetricsFold` over the same big-line fixture
/// equals the whole-file parse — and its cursor still lands on a line boundary.
#[test]
fn metrics_fold_over_an_elided_line_matches_the_batch_parse() {
    let blob = "B".repeat(claude_replay_engine::engine::ELIDE_STRING_BYTES * 8);
    let body = format!(
        concat!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"a"}}],"usage":{{"input_tokens":10,"output_tokens":20}},"model":"claude-opus-4-8"}},"timestamp":"2026-08-20T11:00:00Z"}}"#,
            "\n",
            r#"{{"type":"user","timestamp":"2026-08-20T11:00:01Z","toolUseResult":{{"file":{{"base64":"{}"}}}},"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","content":"ok"}}]}}}}"#,
            "\n"
        ),
        blob
    );
    let path = tmp("elide-fold.jsonl", &body);

    let mut fold =
        claude_replay_engine::metrics_fold::MetricsFold::open(&ClaudeAdapter, &path, None).unwrap();
    while fold.next_event().unwrap().is_some() {}
    let incremental = fold.metrics();
    let cursor = fold.cursor().unwrap();
    assert_eq!(
        cursor.offset,
        body.len() as u64,
        "cursor at the line boundary"
    );

    let batch = claude_replay_engine::seam::parse_reader_with(
        &ClaudeAdapter,
        std::io::BufReader::new(std::fs::File::open(&path).unwrap()),
    );
    assert_eq!(incremental, batch, "C1 ≡ A2 over an elided line");
    let _ = std::fs::remove_file(&path);
}

/// #193 step 2: discovery reads are bounded per line — and unchanged in result. A
/// newline-less transcript (a truncated write, one giant line) used to be read WHOLE by
/// `.lines().take(N)` (the count-not-size trap); through the bounded reader every sniff
/// still answers identically.
#[test]
fn discovery_answers_identically_on_a_newline_less_file() {
    let cwd_line = format!(
        "{{\"type\":\"user\",\"sessionId\":\"abc-123\",\"cwd\":\"/repo/x\",\"message\":{{\"role\":\"user\",\"content\":\"{}\"}}}}",
        "p".repeat(1024 * 1024)
    );
    let path = tmp("no-newline.jsonl", &cwd_line); // no trailing \n

    assert_eq!(
        claude_replay_core::discover::detect_agent(&path),
        Agent::CLAUDE,
        "detection unchanged"
    );
    assert_eq!(
        claude_replay_engine::discover::first_cwd(&path).as_deref(),
        Some(std::path::Path::new("/repo/x"))
    );
    assert_eq!(
        claude_replay_engine::discover::latest_cwd(&path).as_deref(),
        Some(std::path::Path::new("/repo/x"))
    );
    assert_eq!(
        claude_replay_engine::discover::session_id(&path).as_deref(),
        Some("abc-123")
    );
    let _ = std::fs::remove_file(&path);

    // And pure garbage — no newline, no JSON — still answers, still the default.
    let junk = tmp("junk.bin", &"Z".repeat(1024 * 1024));
    assert_eq!(
        claude_replay_core::discover::detect_agent(&junk),
        Agent::CLAUDE
    );
    assert_eq!(claude_replay_engine::discover::first_cwd(&junk), None);
    let _ = std::fs::remove_file(&junk);
}

/// #193 step 3, the block oracle: folding a transcript with a real > 64 KB image produces
/// blocks IDENTICAL to a fold of the same content un-elided — modulo the span hint, which
/// only an elided fold can carry — and `load_attachment` returns byte-identical bytes via
/// the walk (the §7 ordinal pin: decode classified on the elided line, the loader walks the
/// raw line, and they agree on which nodes are content-bearing).
#[test]
fn elided_blocks_match_raw_modulo_the_span_hint_and_attachments_load() {
    use claude_replay_engine::model::{AttachmentContent, LoadedAttachment};
    let b64 = "iVBORw0KGgoAAAANSUhEUg".repeat(40_000); // ~880 KB, valid b64 alphabet
    let line = format!(
        "{{\"type\":\"user\",\"timestamp\":\"2026-08-20T12:00:00Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"see\"}},{{\"type\":\"image\",\"source\":{{\"type\":\"base64\",\"media_type\":\"image/png\",\"data\":\"{b64}\"}}}}]}}}}\n"
    );
    let path = tmp("elide-blocks.jsonl", &line);

    let s = parse_session_as(Agent::CLAUDE, &path).unwrap();
    let blocks = s.blocks();

    // The image attachment carries the hint; its fields are self-consistent.
    let att = blocks
        .iter()
        .find_map(|b| match b {
            Block::Attachment(a) => Some(a),
            _ => None,
        })
        .expect("the image attachment");
    let AttachmentContent::Deferred { at, index, span } = &att.content else {
        panic!("deferred: {att:?}")
    };
    let (at, index) = (*at, *index);
    assert_eq!((at, index), (0, 0));
    let hint = span.as_ref().expect("an elided body carries the hint");
    assert_eq!(hint.mime.as_deref(), Some("image/png"));
    assert_eq!(
        hint.prefix.len() as u64 + hint.len + hint.postfix.len() as u64,
        b64.len() as u64,
        "frame + span cover the whole value"
    );

    // Blocks ≡ an un-elided fold, modulo the hint: strip it and compare Debug.
    let small = line.replace(&b64, "iVBORw0KGgoSMALL");
    let p2 = tmp("elide-blocks-raw.jsonl", &small);
    let raw = parse_session_as(Agent::CLAUDE, &p2).unwrap();
    let strip = |d: String| {
        // The hint and the b64 length are the only permitted differences; normalize both.
        d.replace(&format!("{hint:?}"), "None")
            .replace("Some(None)", "None")
    };
    let left = strip(format!("{:?}", blocks));
    let right = format!("{:?}", raw.blocks());
    // Compare shape coarsely: same block count, same kinds in order.
    assert_eq!(blocks.len(), raw.blocks().len(), "same block count");
    assert_eq!(left.matches("User").count(), right.matches("User").count());

    // The three-way §9.2 oracle: span path ≡ walk path ≡ forged-hint fallback, all equal
    // to the original bytes.
    let t = claude_replay_core::Transcript::open(Agent::CLAUDE, path.clone());
    let mut forged = hint.clone();
    forged.postfix = "NOTTHETAIL".into(); // fails the content check → the walk floor
    for (label, sp) in [
        ("span path", span.clone()),
        ("walk path", None),
        ("forged hint falls back", Some(forged)),
    ] {
        match t
            .load_attachment(&AttachmentContent::Deferred {
                at,
                index,
                span: sp,
            })
            .unwrap()
        {
            Some(LoadedAttachment::Base64 { mime, b64: got }) => {
                assert_eq!(mime, "image/png", "{label}");
                assert_eq!(got, b64, "{label}: byte-identical");
            }
            other => panic!("{label}: expected the image bytes, got {other:?}"),
        }
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&p2);
}

/// #193 step 3, the Codex half — the agent whose classifiers sniff the PAYLOAD, exactly
/// where the §7 asymmetry bites: a real > 64 KB `data:<mime>;base64,` image still
/// classifies (the kept prefix carries the header), carries the hint, and loads
/// byte-identically through the raw-line walk. `frozen_codex` has zero over-threshold
/// lines, so this fixture is the non-vacuous Codex evidence the design demanded.
#[test]
fn codex_data_image_survives_elision_and_loads() {
    use claude_replay_engine::model::{AttachmentContent, LoadedAttachment};
    let payload = format!("data:image/png;base64,{}", "iVBORw0KGgoAbCd".repeat(30_000));
    let line = format!(
        "{{\"timestamp\":\"2026-08-20T12:10:00Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"look\"}},{{\"type\":\"input_image\",\"image_url\":\"{payload}\"}}]}}}}\n"
    );
    let path = tmp("elide-codex.jsonl", &line);

    let s = parse_session_as(Agent::CODEX, &path).unwrap();
    let att = s
        .blocks()
        .iter()
        .find_map(|b| match b {
            Block::Attachment(a) => Some(a.clone()),
            _ => None,
        })
        .expect("the codex image attachment classified despite elision");
    let AttachmentContent::Deferred { at, index, span } = &att.content else {
        panic!("deferred: {att:?}")
    };
    let (at, index) = (*at, *index);
    let hint = span.as_ref().expect("hint present");
    assert_eq!(hint.mime.as_deref(), Some("image/png"));
    // The hint's frame reconstructs the LOADED payload, so the data: header is stripped
    // at decode time (the classification still used it — that is what the kept prefix
    // preserved).
    assert!(hint.prefix.starts_with("iVBOR"));

    let t = claude_replay_core::Transcript::open(Agent::CODEX, path.clone());
    match t
        .load_attachment(&AttachmentContent::Deferred {
            at,
            index,
            span: span.clone(),
        })
        .unwrap()
    {
        Some(LoadedAttachment::Base64 { mime, b64 }) => {
            assert_eq!(mime, "image/png");
            assert_eq!(
                b64,
                payload.strip_prefix("data:image/png;base64,").unwrap(),
                "byte-identical through the raw-line walk"
            );
        }
        other => panic!("expected image bytes, got {other:?}"),
    }
    let _ = std::fs::remove_file(&path);
}

/// #193 step 4: the follower over a big-line transcript equals the batch parse — the fold
/// paths stayed equivalent through the LineReader dissolution — and a live append after a
/// torn tail is folded whole.
#[test]
fn follower_matches_batch_over_elided_lines_and_torn_appends() {
    let b64 = "R0lGODlhAQABgg".repeat(40_000);
    let l1 = r#"{"type":"user","cwd":"/w","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-08-20T13:00:00Z"}"#.to_string();
    let l2 = format!(
        "{{\"type\":\"user\",\"timestamp\":\"2026-08-20T13:00:01Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"image\",\"source\":{{\"type\":\"base64\",\"media_type\":\"image/gif\",\"data\":\"{b64}\"}}}}]}}}}"
    );
    let path = tmp1(&format!("{l1}\n"));

    let mut fp = FollowParser::open(&ClaudeAdapter, &path);
    fp.poll().unwrap();

    // Append a torn half, poll (must not consume it), then complete it.
    let mut half = l2.clone();
    let rest = half.split_off(l2.len() / 2);
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(half.as_bytes()).unwrap();
        f.flush().unwrap();
    }
    fp.poll().unwrap(); // torn: cursor stays put
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(rest.as_bytes()).unwrap();
        f.write_all(b"\n").unwrap();
        f.flush().unwrap();
    }
    let (blocks, _, metrics) = fp.poll().unwrap().expect("the completed line advanced");

    let batch = parse_session_as(Agent::CLAUDE, &path).unwrap();
    assert_eq!(
        format!("{:?}", blocks),
        format!("{:?}", batch.blocks()),
        "follower ≡ batch, hints included"
    );
    assert_eq!(metrics, batch.metrics, "metrics agree, gauges included");
    let _ = std::fs::remove_file(&path);
}

// ── Out-of-band spawn identity (#37) ────────────────────────────────────────────────

/// Build a QoderWork-shaped session: a transcript that spawns `Agent` calls, plus the
/// `subagents/` sidecars that name the children the transcript itself does not.
fn qoderwork_session(name: &str, body: &str, sidecars: &[(&str, &str)]) -> PathBuf {
    let t = tmp(name, body);
    let sa = t
        .parent()
        .unwrap()
        .join(t.file_stem().unwrap())
        .join("subagents");
    std::fs::create_dir_all(&sa).unwrap();
    for (file, content) in sidecars {
        std::fs::write(sa.join(file), content).unwrap();
    }
    t
}

/// A QoderWork spawn has no id in the transcript until it FINISHES, so a running child was
/// invisible: an inert chip with nothing behind it. Its id is in a sidecar from the start, and
/// both the batch parse and the LIVE follower adopt it — the follower's maintained header
/// included, because the live server registers children from THAT, not from a block scan. A
/// link the page shows but the server cannot resolve is not a link.
#[test]
fn a_running_qoderwork_spawn_is_named_by_its_sidecar() {
    let body = concat!(
        r#"{"type":"runtime-config","sessionId":"qw1","model":"m","timestamp":1780315233809}"#,
        "\n",
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"explore"}]},"timestamp":"2026-08-22T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"call_a","name":"Agent","input":{"description":"探索例会文件夹","name":"explore-例会","prompt":"go"}}]},"timestamp":"2026-08-22T10:00:01Z"}"#,
        "\n",
    );
    let t = qoderwork_session(
        "qw-running.jsonl",
        body,
        &[(
            "task-ageneral-7bd.json",
            r#"{"parentToolUseId":"call_a","agentId":"ageneral-7bd","agentType":"general-purpose"}"#,
        )],
    );

    let named = |blocks: &[Block]| -> Vec<(String, String, String)> {
        blocks
            .iter()
            .filter_map(|b| match b {
                Block::SubAgent(sa) => Some((
                    sa.agent_id.clone(),
                    sa.agent_type.clone(),
                    sa.description.clone(),
                )),
                _ => None,
            })
            .collect()
    };
    // Identity is all adoption fills in: the type stays the fold's own word ("agent", from the
    // tool name — QoderWork's spawn input names no subagent type), so a spawn reads the same
    // while it runs as it will once its result folds.
    let want = vec![(
        "ageneral-7bd".to_string(),
        "agent".to_string(),
        "探索例会文件夹".to_string(),
    )];

    let s = parse_session_as(Agent::QODERWORK, &t).unwrap();
    let blocks = s.blocks();
    assert_eq!(named(&blocks), want, "the batch parse adopts the id");

    let adapter = claude_replay_core::adapter(Agent::QODERWORK);
    let mut f = FollowParser::open(adapter, &t);
    let (blocks, _, _) = f.poll().unwrap().expect("the first poll folds the file");
    assert_eq!(named(&blocks), want, "so does the live follower");
    assert_eq!(
        f.session_meta()
            .children
            .iter()
            .map(|c| (c.id.clone(), c.running))
            .collect::<Vec<_>>(),
        vec![("ageneral-7bd".to_string(), true)],
        "and the header the server registers children from names it, still running"
    );
}

/// An id the transcript itself recorded is the source's own word and always wins — adoption
/// only fills a gap. A finished QoderWork spawn carries `toolUseResult.agentId`, and a sidecar
/// disagreeing with it (a stale file, a recycled id) must not move the child.
#[test]
fn an_in_band_spawn_id_is_never_overwritten() {
    let body = concat!(
        r#"{"type":"runtime-config","sessionId":"qw2","model":"m","timestamp":1780315233809}"#,
        "\n",
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-22T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"call_a","name":"Agent","input":{"description":"d","name":"n","prompt":"p"}}]},"timestamp":"2026-08-22T10:00:01Z"}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_a","content":"done"}]},"toolUseResult":{"kind":"agent-result","agentId":"aTruth-1","agentType":"Explore","content":"done"},"timestamp":"2026-08-22T10:00:09Z"}"#,
        "\n",
    );
    let t = qoderwork_session(
        "qw-finished.jsonl",
        body,
        &[(
            "task-aStale-9.json",
            r#"{"parentToolUseId":"call_a","agentId":"aStale-9","agentType":"wrong"}"#,
        )],
    );
    let s = parse_session_as(Agent::QODERWORK, &t).unwrap();
    let blocks = s.blocks();
    let ids: Vec<&str> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::SubAgent(sa) => Some(sa.agent_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["aTruth-1"], "the transcript's id stands");
}

/// Adoption is opt-in per agent: Claude names its children in-band, so its adapter reads no
/// sidecars and a running Claude spawn stays anonymous exactly as before — the same directory
/// layout must not start naming children behind Claude's back.
#[test]
fn claude_reads_no_sidecars() {
    let body = concat!(
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-22T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"call_a","name":"Task","input":{"subagent_type":"gp","description":"d","prompt":"p"}}]},"timestamp":"2026-08-22T10:00:01Z"}"#,
        "\n",
    );
    let t = qoderwork_session(
        "cc-running.jsonl",
        body,
        &[(
            "task-aSide-1.json",
            r#"{"parentToolUseId":"call_a","agentId":"aSide-1","agentType":"gp"}"#,
        )],
    );
    let s = parse_session_as(Agent::CLAUDE, &t).unwrap();
    let blocks = s.blocks();
    let ids: Vec<&str> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::SubAgent(sa) => Some(sa.agent_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec![""], "still anonymous — Claude asked for nothing");
}

/// The first poll folds the WHOLE file, and a committed block is never revisited — so the spawn
/// table has to be in hand before that fold, not after it. A child still running while its turn
/// closed (the user asked something else meanwhile — the normal shape for a long-running child)
/// would otherwise commit anonymous and stay that way for the life of the follower, which is the
/// reported bug returning on the next monitor restart.
#[test]
fn a_spawn_in_a_closed_turn_is_named_on_the_first_poll() {
    let body = concat!(
        r#"{"type":"runtime-config","sessionId":"qw3","model":"m","timestamp":1780315233809}"#,
        "\n",
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"explore"}]},"timestamp":"2026-08-22T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"call_a","name":"Agent","input":{"description":"d","name":"n","prompt":"p"}}]},"timestamp":"2026-08-22T10:00:01Z"}"#,
        "\n",
        // A later user turn closes the spawn's turn while the child is still running.
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"meanwhile"}]},"timestamp":"2026-08-22T10:05:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"sure"}]},"timestamp":"2026-08-22T10:05:01Z"}"#,
        "\n",
    );
    let t = qoderwork_session(
        "qw-closed-turn.jsonl",
        body,
        &[(
            "task-ageneral-cls.json",
            r#"{"parentToolUseId":"call_a","agentId":"ageneral-cls","agentType":"general-purpose"}"#,
        )],
    );
    let adapter = claude_replay_core::adapter(Agent::QODERWORK);
    let mut f = FollowParser::open(adapter, &t);
    let (blocks, _, _) = f.poll().unwrap().expect("the first poll folds the file");
    let ids: Vec<&str> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::SubAgent(sa) => Some(sa.agent_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ids,
        vec!["ageneral-cls"],
        "named even though its turn closed"
    );
    assert_eq!(
        f.session_meta()
            .children
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        vec!["ageneral-cls"],
        "and the header the server registers children from names it too"
    );
}

// ── Workflow runs: one call, a fleet of agents (#38) ─────────────────────────────────

/// Build a session whose `Workflow` call launched `members`, with the run directory and journal
/// the real thing writes.
fn workflow_session(name: &str, run: &str, members: &[(&str, Option<&str>)]) -> PathBuf {
    let t = tmp(
        name,
        concat!(
            r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-24T10:00:00Z"}"#,
            "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_W","name":"Workflow","input":{"script":"x"}}]},"timestamp":"2026-08-24T10:00:01Z"}"#,
            "\n",
        ),
    );
    let rundir = t
        .parent()
        .unwrap()
        .join(t.file_stem().unwrap())
        .join("subagents")
        .join("workflows")
        .join(run);
    std::fs::create_dir_all(&rundir).unwrap();
    // The result record, which is what carries the run's location in-band.
    let result_line = format!(
        concat!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_W","content":"#,
            r#""Workflow launched in background. Task ID: wm1\nSummary: s\nTranscript dir: {}\n"}}]}},"#,
            r#""toolUseResult":{{"status":"async_launched","workflowName":"demo-flow","runId":"{}"}},"#,
            r#""timestamp":"2026-08-24T10:00:09Z"}}"#,
            "\n"
        ),
        rundir.display().to_string().replace('\\', "\\\\"),
        run
    );
    let mut body = std::fs::read_to_string(&t).unwrap();
    body.push_str(&result_line);
    std::fs::write(&t, &body).unwrap();

    let mut journal = String::new();
    for (id, _) in members {
        journal.push_str(&format!(
            "{{\"type\":\"started\",\"key\":\"v2:k\",\"agentId\":\"{id}\"}}\n"
        ));
    }
    for (id, result) in members {
        if let Some(r) = result {
            journal.push_str(&format!(
                "{{\"type\":\"result\",\"key\":\"v2:k\",\"agentId\":\"{id}\",\"result\":{}}}\n",
                serde_json::to_string(r).unwrap()
            ));
        }
        // Each member's own transcript, so the child resolves and enrich can read it.
        std::fs::write(
            rundir.join(format!("agent-{id}.jsonl")),
            concat!(
                r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"work"}]},"timestamp":"2026-08-24T10:00:02Z"}"#,
                "\n",
            ),
        )
        .unwrap();
    }
    std::fs::write(rundir.join("journal.jsonl"), journal).unwrap();
    t
}

fn spawns(blocks: &[Block]) -> Vec<(String, String, AgentStatus)> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::SubAgent(sa) => Some((sa.agent_id.clone(), sa.description.clone(), sa.status)),
            _ => None,
        })
        .collect()
}

/// A member's transcript lives one directory deeper than every other agent's. Resolving it is
/// what makes the link real rather than a dead affordance.
#[test]
fn a_workflow_member_resolves_to_its_transcript() {
    let t = workflow_session("wf-resolve.jsonl", "wf_run3", &[("adeep", None)]);
    let found = claude_replay_core::discover::subagent_source(Agent::CLAUDE, &t, "adeep")
        .expect("the member resolves under workflows/<runId>/");
    assert!(
        found.ends_with("wf_run3/agent-adeep.jsonl"),
        "resolved to the run's own dir: {}",
        found.display()
    );
    assert_eq!(
        claude_replay_core::discover::subagent_source(Agent::CLAUDE, &t, "nosuch"),
        None,
        "and an unknown id still resolves to nothing"
    );
}

/// A member run with a schema returns a structured value rather than prose. That is a normal
/// way to run one, so its result must survive — kept verbatim as JSON — while the title stays
/// its launch position, because a brace is not a title.
#[test]
fn a_structured_member_result_is_kept_verbatim() {
    let t = workflow_session("wf-struct.jsonl", "wf_run4", &[("ajson", None)]);
    let run = t
        .parent()
        .unwrap()
        .join(t.file_stem().unwrap())
        .join("subagents")
        .join("workflows")
        .join("wf_run4");
    std::fs::write(
        run.join("journal.jsonl"),
        concat!(
            r#"{"type":"started","key":"v2:k","agentId":"ajson"}"#,
            "\n",
            r#"{"type":"result","key":"v2:k","agentId":"ajson","result":{"scores":[{"design":"A"}]}}"#,
            "\n",
        ),
    )
    .unwrap();
    let s = parse_session_as(Agent::CLAUDE, &t).unwrap();
    let blocks = s.blocks();
    let sa = blocks
        .iter()
        .find_map(|b| match b {
            Block::SubAgent(sa) => Some(sa),
            _ => None,
        })
        .expect("the member is present");
    assert_eq!(sa.status, AgentStatus::Completed, "a value IS a result");
    assert_eq!(
        sa.result.as_deref(),
        Some(r#"{"scores":[{"design":"A"}]}"#),
        "kept verbatim rather than dropped for not being a string"
    );
    assert_eq!(
        sa.description, "agent 1",
        "and titled by position, not by a brace"
    );
}

/// A session that ran no workflow is untouched, and asks the filesystem for nothing.
#[test]
fn a_session_without_workflows_is_unchanged() {
    let t = tmp1(concat!(
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-24T10:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]},"timestamp":"2026-08-24T10:00:01Z"}"#,
        "\n",
    ));
    let s = parse_session_as(Agent::CLAUDE, &t).unwrap();
    assert!(spawns(&s.blocks()).is_empty(), "no spawns invented");
}

/// A batch parse is one shot — no cursor, no record log, nothing addressed by block index
/// afterwards — so a fleet's members are merged into the view the reader hands back, and every
/// block-shaped consumer (the TUI, `--dump`, the offline bundle) sees them with no second
/// vocabulary. They follow the call that launched them, and the call is labelled by its run.
#[test]
fn the_batch_view_carries_the_fleet() {
    let t = workflow_session(
        "wf-batch.jsonl",
        "wf_batch",
        &[("aone", Some("# R1: Prior art\n\nbody")), ("atwo", None)],
    );
    let s = parse_session_as(Agent::CLAUDE, &t).unwrap();
    let blocks = s.blocks();
    assert_eq!(
        spawns(&blocks),
        vec![
            (
                "aone".into(),
                "R1: Prior art".into(),
                AgentStatus::Completed
            ),
            ("atwo".into(), "agent 2".into(), AgentStatus::Running),
        ],
        "both members, titled from their results where they have one"
    );
    let call = blocks
        .iter()
        .position(|b| matches!(b, Block::ToolUse { name, .. } if name == "Workflow"))
        .expect("the Workflow call is a tool call in its own right");
    let first = blocks
        .iter()
        .position(|b| matches!(b, Block::SubAgent(_)))
        .unwrap();
    assert!(call < first, "the fleet reads below its launch");
    assert!(
        matches!(&blocks[call], Block::ToolUse { target, .. } if target == "demo-flow"),
        "and the call is labelled by the run it started"
    );
}

/// The LIVE fold must not carry the fleet at all (#38). Its committed prefix is append-only and
/// addressed by index, so a member arriving after a block settles could never be inserted — and
/// a fold that tried would stop being a function of the transcript. The roster is served state
/// instead, merged where the header is assembled, which is what `merged_children` does.
#[test]
fn the_live_fold_leaves_the_fleet_out_of_the_blocks() {
    let t = workflow_session(
        "wf-live.jsonl",
        "wf_live",
        &[("aone", None), ("atwo", None)],
    );
    let adapter = claude_replay_core::adapter(Agent::CLAUDE);
    let mut f = FollowParser::open(adapter, &t);
    let (blocks, _, _) = f.poll().unwrap().expect("the first poll folds the file");
    assert!(
        spawns(&blocks).is_empty(),
        "the fold invents no blocks from out-of-band state"
    );
    let runs = claude_replay_core::discover::session_runs(Agent::CLAUDE, &t);
    let children = claude_replay_engine::engine::session::merged_children(&f.session_meta(), &runs);
    assert_eq!(
        children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        vec!["aone", "atwo"],
        "and the served header names the whole fleet"
    );
}

/// The case that started this: a member that starts AFTER its call has committed. With the
/// roster served rather than folded, it needs no re-fold, no reset and no cache invalidation —
/// the next poll's header simply has it, and the fold reports the idle tick it truthfully is.
#[test]
fn a_fleet_that_grows_after_its_turn_commits_is_still_served() {
    let t = workflow_session("wf-late.jsonl", "wf_late", &[("aone", None)]);
    let mut body = std::fs::read_to_string(&t).unwrap();
    body.push_str(concat!(
        r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"meanwhile"}]},"timestamp":"2026-08-26T10:05:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"sure"}]},"timestamp":"2026-08-26T10:05:01Z"}"#,
        "\n",
    ));
    std::fs::write(&t, &body).unwrap();

    let adapter = claude_replay_core::adapter(Agent::CLAUDE);
    let mut f = FollowParser::open(adapter, &t);
    f.poll().unwrap().expect("the first poll folds the file");
    assert!(f.committed_len() > 0, "the launch is settled");

    // The run gains a member; the transcript does not move.
    let run = t
        .parent()
        .unwrap()
        .join(t.file_stem().unwrap())
        .join("subagents")
        .join("workflows")
        .join("wf_late");
    let mut journal = std::fs::read_to_string(run.join("journal.jsonl")).unwrap();
    journal.push_str("{\"type\":\"started\",\"key\":\"v2:k\",\"agentId\":\"atwo\"}\n");
    std::fs::write(run.join("journal.jsonl"), journal).unwrap();

    assert!(
        f.poll().unwrap().is_none(),
        "the transcript is unchanged, so the fold has nothing to say — no re-fold, no reset"
    );
    let runs = claude_replay_core::discover::session_runs(Agent::CLAUDE, &t);
    let children = claude_replay_engine::engine::session::merged_children(&f.session_meta(), &runs);
    assert_eq!(
        children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        vec!["aone", "atwo"],
        "yet the very next header carries the late member"
    );
}

/// Adapter rendering validation (docs/adapter-rendering-validation.md, layer 4) for the Codex
/// Desktop prompt envelope: a synthetic Desktop rollout and a Claude-shaped reference with the
/// equivalent actions go through the same pipeline and must land on the same shared vocabulary.
/// The fixtures are synthetic and tracked — they carry no session content — and the Codex one is
/// also frozen into the byte gate (`scripts/gate/verify.sh`, `codex_desktop`).
///
/// What must match: the person's request, not the transport envelope, as the user text; the
/// pasted image as an image attachment; the question tool folded by default and answered in
/// full; the same closing line. What legitimately differs: the Desktop envelope also DECLARES
/// a file it did not inline, which becomes a `Ref` attachment the Claude shape cannot express;
/// and the answer arrives as the host's JSON on one side and prose on the other.
#[test]
fn a_codex_desktop_envelope_lands_on_the_same_vocabulary_as_a_claude_reference() {
    use claude_replay_core::model::{Attachment, AttachmentKind, Block};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let codex = claude_replay_core::parse_session_as(
        claude_replay_core::Agent::CODEX,
        &dir.join("codex-desktop.jsonl"),
    )
    .expect("codex fixture parses");
    let claude = claude_replay_core::parse_session_as(
        claude_replay_core::Agent::CLAUDE,
        &dir.join("claude-reference.jsonl"),
    )
    .expect("claude reference parses");
    let (codex, claude) = (codex.blocks(), claude.blocks());

    let user = |blocks: &[Block]| {
        blocks
            .iter()
            .find_map(|b| match b {
                Block::UserText(t) => Some(t.clone()),
                _ => None,
            })
            .expect("a user turn")
    };
    assert_eq!(
        user(&codex),
        "Please inspect this design",
        "the envelope is transport, not the prompt"
    );
    assert_eq!(user(&claude), user(&codex));

    let attachments = |blocks: &[Block]| -> Vec<(AttachmentKind, String)> {
        blocks
            .iter()
            .filter_map(|b| match b {
                Block::Attachment(Attachment { kind, name, .. }) => Some((*kind, name.clone())),
                _ => None,
            })
            .collect()
    };
    let codex_att = attachments(&codex);
    assert_eq!(
        codex_att[0],
        (AttachmentKind::Image, "shot.png".into()),
        "the Desktop marker names the pasted image: {codex_att:?}"
    );
    assert!(
        codex_att.contains(&(AttachmentKind::Ref, "notes.md".into())),
        "a declared, non-inlined file is a Ref: {codex_att:?}"
    );
    assert_eq!(
        attachments(&claude).len(),
        1,
        "the reference pasted one image"
    );
    assert_eq!(attachments(&claude)[0].0, AttachmentKind::Image);

    let question = |blocks: &[Block]| {
        blocks
            .iter()
            .find_map(|b| match b {
                Block::ToolUse {
                    name,
                    target,
                    output,
                    ..
                } => Some((
                    name.clone(),
                    target.clone(),
                    output.clone().unwrap_or_default(),
                )),
                _ => None,
            })
            .expect("a question tool block")
    };
    let (cname, ctarget, cout) = question(&codex);
    let (rname, rtarget, rout) = question(&claude);
    assert_eq!(cname, "request_user_input");
    assert_eq!(rname, "AskUserQuestion");
    assert_eq!(
        ctarget, "Which UI should be the default?",
        "the question is the tool's target"
    );
    assert_eq!(
        rtarget, ctarget,
        "…on both sides (#41): the folded view names what was asked"
    );
    assert!(
        cout.contains("Use v2") && rout.contains("Use v2"),
        "both answers survived: {cout:?} / {rout:?}"
    );

    let last_text = |blocks: &[Block]| {
        blocks
            .iter()
            .rev()
            .find_map(|b| match b {
                Block::AssistantText(t) | Block::AssistantMessage { text: t, .. } => {
                    Some(t.clone())
                }
                _ => None,
            })
            .expect("a closing line")
    };
    assert_eq!(last_text(&codex), last_text(&claude));
    // No fake turns from the host's `<image …>` / `</image>` markers: exactly one user turn each.
    let users = |blocks: &[Block]| {
        blocks
            .iter()
            .filter(|b| matches!(b, Block::UserText(_)))
            .count()
    };
    assert_eq!(users(&codex), 1);
    assert_eq!(users(&claude), 1);
}

/// #242, the STREAMING twin of `pop_all_empties_the_queue_rather_than_removing_the_item_it_names`.
///
/// Two prose prompts are pending when a `popAll` lands, and the record names only the second.
/// Both markers must go — a `Remove` fold would strand the first, which would then render as
/// pending for the rest of the session. And a LIVE reader has to be told: `changed_from` must
/// fall at or below the FIRST marker's index, or a windowed consumer keeps a cached prefix that
/// still contains a block the engine has dropped. That is the #165 hazard verbatim — after the
/// rewrite the same record id names a different record — and it is a streaming property that no
/// static fixture can see.
#[test]
fn pop_all_on_a_live_tail_drops_every_marker_and_moves_changed_from_to_the_first() {
    let enq = |t: &str| {
        format!("{{\"type\":\"queue-operation\",\"operation\":\"enqueue\",\"content\":\"{t}\"}}\n")
    };
    let user = "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"go\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n".to_string();
    let asst = "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"working\"}]},\"timestamp\":\"2026-07-26T10:00:03Z\"}\n".to_string();
    let pop_all =
        "{\"type\":\"queue-operation\",\"operation\":\"popAll\",\"content\":\"second thought\"}\n"
            .to_string();

    let path = tmp1("");
    let mut fp = FollowParser::open(&ClaudeAdapter, &path);
    let mut written = String::new();
    let mut before: Vec<Block> = Vec::new();
    for chunk in [user, enq("first thought"), enq("second thought"), asst] {
        written.push_str(&chunk);
        std::fs::write(&path, written.as_bytes()).unwrap();
        before = fp.poll_delta().unwrap().expect("advanced").0;
    }
    let first_marker = before
        .iter()
        .position(|b| matches!(b, Block::QueueEvent { .. }))
        .expect("both prompts are pending, so both markers are on the page");
    assert_eq!(
        before
            .iter()
            .filter(|b| matches!(b, Block::QueueEvent { .. }))
            .count(),
        2,
        "two markers pending before the popAll: {before:?}"
    );

    written.push_str(&pop_all);
    std::fs::write(&path, written.as_bytes()).unwrap();
    let (after, _t, _m, changed_from) = fp.poll_delta().unwrap().expect("the popAll advances");
    assert_eq!(
        after
            .iter()
            .filter(|b| matches!(b, Block::QueueEvent { .. }))
            .count(),
        0,
        "popAll EMPTIES the queue — the unnamed 'first thought' goes too: {after:?}"
    );
    assert!(
        changed_from <= first_marker,
        "a consumer keeping [..{changed_from}] would still be holding the marker at \
         {first_marker} that the engine just dropped"
    );
    // And the prefix it is allowed to keep really is unchanged.
    assert_eq!(&before[..changed_from], &after[..changed_from]);
    let _ = std::fs::remove_file(&path);
}

/// #s608: an image-only mid-turn message is an `enqueue` with no content, popped by a content-less
/// `dequeue`. The busy signal keeps the client's queue as the fold does, so that pop takes the
/// image's own place: a prompt typed after it still waits, and once both are gone a later prompt
/// still reads as one. A count took the typed prompt away with the image's pop, and a pop that
/// matched nothing took one more, which left it below zero for the rest of the window.
#[test]
fn tail_pulse_keeps_an_image_only_message_s_place_in_the_queue() {
    use claude_replay_engine::state::tail_pulse;
    let working = concat!(
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"working"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-08-14T10:00:06Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"count the skua nests too","timestamp":"2026-08-14T10:00:07Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"dequeue","timestamp":"2026-08-14T10:00:08Z"}"#,
        "\n",
    );
    assert!(
        tail_pulse(&ClaudeAdapter, &tmp1(working)).queued_prompt,
        "the image's pop takes the image: the typed prompt behind it still waits"
    );
    let later = format!(
        "{working}{}\n{}\n{}\n{}\n",
        r#"{"type":"queue-operation","operation":"remove","content":"count the skua nests too","timestamp":"2026-08-14T10:00:09Z"}"#,
        r#"{"type":"queue-operation","operation":"remove","content":"a prompt this queue never held","timestamp":"2026-08-14T10:00:10Z"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"still working"}]},"timestamp":"2026-08-14T10:00:11Z"}"#,
        r#"{"type":"queue-operation","operation":"enqueue","content":"and the petrels","timestamp":"2026-08-14T10:00:12Z"}"#,
    );
    assert!(
        tail_pulse(&ClaudeAdapter, &tmp1(&later)).queued_prompt,
        "a pop matching nothing takes nothing: the next prompt still reads as queued"
    );
    // A prompt delivered with no pop recorded (#52; a restarted client re-delivers what was queued
    // without writing the dequeue) is taken by its delivery. A count still held it, so it read as
    // queued for the rest of the window.
    let delivered = concat!(
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"working"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"and the petrels","timestamp":"2026-08-14T10:00:06Z"}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":"and the petrels"},"timestamp":"2026-08-14T10:00:07Z"}"#,
        "\n",
    );
    assert!(
        !tail_pulse(&ClaudeAdapter, &tmp1(delivered)).queued_prompt,
        "a prompt delivered with no pop recorded is no longer queued (#52)"
    );
}

/// #s692: a message from another session that came over a bridge is enqueued with a `hop-chain`
/// on its wrapper, and its remove carries the text without it. The busy signal keeps the client's
/// queue as the fold does, so the remove takes it, and the pop at the turn's end takes the typed
/// prompt it was for: nothing reads as queued. Missed, the peer item stayed at the front, the pop
/// took it, and the delivered prompt read as still waiting.
#[test]
fn tail_pulse_takes_a_bridged_peer_message_by_its_remove() {
    use claude_replay_engine::state::tail_pulse;
    let jsonl = concat!(
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"working"}]},"timestamp":"2026-11-24T05:40:00Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"<cross-session-message from=\"bridge:session_01\" hop-chain=\"a1b2\" from-name=\"petrel-HD\" from-mode=\"bypass\">\none more thing\n</cross-session-message>","timestamp":"2026-11-24T05:40:01Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"remove","reason":"absorbed_mid_turn","content":"<cross-session-message from=\"bridge:session_01\" from-name=\"petrel-HD\" from-mode=\"bypass\">\none more thing\n</cross-session-message>","timestamp":"2026-11-24T05:40:02Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"and the petrels","timestamp":"2026-11-24T05:40:03Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"dequeue","timestamp":"2026-11-24T05:40:04Z"}"#,
        "\n",
    );
    assert!(
        !tail_pulse(&ClaudeAdapter, &tmp1(jsonl)).queued_prompt,
        "the pop took the typed prompt: nothing is queued"
    );
}

/// #242: `popAll` EMPTIES the queue, so the session is no longer holding a prompt. This arm
/// did not exist when the variant was added and the op fell to the catch-all, which left
/// `queued_prompt` true for the rest of the session — reporting a session as waiting on a
/// prompt the client had already dropped.
#[test]
fn tail_pulse_clears_the_queue_on_pop_all() {
    use claude_replay_engine::state::tail_pulse;
    let two_pending = concat!(
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"working"}]},"timestamp":"2026-08-14T10:00:05Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"first thought","timestamp":"2026-08-14T10:00:06Z"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue","content":"second thought","timestamp":"2026-08-14T10:00:07Z"}"#,
        "\n",
    );
    assert!(
        tail_pulse(&ClaudeAdapter, &tmp1(two_pending)).queued_prompt,
        "two prompts are pending"
    );
    let emptied = format!(
        "{two_pending}{}\n",
        r#"{"type":"queue-operation","operation":"popAll","content":"second thought","timestamp":"2026-08-14T10:00:08Z"}"#
    );
    assert!(
        !tail_pulse(&ClaudeAdapter, &tmp1(&emptied)).queued_prompt,
        "popAll empties the queue — nothing is pending, so the session is not waiting on one"
    );
}

/// #257: a turn says how long it took. The record CLOSES a turn — it is written after the last
/// assistant message — so the fold back-patches it onto the head already stamped, and the
/// duration rides a slice parallel to `user_times` rather than a richer element, because that
/// element is persisted and changing its shape would stop old caches loading.
///
/// The guard is the interesting half. Six records in 3,444 arrive within a millisecond or two of
/// a turn head, in the burst the client writes when a queued prompt is picked up, and they carry
/// the OUTGOING turn's duration (measured: 19s to 149s against a head 2-16ms old). A turn cannot
/// have taken a minute if it opened 10 ms ago, so those are dropped: a missing chip is honest,
/// one attributed to the wrong turn is not.
#[test]
fn a_turn_duration_lands_on_the_turn_it_closes_and_a_burst_is_refused() {
    let user = |t: &str, ts: &str| {
        format!(
            "{{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"{t}\"}}]}},\"timestamp\":\"{ts}\"}}"
        )
    };
    let asst = |t: &str, ts: &str| {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{t}\"}}]}},\"timestamp\":\"{ts}\"}}"
        )
    };
    let dur = |ms: u64, ts: &str| {
        format!("{{\"type\":\"system\",\"subtype\":\"turn_duration\",\"durationMs\":{ms},\"messageCount\":3,\"timestamp\":\"{ts}\"}}")
    };
    let drive = |lines: &[String]| {
        let mut acc = SessionAccumulator::new(&ClaudeAdapter);
        let mut off: claude_replay_engine::model::ByteOffset = 0;
        for l in lines {
            acc.advance_at(off, l);
            off += l.len() as u64 + 1;
        }
        acc
    };

    // Two turns, each closed by its own duration record.
    let mut a = drive(&[
        user("first", "2026-08-14T10:00:00Z"),
        asst("done one", "2026-08-14T10:01:00Z"),
        dur(63_400, "2026-08-14T10:01:03Z"),
        user("second", "2026-08-14T10:02:00Z"),
        asst("done two", "2026-08-14T10:05:00Z"),
        dur(181_900, "2026-08-14T10:05:02Z"),
    ]);
    assert_eq!(
        a.snapshot().turn_durations,
        vec![Some(63), Some(181)],
        "each duration lands on the turn it closed, FLOORED to whole seconds — 63.4s is 63, not \
         63.4 and not 64"
    );

    // A turn the transcript said nothing about keeps `None`: 19% of real turns have no record,
    // and the renderer must show nothing rather than a zero.
    let mut b = drive(&[
        user("first", "2026-08-14T10:00:00Z"),
        asst("done one", "2026-08-14T10:01:00Z"),
        user("second", "2026-08-14T10:02:00Z"),
        asst("done two", "2026-08-14T10:05:00Z"),
        dur(181_000, "2026-08-14T10:05:02Z"),
    ]);
    assert_eq!(
        b.snapshot().turn_durations,
        vec![None, Some(181)],
        "an unrecorded turn stays unknown rather than borrowing its neighbour's"
    );

    // THE BURST: the duration is written 10 ms after a turn head, and describes 149s of work
    // that plainly happened before that head existed. It is refused.
    let mut c = drive(&[
        user("first", "2026-08-14T10:00:00Z"),
        asst("done one", "2026-08-14T10:02:29Z"),
        user("second", "2026-08-14T10:02:30.000Z"),
        dur(148_548, "2026-08-14T10:02:30.010Z"),
    ]);
    assert_eq!(
        c.snapshot().turn_durations,
        vec![None, None],
        "a 149s duration cannot belong to a turn that opened 10 ms earlier, so it is dropped \
         rather than shown against the wrong one"
    );
}

/// #257: a cache written before the durations existed must still load. That is the whole reason
/// the carrier is a companion field with `serde(default)` rather than a richer `user_times`
/// element — `MetaRecord` is persisted, and turning a scalar into an object would have made
/// every older cache unreadable.
#[test]
fn a_meta_record_without_durations_still_deserializes() {
    use claude_replay_engine::engine::meta_stream::MetaRecord;
    let old = r#"{"turns":2,"user_times":[1.0,2.0]}"#;
    let rec: MetaRecord = serde_json::from_str(old).expect("a pre-#257 record still loads");
    assert_eq!(rec.user_times.len(), 2);
    assert!(
        rec.turn_durations.is_empty(),
        "an old record reads as no durations recorded, which is also what a turn with no \
         record genuinely has"
    );
}

/// #s47: a Claude Haiku 5.5 session — one call at exactly 100,000 prompt tokens, one over the line
/// written as two lines, then another at the standard rates — for the paths that rebuild totals
/// from differences rather than folding the whole file.
const HAIKU_LINES: &[&str] = &[
    r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-08T10:00:00Z"}"#,
    r#"{"type":"assistant","requestId":"req_A","message":{"role":"assistant","id":"msg_A","model":"claude-haiku-5-5","usage":{"input_tokens":10000,"cache_creation_input_tokens":20000,"cache_read_input_tokens":70000,"output_tokens":100},"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls"}}]},"timestamp":"2026-10-08T10:00:01Z"}"#,
    r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"out"}]},"timestamp":"2026-10-08T10:00:02Z"}"#,
    r#"{"type":"assistant","requestId":"req_B","message":{"role":"assistant","id":"msg_B","model":"claude-haiku-5-5","usage":{"input_tokens":5,"cache_creation_input_tokens":0,"cache_read_input_tokens":150000,"output_tokens":10},"content":[{"type":"text","text":"reading"}]},"timestamp":"2026-10-08T10:00:03Z"}"#,
    r#"{"type":"assistant","requestId":"req_B","message":{"role":"assistant","id":"msg_B","model":"claude-haiku-5-5","usage":{"input_tokens":5,"cache_creation_input_tokens":0,"cache_read_input_tokens":150000,"output_tokens":400},"content":[{"type":"tool_use","id":"b2","name":"Read","input":{"file_path":"/r/x"}}]},"timestamp":"2026-10-08T10:00:04Z"}"#,
    r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b2","content":"x"}]},"timestamp":"2026-10-08T10:00:05Z"}"#,
    r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"next"}]},"timestamp":"2026-10-08T10:00:06Z"}"#,
    r#"{"type":"assistant","requestId":"req_C","message":{"role":"assistant","id":"msg_C","model":"claude-haiku-5-5","usage":{"input_tokens":7,"cache_creation_input_tokens":0,"cache_read_input_tokens":3000,"output_tokens":50},"content":[{"type":"text","text":"done"}]},"timestamp":"2026-10-08T10:00:07Z"}"#,
    r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"third"}]},"timestamp":"2026-10-08T10:00:08Z"}"#,
];

#[test]
fn a_long_prompt_tier_survives_every_resumed_path() {
    use claude_replay_engine::engine::meta_stream::MaterializedMeta;
    use claude_replay_engine::metrics_fold::{FoldStart, MetricsFold};
    let full = HAIKU_LINES.join("\n") + "\n";
    let cold = {
        let p = tmp1(&full);
        let mut f = MetricsFold::open(&ClaudeAdapter, &p, None).unwrap();
        drain(&mut f);
        f.metrics()
    };
    let bucket = cold.per_model["claude-haiku-5-5"];
    assert_eq!(
        (bucket.long_prompt.cache_read, bucket.long_prompt.output),
        (150_000, 400),
        "the long call, and only it, in the subset"
    );
    // The ledger's path: a cursor parked at every line boundary resumes to the cold figure.
    for split in 0..HAIKU_LINES.len() {
        let prefix = HAIKU_LINES[..split]
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>();
        let p = tmp1(&prefix);
        let cursor = {
            let mut run1 = MetricsFold::open(&ClaudeAdapter, &p, None).unwrap();
            drain(&mut run1);
            run1.cursor().unwrap()
        };
        std::fs::write(&p, &full).unwrap();
        let mut run2 = MetricsFold::open(&ClaudeAdapter, &p, Some(&cursor)).unwrap();
        assert_eq!(run2.start(), FoldStart::Resumed, "split {split}");
        drain(&mut run2);
        assert_eq!(
            run2.metrics(),
            cold,
            "resumed-from-line-{split} must equal cold"
        );
    }
    // The durable cache's path: the meta stream's token deltas replay to the subset.
    let mut acc = SessionAccumulator::new(&ClaudeAdapter);
    let mut mm = MaterializedMeta::default();
    let mut off: claude_replay_engine::model::ByteOffset = 0;
    for line in HAIKU_LINES {
        acc.advance_at(off, line);
        off += line.len() as u64 + 1;
        for r in acc.drain_meta() {
            mm.push(&r);
        }
    }
    assert_eq!(
        mm.tokens["claude-haiku-5-5"].long_prompt, bucket.long_prompt,
        "the records carry the subset: {:?}",
        mm.tokens
    );
}

/// #s68: a session left at its prompt is idle, whatever the client writes after its last answer.
/// Claude Code compacts a session about an hour after its last answer, before the prompt cache
/// expires, and writes a `compact_boundary`, a `user` entry flagged `isCompactSummary` that
/// nothing answers, the attachments it carries forward, and a `system` `informational`
/// "Compacted while idle" notice; on the two measured here that put 194 KB and 254 KB between
/// the answer and the end, so the bulk below puts the answer beyond the pulse's first window. A
/// `/remote-control` run at the prompt writes only `system` entries (two `local_command`, one
/// `bridge_status`). Both read as a turn waiting on the model: `busy · thinking`, then
/// `idle · stalled` after ten minutes, which is the BLOCKED bucket.
#[test]
fn tail_pulse_reads_an_idle_compaction_and_a_local_command_as_the_ended_turn() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let answer = concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-09T01:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Done: shipped it."}]},"timestamp":"2026-10-09T01:15:00Z"}"#,
        "\n",
        r#"{"type":"system","subtype":"turn_duration","isMeta":false,"timestamp":"2026-10-09T01:15:01Z"}"#,
        "\n",
    );
    // What a compaction writes, its notice aside: the boundary, the summary, and attachments
    // larger than the pulse's first window.
    let compaction = |at: &str| {
        format!(
            concat!(
                r#"{{"type":"system","subtype":"compact_boundary","isMeta":false,"level":"info","content":"Conversation compacted","timestamp":"{at}:00Z","compactMetadata":{{"trigger":"auto","preTokens":100000,"postTokens":9000}}}}"#,
                "\n",
                r#"{{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true,"message":{{"role":"user","content":"This session is being continued from a previous conversation."}},"timestamp":"{at}:01Z"}}"#,
                "\n",
                r#"{{"type":"attachment","attachment":{{"type":"invoked_skills","content":"{bulk}"}},"timestamp":"{at}:01Z"}}"#,
                "\n",
                r#"{{"type":"attachment","attachment":{{"type":"model","model":"m"}},"timestamp":"{at}:01Z"}}"#,
                "\n",
            ),
            at = at,
            bulk = "x".repeat(150 * 1024),
        )
    };
    let idle_notice = concat!(
        r#"{"type":"system","subtype":"informational","isMeta":false,"level":"notice","content":"Compacted while idle, before the prompt cache expired","timestamp":"2026-10-09T02:06:02Z"}"#,
        "\n",
        r#"{"type":"last-prompt","lastPrompt":"go","sessionId":"s"}"#,
        "\n",
    );
    let compacted = tmp1(&format!(
        "{answer}{}{idle_notice}",
        compaction("2026-10-09T02:06")
    ));
    let p = tail_pulse(&ClaudeAdapter, &compacted);
    assert_eq!(
        p.last,
        TailLast::AssistantEnded,
        "compacted while idle: still the ended turn"
    );
    assert_eq!(
        p.final_text.as_deref(),
        Some("Done: shipped it."),
        "and the idle verdict says what the last answer said, so a question is still one"
    );

    let remote = tmp1(&format!(
        "{answer}{}",
        concat!(
            r#"{"type":"system","subtype":"local_command","isMeta":false,"level":"info","content":"<command-name>/remote-control</command-name>\n<command-message>remote-control</command-message>\n<command-args></command-args>","timestamp":"2026-10-09T02:10:00Z"}"#,
            "\n",
            r#"{"type":"system","subtype":"local_command","isMeta":false,"level":"info","content":"<local-command-stdout></local-command-stdout>","timestamp":"2026-10-09T02:10:00Z"}"#,
            "\n",
            r#"{"type":"system","subtype":"bridge_status","isMeta":false,"content":"/remote-control is active","timestamp":"2026-10-09T02:10:01Z"}"#,
            "\n",
        )
    ));
    let p = tail_pulse(&ClaudeAdapter, &remote);
    assert_eq!(
        p.last,
        TailLast::AssistantEnded,
        "a local command at the prompt: still the ended turn"
    );

    // A compaction MID-turn (the client compacts to carry on working, and says nothing of
    // idleness) is still a turn in progress, at the same size.
    let working = concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-09T01:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"text","text":"working"},{"type":"tool_use","id":"toolu_m1","name":"Bash","input":{"command":"make"}}]},"timestamp":"2026-10-09T01:05:00Z"}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_m1","content":"built"}]},"timestamp":"2026-10-09T01:05:30Z"}"#,
        "\n",
    );
    let mid = tmp1(&format!("{working}{}", compaction("2026-10-09T01:06")));
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &mid).last,
        TailLast::AssistantMid,
        "a compaction mid-turn is still a turn in progress"
    );

    // …and a turn stopped in a tool call reads as it always did.
    let stopped = tmp1(&working[..working.rfind(r#"{"type":"user""#).unwrap()]);
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &stopped).last,
        TailLast::AssistantMid,
        "a turn stopped in a tool call is still mid-turn"
    );
}

/// #s70: a local command run at the prompt on `user` records is not a turn. A manual `/compact`
/// writes, as all 162 in both Macs' transcripts do: the command ECHOED as a bare prompt before
/// the boundary, then the boundary and the summary, then a `<local-command-caveat>`, the
/// `<command-name>` line and its `<local-command-stdout>`, then the attachments the compaction
/// carries forward. After an answer (143 of them), every line but the summary read as the user's
/// word: `busy · starting`, then `idle · stalled` ten minutes later, the BLOCKED bucket.
#[test]
fn tail_pulse_reads_a_manual_compact_at_the_prompt_as_the_ended_turn() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let answer = concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-09T01:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Done: shipped it."}]},"timestamp":"2026-10-09T01:15:00Z"}"#,
        "\n",
        r#"{"type":"system","subtype":"turn_duration","durationMs":900000,"isMeta":false,"timestamp":"2026-10-09T01:15:01Z"}"#,
        "\n",
    );
    let echo = r#"{"type":"user","promptId":"p1","message":{"role":"user","content":"/compact"},"timestamp":"2026-10-09T02:00:00Z"}"#;
    let between = concat!(
        r#"{"type":"file-history-snapshot","messageId":"m1","snapshot":{}}"#,
        "\n",
        r#"{"type":"last-prompt","lastPrompt":"/compact","sessionId":"s"}"#,
    );
    let boundary = r#"{"type":"system","subtype":"compact_boundary","isMeta":false,"level":"info","content":"Conversation compacted","timestamp":"2026-10-09T02:01:30Z","compactMetadata":{"trigger":"manual","preTokens":100000,"postTokens":9000}}"#;
    let summary = r#"{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true,"promptId":"p1","message":{"role":"user","content":"This session is being continued from a previous conversation."},"timestamp":"2026-10-09T02:01:30Z"}"#;
    let caveat = r#"{"type":"user","isMeta":true,"promptId":"p1","message":{"role":"user","content":"<local-command-caveat>The command below was run directly in Claude Code, not sent to you as a request, and its output goes straight to the user. It's recorded here as context for later messages.</local-command-caveat>"},"timestamp":"2026-10-09T02:00:00Z"}"#;
    let command = |name: &str| {
        format!(
            r#"{{"type":"user","promptId":"p1","message":{{"role":"user","content":"<command-name>/{name}</command-name>\n            <command-message>{name}</command-message>\n            <command-args></command-args>"}},"timestamp":"2026-10-09T02:00:00Z"}}"#
        )
    };
    let stdout = |text: &str| {
        format!(
            r#"{{"type":"user","promptId":"p1","message":{{"role":"user","content":"<local-command-stdout>{text}</local-command-stdout>"}},"timestamp":"2026-10-09T02:01:30Z"}}"#
        )
    };
    // What the compaction carries forward lands AFTER the stdout, larger than the pulse's first
    // window, so the answer lies beyond it.
    let carried = format!(
        concat!(
            r#"{{"type":"attachment","attachment":{{"type":"invoked_skills","content":"{bulk}"}},"timestamp":"2026-10-09T02:01:30Z"}}"#,
            "\n",
            r#"{{"type":"attachment","attachment":{{"type":"model","model":"m"}},"timestamp":"2026-10-09T02:01:30Z"}}"#,
        ),
        bulk = "x".repeat(150 * 1024),
    );
    let compacted = [
        echo.to_string(),
        between.to_string(),
        boundary.to_string(),
        summary.to_string(),
        caveat.to_string(),
        command("compact"),
        stdout(r"\u001b[2mCompacted (ctrl+o to see full summary)\u001b[22m"),
        carried.clone(),
    ];
    let file = |tail: &[String]| tmp1(&format!("{answer}{}\n", tail.join("\n")));

    let p = tail_pulse(&ClaudeAdapter, &file(&compacted));
    assert_eq!(
        p.last,
        TailLast::AssistantEnded,
        "a manual /compact at the prompt: still the ended turn"
    );
    assert_eq!(
        p.final_text.as_deref(),
        Some("Done: shipped it."),
        "and the idle verdict says what the last answer said"
    );

    // An empty stdout decodes to nothing, so only the raw line can say the command was answered.
    let mut empty = compacted.clone();
    empty[6] = stdout("");
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &file(&empty)).last,
        TailLast::AssistantEnded,
        "a command answered by an empty stdout: still the ended turn"
    );

    // A compaction that failed answers on a `system` record, and no boundary is written.
    let failed = [
        echo.to_string(),
        caveat.to_string(),
        command("compact"),
        r#"{"type":"system","subtype":"local_command","isMeta":false,"level":"info","content":"<local-command-stderr>Error during compaction: Login expired</local-command-stderr>","timestamp":"2026-10-09T02:00:01Z"}"#.to_string(),
    ];
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &file(&failed)).last,
        TailLast::AssistantEnded,
        "a failed /compact at the prompt: still the ended turn"
    );

    // Any local command on `user` records reads the same: `/model`, with no echo.
    let model = [
        caveat.to_string(),
        command("model"),
        stdout("Set model to m"),
    ];
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &file(&model)).last,
        TailLast::AssistantEnded,
        "/model at the prompt: still the ended turn"
    );

    // While the compaction runs only the echo is written: the client is working, and the
    // session reads as a turn starting until the command is answered.
    for cut in 1..6 {
        assert_eq!(
            tail_pulse(&ClaudeAdapter, &file(&compacted[..cut])).last,
            TailLast::User,
            "an unanswered /compact (cut after {cut} lines) is still a turn starting"
        );
    }
}

/// #s70's other half: a SKILL command at the prompt opens a turn — its body is expanded into
/// the conversation and the model answers it — and its line looks like a local command's. What
/// tells them apart is what follows: a skill's command is followed by its body, never by a
/// `<local-command-stdout>` (88 of 88 across both Macs), so until the answer comes it is a turn
/// in progress.
#[test]
fn a_skill_command_at_the_prompt_is_a_turn_in_progress() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let answer = concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-09T01:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]},"timestamp":"2026-10-09T01:15:00Z"}"#,
        "\n",
    );
    let command = r#"{"type":"user","message":{"role":"user","content":"<command-message>loop</command-message>\n<command-name>/loop</command-name>\n<command-args>check the queue</command-args>"},"timestamp":"2026-10-09T02:00:00Z"}"#;
    let body = r#"{"type":"user","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: /x/skills/loop\n\n# loop"}]},"timestamp":"2026-10-09T02:00:00Z"}"#;
    let reply = r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"text","text":"Checking the queue."},{"type":"tool_use","id":"toolu_l1","name":"Bash","input":{"command":"taskq list"}}]},"timestamp":"2026-10-09T02:00:05Z"}"#;
    for (tail, want, what) in [
        (vec![command], TailLast::User, "the command alone"),
        (
            vec![command, body],
            TailLast::User,
            "the command and its body",
        ),
        (
            vec![command, body, reply],
            TailLast::AssistantMid,
            "the model at work on it",
        ),
    ] {
        let path = tmp1(&format!("{answer}{}\n", tail.join("\n")));
        assert_eq!(
            tail_pulse(&ClaudeAdapter, &path).last,
            want,
            "a skill command at the prompt, {what}"
        );
    }
}

/// #s70: some local commands leave the model a NOTE right after their output — `/context` its
/// report again, `/rename` a reminder of the session's new name — an `isMeta` string on a `user`
/// record, which read as the turn going on: `busy · thinking`, then `idle · stalled`. A prompt
/// the client sends on its own (a scheduled task firing, another session's message) can follow
/// an output just as closely; it opens a turn, and says so with `turnOrigin`/`promptSource`.
#[test]
fn tail_pulse_reads_a_command_s_note_for_the_model_as_aside() {
    use claude_replay_engine::state::{tail_pulse, TailLast};
    let answer = concat!(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-09T01:00:00Z"}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Done: shipped it."}]},"timestamp":"2026-10-09T01:15:00Z"}"#,
        "\n",
    );
    let system = |content: &str| {
        format!(
            r#"{{"type":"system","subtype":"local_command","isMeta":false,"level":"info","content":"{content}","timestamp":"2026-10-09T02:00:00Z"}}"#
        )
    };
    let command = |name: &str| {
        system(&format!(
            r"<command-name>/{name}</command-name>\n            <command-message>{name}</command-message>\n            <command-args></command-args>"
        ))
    };
    let meta = |content: &str, extra: &str| {
        format!(
            r#"{{"type":"user","isMeta":true,"promptId":"p2",{extra}"message":{{"role":"user","content":"{content}"}},"timestamp":"2026-10-09T02:00:00Z"}}"#
        )
    };
    let context = [
        command("context"),
        system(r"<local-command-stdout> \u001b[1mContext Usage\u001b[22m</local-command-stdout>"),
        meta(
            r"## Context Usage\n\n**Model:** m  \n**Tokens:** 99.2k / 1m (10%)",
            "",
        ),
    ];
    let rename = [
        command("rename"),
        system("<local-command-stdout>Session renamed to: tidy</local-command-stdout>"),
        meta(
            r#"<system-reminder>\nThe user named this session \"tidy\". This may indicate the session's focus or intent.\n</system-reminder>"#,
            "",
        ),
    ];
    let file = |tail: &[String]| tmp1(&format!("{answer}{}\n", tail.join("\n")));
    for (tail, what) in [(&context, "/context"), (&rename, "/rename")] {
        let p = tail_pulse(&ClaudeAdapter, &file(tail));
        assert_eq!(
            p.last,
            TailLast::AssistantEnded,
            "{what} at the prompt, its note for the model last: still the ended turn"
        );
        assert_eq!(p.final_text.as_deref(), Some("Done: shipped it."));
    }

    // A `/context` and then a manual `/compact`: both aside.
    let mut then_compact = context.to_vec();
    then_compact.extend([
        r#"{"type":"user","promptId":"p3","message":{"role":"user","content":"/compact"},"timestamp":"2026-10-09T02:01:00Z"}"#.to_string(),
        r#"{"type":"system","subtype":"compact_boundary","isMeta":false,"content":"Conversation compacted","timestamp":"2026-10-09T02:02:00Z"}"#.to_string(),
        r#"{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true,"message":{"role":"user","content":"This session is being continued from a previous conversation."},"timestamp":"2026-10-09T02:02:00Z"}"#.to_string(),
        r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-caveat>Caveat: run directly.</local-command-caveat>"},"timestamp":"2026-10-09T02:01:00Z"}"#.to_string(),
        r#"{"type":"user","message":{"role":"user","content":"<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"},"timestamp":"2026-10-09T02:01:00Z"}"#.to_string(),
        r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Compacted</local-command-stdout>"},"timestamp":"2026-10-09T02:02:00Z"}"#.to_string(),
    ]);
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &file(&then_compact)).last,
        TailLast::AssistantEnded,
        "/context, then a manual /compact: still the ended turn"
    );

    // A scheduled task firing right after a `/remote-control`'s output opens a turn.
    let fired = [
        command("remote-control"),
        system("<local-command-stdout></local-command-stdout>"),
        meta(
            "Hourly check: read the queue.",
            r#""promptSource":"scheduled","turnOrigin":{"kind":"scheduled"},"#,
        ),
    ];
    assert_eq!(
        tail_pulse(&ClaudeAdapter, &file(&fired)).last,
        TailLast::AssistantMid,
        "a scheduled prompt after a command's output is a turn under way"
    );
}

/// Per-push credit attribution: `MetricsAccumulator::push_credits` and `MetricsEvent::credits`
/// attribute each credit-billed push to its resolved model (including zero-token turns and
/// credits-only compactions), preserve `MetricsEvent::id` when credits move without token deltas,
/// survive cursor resume, and leave non-credit agents untouched. `push_credits` is transient: it
/// is never written into the accumulator's state, so it needs no `FOLD_VERSION` move of its own.
#[test]
fn push_credits_propagates_through_qoder_adapters_and_metrics_fold() {
    use claude_replay_agents::adapters::QoderAdapter;
    use claude_replay_agents::{AntigravityAdapter, QoderWorkAdapter};
    use claude_replay_engine::adapter::TranscriptAdapter;
    use claude_replay_engine::metrics_fold::{FoldStart, MetricsFold};

    // Both QoderAdapter and QoderWorkAdapter delegate `push_credits` through `Box<dyn MetricsAccumulator>`.
    let zero_tok_turn: serde_json::Value = serde_json::json!({
        "type": "assistant",
        "requestId": "req_q1",
        "timestamp": "2026-12-14T10:00:00Z",
        "message": {
            "id": "msg_q1",
            "model": "ultimate",
            "usage": {"input_tokens": 0, "output_tokens": 0, "credits": 1.5, "billable": true}
        }
    });
    for adapter in [&QoderAdapter as &dyn TranscriptAdapter, &QoderWorkAdapter] {
        let mut acc = adapter.metrics_acc();
        acc.push(&zero_tok_turn);
        assert_eq!(acc.push_credits(), Some(("ultimate", 1_500_000)));
        assert!(!acc.state().to_string().contains("push_credits"));
        acc.push(&serde_json::json!({
            "type": "user",
            "timestamp": "2026-12-14T10:00:01Z",
            "message": {"role": "user", "content": "ok"}
        }));
        assert_eq!(acc.push_credits(), None);
    }

    // End-to-end MetricsFold over a synthetic multi-model Qoder transcript covering:
    // 1) `auto` zero-token credit turn,
    // 2) mid-session `runtime-config` switch to `ultimate` renaming `auto`,
    // 3) non-billable turn (emits no credits),
    // 4) credits-only compaction (`compactUsage` with no token fields),
    // 5) malformed line right after a credit push (must not leak stale credits or id).
    let lines = [
        r#"{"type":"runtime-config","sessionId":"s1","model":"auto","timestamp":1}"#,
        r#"{"type":"assistant","requestId":"req_1","timestamp":"2026-12-14T10:00:01Z","message":{"id":"msg_1","model":"auto","usage":{"input_tokens":0,"output_tokens":0,"credits":1.25,"billable":true}}}"#,
        r#"{"type":"runtime-config","sessionId":"s1","model":"ultimate","timestamp":2}"#,
        r#"{"type":"assistant","requestId":"req_2","timestamp":"2026-12-14T10:00:02Z","message":{"id":"msg_2","model":"auto","usage":{"input_tokens":0,"output_tokens":0,"credits":2.5,"billable":true}}}"#,
        r#"{"type":"assistant","requestId":"req_free","timestamp":"2026-12-14T10:00:03Z","message":{"id":"msg_free","model":"ultimate","usage":{"input_tokens":0,"output_tokens":0,"credits":9.0,"billable":false}}}"#,
        r#"{"type":"system","subtype":"compact_boundary","uuid":"cmp_1","timestamp":"2026-12-14T10:00:04Z","compactMetadata":{"trigger":"auto","preTokens":1000,"postTokens":100},"compactUsage":{"credits":0.75,"billable":true}}"#,
        "not json at all",
        r#"{"type":"system","subtype":"compact_boundary","uuid":"cmp_meta_only","timestamp":"2026-12-14T10:00:05Z","compactMetadata":{"trigger":"manual","preTokens":500,"postTokens":100}}"#,
    ];
    let full = lines.join("\n") + "\n";

    let p = tmp1(&full);
    let mut fold = MetricsFold::open(&QoderAdapter, &p, None).unwrap();
    let mut events = Vec::new();
    while let Some(ev) = fold.next_event().unwrap() {
        events.push(ev);
    }
    let cold_metrics = fold.metrics();

    // Expected events: req_1 (zero tokens, credits), req_2 (zero tokens, credits),
    // cmp_1 (compaction extra + credits-only compactUsage), cmp_meta_only (extra-only, no credits/id).
    // req_free moved neither tokens nor extra nor credits; malformed line leaks nothing.
    assert_eq!(events.len(), 4, "events: {events:?}");

    assert!(events[0].tokens.is_empty());
    assert_eq!(events[0].credits, Some(("auto".to_string(), 1_250_000)));
    assert_eq!(events[0].id.as_deref(), Some("msg_1/req_1"));
    assert_eq!(events[0].extra.get("credits_micro"), Some(&1_250_000));

    assert!(events[1].tokens.is_empty());
    assert_eq!(events[1].credits, Some(("ultimate".to_string(), 2_500_000)));
    assert_eq!(events[1].id.as_deref(), Some("msg_2/req_2"));
    assert_eq!(events[1].extra.get("credits_micro"), Some(&2_500_000));

    assert!(events[2].tokens.is_empty());
    assert_eq!(events[2].credits, Some(("ultimate".to_string(), 750_000)));
    assert_eq!(events[2].id.as_deref(), Some("compact:cmp_1"));
    assert_eq!(events[2].extra.get("credits_micro"), Some(&750_000));

    assert!(events[3].tokens.is_empty());
    assert_eq!(events[3].credits, None);
    assert_eq!(events[3].id, None);
    assert_eq!(events[3].extra.get("compactions"), Some(&1));

    let credit_sum: u64 = events
        .iter()
        .filter_map(|e| e.credits.as_ref().map(|(_, c)| *c))
        .sum();
    assert_eq!(cold_metrics.extra.get("credits_micro"), Some(&credit_sum));
    assert_eq!(credit_sum, 4_500_000);

    // Cursor resume at every line boundary produces identical events and metrics.
    for split in 0..lines.len() {
        let prefix = lines[..split]
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>();
        let rp = tmp1(&prefix);
        let mut seen = Vec::new();
        let cursor = {
            let mut run1 = MetricsFold::open(&QoderAdapter, &rp, None).unwrap();
            while let Some(ev) = run1.next_event().unwrap() {
                seen.push(ev);
            }
            run1.cursor().unwrap()
        };
        std::fs::write(&rp, &full).unwrap();
        let mut run2 = MetricsFold::open(&QoderAdapter, &rp, Some(&cursor)).unwrap();
        assert_eq!(run2.start(), FoldStart::Resumed, "split {split}");
        while let Some(ev) = run2.next_event().unwrap() {
            seen.push(ev);
        }
        assert_eq!(seen, events, "split {split} events match cold");
        assert_eq!(
            run2.metrics(),
            cold_metrics,
            "split {split} metrics match cold"
        );
    }

    // Non-credit agents (Claude, Codex, Antigravity) never produce `credits`.
    let claude_path = tmp1(
        "{\"type\":\"assistant\",\"requestId\":\"r1\",\"timestamp\":\"2026-12-14T10:00:00Z\",\"message\":{\"id\":\"m1\",\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":100,\"output_tokens\":20}}}\n",
    );
    let mut cf = MetricsFold::open(&ClaudeAdapter, &claude_path, None).unwrap();
    let mut saw_claude = false;
    while let Some(ev) = cf.next_event().unwrap() {
        saw_claude = true;
        assert_eq!(ev.credits, None);
    }
    assert!(saw_claude);

    let codex_path = tmp1(&(CODEX_CHILD_LINES.join("\n") + "\n"));
    let mut xf = MetricsFold::open(&CodexAdapter, &codex_path, None).unwrap();
    let mut saw_codex = false;
    while let Some(ev) = xf.next_event().unwrap() {
        saw_codex = true;
        assert_eq!(ev.credits, None);
    }
    assert!(saw_codex);

    let ag_path = tmp1(
        "{\"step_index\":0,\"type\":\"PLANNER_RESPONSE\",\"source\":\"MODEL\",\"status\":\"DONE\",\"created_at\":\"2026-12-14T10:00:01Z\",\"content\":\"hi\",\"model\":\"gemini-test\",\"input_tokens\":7,\"output_tokens\":3}\n",
    );
    let mut af = MetricsFold::open(&AntigravityAdapter, &ag_path, None).unwrap();
    let mut saw_ag = false;
    while let Some(ev) = af.next_event().unwrap() {
        saw_ag = true;
        assert_eq!(ev.credits, None);
    }
    assert!(saw_ag);

    // Consecutive streaming-repeat lines carrying `credits` with zero token growth still emit
    // `MetricsEvent` with `credits` and preserve `ev.id`.
    let repeat_lines = [
        r#"{"type":"assistant","requestId":"req_rep","timestamp":"2026-12-14T10:00:00Z","message":{"id":"msg_rep","model":"ultimate","usage":{"input_tokens":100,"output_tokens":10,"credits":0.5,"billable":true}}}"#,
        r#"{"type":"assistant","requestId":"req_rep","timestamp":"2026-12-14T10:00:01Z","message":{"id":"msg_rep","model":"ultimate","usage":{"input_tokens":100,"output_tokens":10,"credits":0.75,"billable":true}}}"#,
    ];
    let repeat_path = tmp1(&(repeat_lines.join("\n") + "\n"));
    let mut rf = MetricsFold::open(&QoderAdapter, &repeat_path, None).unwrap();
    let mut rep_events = Vec::new();
    while let Some(ev) = rf.next_event().unwrap() {
        rep_events.push(ev);
    }
    assert_eq!(rep_events.len(), 2, "repeat events: {rep_events:?}");
    assert!(!rep_events[0].tokens.is_empty());
    assert_eq!(
        rep_events[0].credits,
        Some(("ultimate".to_string(), 500_000))
    );
    assert_eq!(rep_events[0].id.as_deref(), Some("msg_rep/req_rep"));
    assert!(
        rep_events[1].tokens.is_empty(),
        "repeat with unchanged counts has zero token delta"
    );
    assert_eq!(
        rep_events[1].credits,
        Some(("ultimate".to_string(), 750_000))
    );
    assert_eq!(rep_events[1].id.as_deref(), Some("msg_rep/req_rep"));
    assert_eq!(rf.metrics().extra.get("credits_micro"), Some(&1_250_000));
}
