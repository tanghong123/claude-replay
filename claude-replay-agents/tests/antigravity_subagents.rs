//! #s909: an Antigravity sub-agent runs in the background after its launch and reports back to
//! its parent in a `SYSTEM_MESSAGE` step, once per round of work (measured by the author of MR
//! !31885796 over 22 real conversations holding 16 sub-agents). So a launched child reads running
//! until that report, which ends it as completed, failed or cancelled, and it must read the same
//! cold and resumed at every point a durable resume can take, since the children a conversation
//! launched ride in the linker's cursor state.
use claude_replay_agents::AntigravityAdapter;
use claude_replay_engine::engine::build_sub_agents;
use claude_replay_engine::engine::session::SessionMeta;
use claude_replay_engine::model::{AgentStatus, Block};
use claude_replay_engine::{adapter::TranscriptAdapter, SessionAccumulator};
use serde_json::json;

const RESEARCHER: &str = "aaaaaaaa-1111-2222-3333-444444444444";
const REVIEWER: &str = "bbbbbbbb-1111-2222-3333-444444444444";
const STRANGER: &str = "cccccccc-1111-2222-3333-444444444444";

fn at(second: u32) -> String {
    format!("2026-12-08T09:00:{second:02}Z")
}

fn user(step: u64, text: &str) -> String {
    json!({"step_index": step, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
        "created_at": at(step as u32), "content": text})
    .to_string()
}

fn planner(step: u64, calls: serde_json::Value) -> String {
    json!({"step_index": step, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
        "created_at": at(step as u32), "model": "gemini-3.8-flash-medium",
        "input_tokens": 1000, "output_tokens": 50, "tool_calls": calls})
    .to_string()
}

fn spawn(role: &str) -> serde_json::Value {
    json!({"name": "invoke_subagent", "args": {"TypeName": "research", "Role": role, "Prompt": "look"}})
}

fn generic(step: u64, status: &str, content: &str) -> String {
    json!({"step_index": step, "source": "MODEL", "type": "GENERIC", "status": status,
        "created_at": at(step as u32), "content": content})
    .to_string()
}

/// The launch result as the CLI writes it: timestamps, then the child's conversation.
fn launched(step: u64, child: &str) -> String {
    generic(
        step,
        "DONE",
        &format!(
            "Created At: {t}\nCompleted At: {t}\nCreated the following subagent:\n{{\n  \"conversationId\": \"{child}\",\n  \"logAbsoluteUri\": \"file:///tmp/child.jsonl\"\n}}",
            t = at(step as u32)
        ),
    )
}

/// A parent's `SYSTEM_MESSAGE` step, in the measured shape: a preamble, then one wrapped message
/// whose first line names its sender and priority.
fn system(step: u64, sender: &str, priority: &str, content: &str) -> String {
    json!({"step_index": step, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
        "created_at": at(step as u32),
        "content": format!("The following message was sent to you.\n<SYSTEM_MESSAGE>\n[Message] timestamp={} sender={sender} priority={priority} content={content}\n</SYSTEM_MESSAGE>", at(step as u32))})
    .to_string()
}

fn report(step: u64, child: &str, text: &str) -> String {
    system(step, child, "MESSAGE_PRIORITY_HIGH", text)
}

/// Folds `lines` cold, then resumed at every point a durable resume can take, and checks each
/// resume folds to the cold blocks; returns the cold fold.
fn every_resume_point(lines: &[String]) -> Vec<Block> {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &AntigravityAdapter;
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
    assert!(
        resumed > 1,
        "the fold must offer resume points inside the session"
    );
    expected
}

/// Whether each child reads running, as the Agents pane is given it (the session's live header)
/// and as the sub-agent index has it.
fn running(blocks: &[Block], child: &str) -> (bool, bool) {
    let meta = SessionMeta::build(blocks);
    let header = meta
        .children
        .iter()
        .filter(|c| c.id == child)
        .map(|c| c.running)
        .collect::<Vec<_>>();
    assert_eq!(header.len(), 1, "one Agents pane row for {child}");
    let index = build_sub_agents(blocks);
    (header[0], !index[child].status.is_terminal())
}

fn dones(blocks: &[Block]) -> Vec<(&str, &str, &str, AgentStatus, Option<&str>)> {
    blocks
        .iter()
        .flat_map(|block| match block {
            Block::Thinking { tools, .. } => tools.as_slice(),
            other => std::slice::from_ref(other),
        })
        .filter_map(|block| match block {
            Block::AgentDone {
                agent_id,
                agent_type,
                description,
                status,
                result,
            } => Some((
                agent_id.as_str(),
                agent_type.as_str(),
                description.as_str(),
                *status,
                result.as_deref(),
            )),
            _ => None,
        })
        .collect()
}

