//! #s909: an Antigravity sub-agent runs in the background after its launch and reports back to
//! its parent in a `SYSTEM_MESSAGE` step, once per round of work (measured by the author of MR
//! !31885796 over 22 real conversations holding 16 sub-agents). So a launched child reads running
//! until that report, which ends it as completed, failed or cancelled, and it must read the same
//! cold and resumed at every point a durable resume can take, since the children a conversation
//! launched ride in the linker's cursor state.
//!
//! #s1279: so does a command that goes on in the background, whose end reaches the conversation the
//! same way. Its cases are at the end.
use claude_replay_agents::AntigravityAdapter;
use claude_replay_engine::engine::build_sub_agents;
use claude_replay_engine::engine::session::SessionMeta;
use claude_replay_engine::model::{AgentStatus, Block, ToolExecution, ToolStatus};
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
/// report is its own done line carrying that round's answer. #s912: from a message that reached
/// it until its next report the child reads running again, as a Claude agent a `SendMessage`
/// resumed does; a send that failed, one to a recipient this conversation never launched, one by
/// the child's role rather than its id, and a broadcast open nothing. Each state reads the same
/// from every resume point.
#[test]
fn a_continued_child_reports_each_round_and_reads_running_between_them() {
    let send = |step, to: &str| {
        planner(
            step,
            json!([{"name": "send_message", "args": {"Recipient": to, "Message": "dig further"}}]),
        )
    };
    let lines = vec![
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher")])),
        launched(2, RESEARCHER),
        report(3, RESEARCHER, "Round one."),
        user(4, "Ask it to dig further"),
        send(5, RESEARCHER),
        generic(6, "DONE", "Message sent."),
        report(7, RESEARCHER, "Round two."),
    ];
    // Five lines end at the turn's opener, which offers no resume point inside them.
    assert_eq!(running(&fold(&lines[..5]), RESEARCHER), (false, false));
    for (upto, want) in [(6, false), (7, true), (8, false)] {
        let blocks = every_resume_point(&lines[..upto]);
        assert_eq!(
            running(&blocks, RESEARCHER),
            (want, want),
            "after {upto} lines"
        );
    }
    // A send that failed, one to a conversation this one never launched, one by the role it
    // was launched under (the CLI takes an id), and a broadcast.
    let mut failed = lines.clone();
    failed[6] = generic(6, "ERROR", "No such recipient.");
    for to in [STRANGER, "Codebase Researcher", "@children"] {
        let mut other = lines.clone();
        other[5] = send(5, to);
        let blocks = every_resume_point(&other[..7]);
        assert_eq!(running(&blocks, RESEARCHER), (false, false), "{to}");
    }
    let blocks = every_resume_point(&failed[..7]);
    assert_eq!(running(&blocks, RESEARCHER), (false, false));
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

/// #s912: a round can end with the child going idle rather than messaging its caller, which the
/// CLI reports from `sender=system` with the id unquoted (the strings of agy 1.5.25): with its
/// last response, a completed round carrying that text; without one, an ended round whose outcome
/// is unknown. Either ends the round a send started, so the child does not read running for good.
#[test]
fn a_child_that_goes_idle_ends_its_round() {
    let send = planner(
        5,
        json!([{"name": "send_message", "args": {"Recipient": RESEARCHER, "Message": "dig further"}}]),
    );
    let mut lines = vec![
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher")])),
        launched(2, RESEARCHER),
        report(3, RESEARCHER, "Round one."),
        user(4, "Ask it to dig further"),
        send,
        generic(6, "DONE", "Message sent."),
    ];
    let idle = |text: &str| system(7, "system", "MESSAGE_PRIORITY_HIGH", text);
    let gone = format!(
        "Subagent {RESEARCHER} has gone idle. This was the subagent's most recent response: Found two callers."
    );
    let silent = format!(
        "Subagent {RESEARCHER} went idle without reporting anything back. Check its work, or send it a message at that id asking it to report back."
    );
    for (text, status, result) in [
        (
            gone.as_str(),
            AgentStatus::Completed,
            Some("Found two callers."),
        ),
        (silent.as_str(), AgentStatus::Unknown, None),
    ] {
        lines.truncate(7);
        lines.push(idle(text));
        let blocks = every_resume_point(&lines);
        assert_eq!(running(&blocks, RESEARCHER), (false, false), "{text}");
        let last = dones(&blocks).pop().unwrap();
        assert_eq!((last.3, last.4), (status, result), "{text}");
    }
    // Only a child this conversation launched, and only the CLI's wording, its id unquoted.
    for text in [
        format!(
            "Subagent {STRANGER} has gone idle. This was the subagent's most recent response: x"
        ),
        format!("Subagent {RESEARCHER} has gone quiet."),
        format!("Subagent \"{RESEARCHER}\" has gone idle."),
    ] {
        lines.truncate(7);
        lines.push(idle(&text));
        let blocks = every_resume_point(&lines);
        assert_eq!(running(&blocks, RESEARCHER), (true, true), "{text}");
    }
    // An idle notice ends only a round still open: after the child's own report it draws no
    // second done line, nor after another idle notice, until a send opens a round again.
    lines.truncate(7);
    lines.push(report(7, RESEARCHER, "Round two."));
    lines.push(system(8, "system", "MESSAGE_PRIORITY_HIGH", &gone));
    let blocks = every_resume_point(&lines);
    assert_eq!(dones(&blocks).len(), 2, "{:?}", dones(&blocks));
    assert_eq!(dones(&blocks)[1].4, Some("Round two."));
    // Across a resume point: a turn between the report and the notice.
    lines.truncate(8);
    lines.push(user(8, "Anything else?"));
    lines.push(system(9, "system", "MESSAGE_PRIORITY_HIGH", &gone));
    assert_eq!(dones(&every_resume_point(&lines)).len(), 2);
    lines.truncate(7);
    lines.push(idle(&silent));
    lines.push(system(8, "system", "MESSAGE_PRIORITY_HIGH", &gone));
    assert_eq!(dones(&every_resume_point(&lines)).len(), 2);
    lines.push(planner(
        9,
        json!([{"name": "send_message", "args": {"Recipient": RESEARCHER, "Message": "once more"}}]),
    ));
    lines.push(generic(10, "DONE", "Message sent."));
    lines.push(system(11, "system", "MESSAGE_PRIORITY_HIGH", &gone));
    let blocks = every_resume_point(&lines);
    assert_eq!(dones(&blocks).len(), 3);
    assert_eq!(running(&blocks, RESEARCHER), (false, false));
    // A child that went idle without a word and reports after all: its report is drawn, and the
    // round reads completed with that answer.
    lines.truncate(7);
    lines.push(idle(&silent));
    lines.push(report(8, RESEARCHER, "Late answer."));
    let blocks = every_resume_point(&lines);
    let last = dones(&blocks).pop().unwrap();
    assert_eq!(
        (last.3, last.4),
        (AgentStatus::Completed, Some("Late answer."))
    );
    assert_eq!(
        build_sub_agents(&blocks)[RESEARCHER].status,
        AgentStatus::Completed
    );
    assert_eq!(running(&blocks, RESEARCHER), (false, false));
}

/// #s912: a child that goes idle in the round its launch started, never sent more work, ends
/// there with its last response (before, it read running for good); and a send in the same turn
/// as the report it follows, with no prompt between, reopens the child until its next report.
#[test]
fn a_first_round_idle_ends_the_child_and_a_send_in_the_reporting_turn_reopens_it() {
    let idle = format!(
        "Subagent {RESEARCHER} has gone idle. This was the subagent's most recent response: Found two callers."
    );
    let lines = vec![
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher")])),
        launched(2, RESEARCHER),
        user(3, "Wait for it"),
        system(4, "system", "MESSAGE_PRIORITY_HIGH", &idle),
    ];
    // Four lines end at the turn's opener, which offers no resume point inside them.
    assert_eq!(running(&fold(&lines[..4]), RESEARCHER), (true, true));
    let blocks = every_resume_point(&lines);
    assert_eq!(running(&blocks, RESEARCHER), (false, false));
    assert_eq!(
        dones(&blocks),
        vec![(
            RESEARCHER,
            "research",
            "Codebase Researcher",
            AgentStatus::Completed,
            Some("Found two callers.")
        )]
    );

    // The report, the send and the next report in one turn; the prompt before them is the resume
    // point.
    let lines = [
        user(0, "Audit the module"),
        planner(1, json!([spawn("Codebase Researcher")])),
        launched(2, RESEARCHER),
        user(3, "Carry on"),
        report(4, RESEARCHER, "Round one."),
        planner(
            5,
            json!([{"name": "send_message", "args": {"Recipient": RESEARCHER, "Message": "dig further"}}]),
        ),
        generic(6, "DONE", "Message sent."),
        report(7, RESEARCHER, "Round two."),
    ];
    for (upto, want) in [(5, false), (6, false), (7, true), (8, false)] {
        let blocks = every_resume_point(&lines[..upto]);
        assert_eq!(
            running(&blocks, RESEARCHER),
            (want, want),
            "after {upto} lines"
        );
    }
}

// #s1279: a command that goes on in the background. Its call's result says only that it went there,
// and its end comes later as a `SYSTEM_MESSAGE` step the task itself sends. The shapes are agy
// 1.6.4's, measured on eight tasks of made-up commands.
const CONVERSATION: &str = "dddddddd-1111-2222-3333-444444444444";

fn task(n: u64) -> String {
    format!("{CONVERSATION}/task-{n}")
}

fn command(line: &str) -> serde_json::Value {
    json!({"name": "run_command", "args": {"CommandLine": line}})
}

/// The result of a call that went on in the background: the task takes its number from the step.
fn backgrounded(step: u64, line: &str) -> String {
    generic(
        step,
        "RUNNING",
        &format!(
            "Created At: {}\nTool is running as a background task with task id: {}\nTask Description: {line}\nTask logs are available at: file:///tmp/tasks/task-{step}.log",
            at(step as u32),
            task(step)
        ),
    )
}

/// The end of a background task, `how` it went and what the client says under it.
fn ended(step: u64, n: u64, how: &str, result: &str) -> String {
    report(
        step,
        &task(n),
        &format!(
            "Task id \"{}\" {how} with result:\n{result}\nLog: file:///tmp/tasks/task-{n}.log",
            task(n)
        ),
    )
}

fn flat(blocks: &[Block]) -> Vec<&Block> {
    blocks
        .iter()
        .flat_map(|block| match block {
            Block::Thinking { tools, .. } => tools.as_slice(),
            other => std::slice::from_ref(other),
        })
        .collect()
}

type Outcome = Option<(Option<ToolStatus>, Option<i32>, Option<u64>)>;

fn outcome(execution: &Option<ToolExecution>) -> Outcome {
    execution.map(|e| (e.status, e.exit_code, e.duration.map(|d| d.secs)))
}

/// How the call of `line` reads: the end is a row, so a call that went on in the background never
/// says how it ended, whether its turn is still open or not.
fn call(blocks: &[Block], line: &str) -> Outcome {
    let found: Vec<_> = flat(blocks)
        .into_iter()
        .filter_map(|block| match block {
            Block::ToolUse {
                target, execution, ..
            } if target == line => Some(outcome(execution)),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "one call of {line}");
    found[0]
}

/// The rows of background ends, in order: what each was, how it ended, what it printed.
fn ends(blocks: &[Block]) -> Vec<(Option<&str>, Outcome, Option<&str>)> {
    flat(blocks)
        .into_iter()
        .filter_map(|block| match block {
            Block::TaskDelivery(d) => {
                assert!(d.mid_turn && d.stated.is_none() && !d.cut, "{d:?}");
                Some((
                    d.description.as_deref(),
                    outcome(&d.execution),
                    d.output.as_deref(),
                ))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_background_commands_end_is_a_row_with_how_it_went_and_what_it_printed() {
    use ToolStatus::{Cancelled, Completed, Failed};
    let lines = vec![
        user(0, "Run them in the background"),
        planner(
            1,
            json!([
                command("make ok"),
                command("make bad"),
                command("make quiet"),
                command("make long"),
                command("make held"),
                command("make on")
            ]),
        ),
        backgrounded(2, "make ok"),
        backgrounded(3, "make bad"),
        backgrounded(4, "make quiet"),
        backgrounded(5, "make long"),
        backgrounded(6, "make held"),
        backgrounded(7, "make on"),
        // Ends come in any order. This one printed lines that look like the client's own.
        ended(8, 2, "finished", "Duration: 6s\nCommand exited with code 0.\n\nCommand output:\nDuration: 9s\r\nCommand exited with code 1.\r\n"),
        ended(9, 6, "was canceled", "Tool execution was canceled"),
        ended(10, 5, "finished", "The tool's output was truncated due to being too long. You can find the full output in a file at file:///tmp/steps/5/output.txt.\n\nHere is a preview with the middle of the output truncated:\nDuration: 1h2m5s\nCommand exited with code 5.\n\nCommand output:\nfirst\r\n\n<truncated 6654 bytes>\nlast\r\n"),
        // A task of some other conversation: no call here started it.
        report(11, "eeeeeeee-1111-2222-3333-444444444444/task-3", "Task id \"eeeeeeee-1111-2222-3333-444444444444/task-3\" finished with result:\nDuration: 1s\nCommand exited with code 9.\n\nNo output from the command."),
        // A sender that tells another task's end is not the task: nothing is read from it.
        report(12, &task(3), &format!("Task id \"{}\" finished with result:\nDuration: 1s\nCommand exited with code 9.\n\nNo output from the command.", task(7))),
        planner(13, json!([])),
        ended(14, 4, "finished", "Duration: 8s\nCommand exited with code 6.\n\nNo output from the command."),
        ended(15, 3, "finished", "Duration: 9s\nCommand exited with code 4.\n\nCommand output:\n\u{1b}[31mbad-line\u{1b}[0m\r\nbad-err\r\n"),
        // The same end told once more changes nothing.
        ended(16, 3, "finished", "Duration: 1s\nCommand exited with code 0.\n\nNo output from the command."),
        user(17, "Thanks"),
        planner(18, json!([])),
        user(19, "Bye"),
    ];
    let blocks = every_resume_point(&lines);
    let ok = Some((Some(Completed), Some(0), Some(6)));
    let bad = Some((Some(Failed), Some(4), Some(9)));
    let quiet = Some((Some(Failed), Some(6), Some(8)));
    let long = Some((Some(Failed), Some(5), Some(3725)));
    let held = Some((Some(Cancelled), None, None));
    for line in ["ok", "bad", "quiet", "long", "held", "on"] {
        assert_eq!(call(&blocks, &format!("make {line}")), None, "{line}");
    }
    // Nothing told the end of `make on`, so it has no row.
    assert_eq!(
        ends(&blocks),
        vec![
            (
                Some("make ok"),
                ok,
                Some("Duration: 9s\nCommand exited with code 1.")
            ),
            (Some("make held"), held, None),
            (
                Some("make long"),
                long,
                Some("The tool's output was truncated due to being too long. You can find the full output in a file at file:///tmp/steps/5/output.txt.\n\nHere is a preview with the middle of the output truncated:\n\nfirst\n\n<truncated 6654 bytes>\nlast")
            ),
            (Some("make quiet"), quiet, None),
            (Some("make bad"), bad, Some("bad-line\nbad-err")),
        ]
    );
}

/// The end can come after the turn that started the command has closed: the same row, where it came.
#[test]
fn a_background_commands_end_in_a_later_turn_is_its_row() {
    let lines = vec![
        user(0, "Start it"),
        planner(1, json!([command("make slow")])),
        backgrounded(2, "make slow"),
        user(3, "And now something else"),
        planner(4, json!([command("true")])),
        generic(
            5,
            "DONE",
            "Created At: x\nCommand exited with code 0.\n\nNo output from the command.",
        ),
        user(6, "And a third thing"),
        ended(
            7,
            2,
            "finished",
            "Duration: 5s\nCommand exited with code 3.\n\nCommand output:\nlate",
        ),
    ];
    let blocks = every_resume_point(&lines);
    let late = Some((Some(ToolStatus::Failed), Some(3), Some(5)));
    assert_eq!(call(&blocks, "make slow"), None);
    assert_eq!(ends(&blocks), vec![(Some("make slow"), late, Some("late"))]);
}

/// #s1337: the notice the client sends once a session goes on after the client went away. It ends every
/// command still running, and the sub-agents too when it says so.
#[test]
fn the_notice_that_everything_was_stopped_ends_each_command_and_sub_agent_still_running() {
    let told = |children: bool| {
        let notice = match children {
            true => "[Notice] All your subagents and background tasks have been stopped due to a restart (v1. 2). If you want a subagent to continue working, it needs to be revived by sending it a new message. If resuming work, please check on status and restart as needed.",
            false => "[Notice] All your background tasks have been stopped due to a restart (v1. 2). Interrupted subagents are being resumed automatically and may report back on their own. Please resume your work and restart tasks as needed.",
        };
        vec![
            user(0, "Run them"),
            planner(
                1,
                json!([
                    command("make a"),
                    command("make b"),
                    spawn("Codebase Researcher")
                ]),
            ),
            backgrounded(2, "make a"),
            backgrounded(3, "make b"),
            launched(4, RESEARCHER),
            planner(5, json!([command("make done")])),
            backgrounded(6, "make done"),
            ended(
                7,
                6,
                "finished",
                "Duration: 5s\nCommand exited with code 0.\n\nNo output from the command.",
            ),
            user(8, "Go on"),
            system(9, "system", "MESSAGE_PRIORITY_HIGH", notice),
        ]
    };
    let stopped = Some((Some(ToolStatus::Cancelled), None, None));
    let done = Some((Some(ToolStatus::Completed), Some(0), Some(5)));
    for children in [true, false] {
        let mut lines = told(children);
        assert_eq!(running(&fold(&lines[..9]), RESEARCHER), (true, true));
        let said = match children {
            true => "All your subagents and background tasks have been stopped due to a restart (v1. 2).",
            false => "All your background tasks have been stopped due to a restart (v1. 2).",
        };
        let rows = vec![
            (Some("make done"), done, None),
            (Some("make a"), stopped, Some(said)),
            (Some("make b"), stopped, Some(said)),
        ];
        let blocks = every_resume_point(&lines);
        assert_eq!(ends(&blocks), rows);
        assert_eq!(running(&blocks, RESEARCHER), (!children, !children));
        let round = (
            RESEARCHER,
            "research",
            "Codebase Researcher",
            AgentStatus::Stopped,
            None,
        );
        let rounds = if children { vec![round] } else { vec![] };
        assert_eq!(dones(&blocks), rounds);
        // Sent once more, or an end told after it: neither changes anything.
        lines.push(system(
            10,
            "system",
            "MESSAGE_PRIORITY_HIGH",
            match children {
                true => {
                    "[Notice] All your subagents and background tasks have been stopped due to it."
                }
                false => "[Notice] All your background tasks have been stopped due to it.",
            },
        ));
        lines.push(ended(11, 2, "was canceled", "Tool execution was canceled"));
        let blocks = every_resume_point(&lines);
        assert_eq!((ends(&blocks), dones(&blocks)), (rows, rounds));
        if children {
            // A message to the sub-agent opens it again.
            lines.push(planner(12, json!([{"name": "send_message", "args": {"Recipient": RESEARCHER, "Message": "go on"}}])));
            lines.push(generic(13, "DONE", "Message sent."));
            assert_eq!(
                running(&every_resume_point(&lines), RESEARCHER),
                (true, true)
            );
            lines.push(report(14, RESEARCHER, "Round two."));
            assert_eq!(
                running(&every_resume_point(&lines), RESEARCHER),
                (false, false)
            );
        }
    }
    // The same words from anyone but the client end nothing.
    let mut lines = told(true);
    lines.truncate(9);
    lines.push(report(
        9,
        "ffffffff-1111-2222-3333-444444444444",
        "[Notice] All your background tasks have been stopped due to me.",
    ));
    let blocks = every_resume_point(&lines);
    assert_eq!(ends(&blocks), vec![(Some("make done"), done, None)]);
    assert_eq!(running(&blocks, RESEARCHER), (true, true));
}

/// An end worded another way than was measured says that it ended and how it was worded, and
/// claims no outcome; one that says neither `finished` nor `was canceled` is not read at all.
#[test]
fn an_end_off_the_measured_shape_claims_no_outcome() {
    let lines = vec![
        user(0, "Run them"),
        planner(1, json!([command("make a"), command("make b")])),
        backgrounded(2, "make a"),
        backgrounded(3, "make b"),
        ended(
            4,
            2,
            "finished",
            "It took a while.\nCommand exited with code 0.",
        ),
        ended(
            5,
            3,
            "was put aside",
            "Duration: 5s\nCommand exited with code 0.\n\nNo output from the command.",
        ),
        user(6, "Thanks"),
        planner(7, json!([])),
        user(8, "Bye"),
    ];
    let blocks = every_resume_point(&lines);
    let unknown = Some((Some(ToolStatus::Unknown), None, None));
    assert_eq!(call(&blocks, "make a"), None);
    assert_eq!(call(&blocks, "make b"), None);
    assert_eq!(
        ends(&blocks),
        vec![(
            Some("make a"),
            unknown,
            Some("It took a while.\nCommand exited with code 0.")
        )]
    );
}