fn fold(lines: &[String]) -> Vec<Block> {
    let mut acc = SessionAccumulator::new(&AntigravityAdapter);
    let mut offset = 0;
    for line in lines {
        acc.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    acc.fold().0
}

#[test]
fn a_launched_sub_agent_runs_until_it_reports_back() {
    let lines = vec![
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher"), spawn("Reviewer")])),
        launched(2, RESEARCHER),
        launched(3, REVIEWER),
        // The reports come in a later turn than the launches, so a resume taken at that turn
        // has to carry the children the conversation launched.
        user(4, "Meanwhile, summarise the plan"),
        report(5, RESEARCHER, "Findings ready.\nThree adapters read the catalog."),
        system(
            6,
            "system",
            "MESSAGE_PRIORITY_HIGH",
            &format!("The subagent Reviewer (research) with id \"{REVIEWER}\" encountered an error and stopped."),
        ),
        user(7, "Thanks"),
    ];
    // Launched, nothing heard yet: both read running in the Agents pane and in the index.
    let launched_only = fold(&lines[..4]);
    assert_eq!(running(&launched_only, RESEARCHER), (true, true));
    assert_eq!(running(&launched_only, REVIEWER), (true, true));
    assert!(dones(&launched_only).is_empty());

    let blocks = every_resume_point(&lines);
    assert_eq!(running(&blocks, RESEARCHER), (false, false));
    assert_eq!(running(&blocks, REVIEWER), (false, false));
    let index = build_sub_agents(&blocks);
    assert_eq!(index[RESEARCHER].status, AgentStatus::Completed);
    assert_eq!(index[REVIEWER].status, AgentStatus::Failed);
    assert_eq!(
        dones(&blocks),
        vec![
            (
                RESEARCHER,
                "research",
                "Codebase Researcher",
                AgentStatus::Completed,
                Some("Findings ready.\nThree adapters read the catalog."),
            ),
            (
                REVIEWER,
                "research",
                "Reviewer",
                AgentStatus::Failed,
                Some(
                    format!("The subagent Reviewer (research) with id \"{REVIEWER}\" encountered an error and stopped.")
                        .as_str()
                ),
            ),
        ]
    );
}

#[test]
fn only_a_report_on_a_launched_child_ends_it() {
    let quoted = format!(
        "<SYSTEM_MESSAGE>\n[Message] timestamp={} sender={RESEARCHER} priority=MESSAGE_PRIORITY_HIGH content=done\n</SYSTEM_MESSAGE>",
        at(9)
    );
    let lines = vec![
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher"), spawn("No Id")])),
        launched(2, RESEARCHER),
        // A launch whose result names no child can never be reported on: it ends at once.
        generic(3, "DONE", "Created the subagent."),
        // A browser sub-agent's host facts, from the system, about this child: no end.
        system(
            4,
            "system",
            "MESSAGE_PRIORITY_LOW",
            &format!("[BROWSER_HOST_FACTS subagent={RESEARCHER}] viewport 1280x800"),
        ),
        // A report from a conversation this one never launched: no end, and no card.
        report(5, STRANGER, "I am done."),
        // The person quoting a report: their prompt, never the child's end.
        user(6, &quoted),
        // A model step's text carrying the same: no end either.
        generic(7, "DONE", &quoted),
        // A report whose wrapper is never closed is not the measured shape.
        json!({"step_index": 8, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
            "created_at": at(8), "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp={} sender={RESEARCHER} priority=MESSAGE_PRIORITY_HIGH content=cut", at(8))})
        .to_string(),
    ];
    let blocks = every_resume_point(&lines);
    assert_eq!(running(&blocks, RESEARCHER), (true, true));
    assert!(dones(&blocks).is_empty(), "{:?}", dones(&blocks));
    let no_id = blocks
        .iter()
        .flat_map(|block| match block {
            Block::Thinking { tools, .. } => tools.as_slice(),
            other => std::slice::from_ref(other),
        })
        .find_map(|block| match block {
            Block::SubAgent(sa) if sa.description == "No Id" => Some(sa),
            _ => None,
        })
        .expect("the launch that named no child");
    assert_eq!(no_id.status, AgentStatus::Unknown);
    assert_eq!(no_id.result.as_deref(), Some("Created the subagent."));

    // The user's cancel ends it as killed.
    let mut cancelled = lines.clone();
    cancelled.push(system(
        9,
        "system",
        "MESSAGE_PRIORITY_LOW",
        &format!("Subagent \"{RESEARCHER}\" has been explicitly canceled by the user and will be idle until you send it a message."),
    ));
    let blocks = every_resume_point(&cancelled);
    assert_eq!(running(&blocks, RESEARCHER), (false, false));
    assert_eq!(
        dones(&blocks),
        vec![(
            RESEARCHER,
            "research",
            "Codebase Researcher",
            AgentStatus::Killed,
            None
        )]
    );
}

/// A child the parent sends more work with `send_message` reports back once per round, and each
/// report is its own done line carrying that round's answer. Between a later `send_message` and
/// its report the child still reads ended: nothing in the engine opens an ended sub-agent again
/// (Claude's background agents read the same after a `SendMessage`), which #s909 leaves to a task
/// of its own. This case pins that, so the day it changes it changes here on purpose.
#[test]
fn a_continued_child_reports_each_round_and_reads_ended_between_them() {
    let lines = vec![
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher")])),
        launched(2, RESEARCHER),
        report(3, RESEARCHER, "Round one."),
        user(4, "Ask it to dig further"),
        planner(
            5,
            json!([{"name": "send_message", "args": {"Recipient": RESEARCHER, "Message": "dig further"}}]),
        ),
        generic(6, "DONE", "Message sent."),
        report(7, RESEARCHER, "Round two."),
    ];
    let between = fold(&lines[..7]);
    assert_eq!(running(&between, RESEARCHER), (false, false));
    let blocks = every_resume_point(&lines);
    assert_eq!(
        dones(&blocks),
        vec![
            (
                RESEARCHER,
                "research",
                "Codebase Researcher",
                AgentStatus::Completed,
                Some("Round one.")
            ),
            (
                RESEARCHER,
                "research",
                "Codebase Researcher",
                AgentStatus::Completed,
                Some("Round two.")
            ),
        ]
    );
}
