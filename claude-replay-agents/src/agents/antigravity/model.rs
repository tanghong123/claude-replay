//! Decode the plaintext trajectory log produced by Antigravity CLI.

use claude_replay_engine::seam::{
    epoch_secs, note_unknown, parse_path_timed_for, strip_ansi, unknown_watching_keys, AgentStatus,
    Block, CoverageField, Elision, LinePreprocessor, Message, Metrics, NoteKind, PreprocessedLine,
    Shaping, SubAgent, TaskDelivery, ToolDuration, ToolExecution, ToolStatus, UnknownAt, UsdCost,
};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub(crate) const ELISION: Elision = Elision::Keys(&[&["media", "data"]]);

pub(crate) fn is_step(value: &Value) -> bool {
    value["step_index"].is_u64()
        && value["created_at"].is_string()
        && value["source"].is_string()
        && value["type"].is_string()
        && value["status"].is_string()
}

// The JSONL projection has carried these keys. Optional fields can be absent.
const STEP_KEYS: &[&str] = &[
    "step_index",
    "created_at",
    "source",
    "type",
    "status",
    "content",
    "error",
    "exit_code",
    "thinking",
    "tool_calls",
    "model",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "media",
    // Not read (#s1275). agy 1.6.4 writes it on every PLANNER_RESPONSE in transcript_full.jsonl:
    // an opaque id of the API response the step came from, distinct on every step measured. The
    // page has nothing to say with it, and the cost does not need it: `MetricsAcc::usage_id`
    // already names each usage by its step index, unique in a conversation.
    "response_id",
];

fn note_shape(value: &Value) {
    // The line preprocessor has no transcript path. AGY steps carry neither a
    // trajectory ID nor a client version, so the report has no clickable example.
    let note = |at, name: &str| note_unknown("antigravity", at, name, None, None);
    if !is_step(value) {
        note(UnknownAt::RecordType, "invalid step envelope");
        return;
    }
    let kind = value["type"].as_str().unwrap_or_default();
    let kind = &kind[..kind.char_indices().nth(120).map_or(kind.len(), |(i, _)| i)];
    match kind {
        "GENERIC" if value["source"] != "MODEL" => {
            note(UnknownAt::RecordType, "GENERIC with unexpected source");
        }
        "USER_INPUT" | "PLANNER_RESPONSE" | "GENERIC" | "ERROR_MESSAGE" | "SYSTEM_MESSAGE" => {}
        other => note(UnknownAt::RecordType, other),
    }
    if !unknown_watching_keys() {
        return;
    }
    if let Some(fields) = value.as_object() {
        for key in fields
            .keys()
            .filter(|key| !STEP_KEYS.contains(&key.as_str()))
        {
            note(UnknownAt::RecordKey, &format!("{kind}.{key}"));
        }
    }
    for (key, is_expected) in [
        ("model", Value::is_string as fn(&Value) -> bool),
        ("tool_calls", Value::is_array),
        ("input_tokens", |v: &Value| v.is_u64()),
        ("output_tokens", |v: &Value| v.is_u64()),
        ("cache_read_tokens", |v: &Value| v.is_u64()),
        ("cache_write_tokens", |v: &Value| v.is_u64()),
        ("exit_code", |v: &Value| exit_code_of(v).is_some()),
    ] {
        if value.get(key).is_some_and(|field| !is_expected(field)) {
            note(
                UnknownAt::RecordKey,
                &format!("{kind}.{key} (unexpected type)"),
            );
        }
    }
}

pub(super) fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().filter(|s| !s.trim().is_empty())
}

pub(super) fn user_text(value: &Value) -> Option<&str> {
    if value["type"] != "USER_INPUT" {
        return None;
    }
    let text = field(value, "content")?;
    let prompt = text
        .trim_start()
        .strip_prefix("<USER_REQUEST>")
        .and_then(|body| body.split_once("</USER_REQUEST>"))
        .filter(|(_, rest)| {
            rest.trim().is_empty() || rest.trim_start().starts_with("<ADDITIONAL_METADATA>")
        })
        .map_or(text, |(prompt, _)| prompt);
    let prompt = prompt.trim();
    (!prompt.is_empty()).then_some(prompt)
}

fn tool_id(step: u64, ordinal: usize) -> String {
    format!("agy-{step}-{ordinal}")
}

fn calls(value: &Value) -> impl Iterator<Item = (usize, &Value)> {
    value["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, call)| field(call, "name").is_some())
}

fn timestamp(value: &Value) -> Option<f64> {
    field(value, "created_at").and_then(epoch_secs)
}

pub(crate) fn decode_line(line: &str, out: &mut Vec<Message>) {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if !is_step(&value) {
        return;
    }
    let ts = timestamp(&value);
    out.push(Message::LineStart(ts));
    match value["type"].as_str() {
        Some("USER_INPUT") => {
            if let Some(text) = user_text(&value) {
                out.push(Message::UserText { text: text.into() });
            }
        }
        Some("PLANNER_RESPONSE") => {
            if let Some(text) = field(&value, "thinking") {
                out.push(Message::Thinking {
                    text: text.into(),
                    ts,
                });
            }
            if let Some(text) = field(&value, "content") {
                out.push(Message::AssistantText(text.into()));
            }
            let step = value["step_index"].as_u64().unwrap_or_default();
            for (ordinal, call) in calls(&value) {
                out.push(Message::ToolUse {
                    id: tool_id(step, ordinal),
                    name: call["name"].as_str().unwrap_or_default().into(),
                    input: call["args"].clone(),
                    cwd: String::new(),
                });
            }
        }
        Some("ERROR_MESSAGE") => {
            if let Some(text) = field(&value, "error").or_else(|| field(&value, "content")) {
                out.push(Message::SystemNote {
                    text: text.into(),
                    kind: NoteKind::Failure,
                });
            }
        }
        _ => {}
    }
}

/// The exit code as agy 1.6.4 writes it beside the result text: a whole number, signed. What the
/// fold cannot read here is what `note_shape` reports, since both ask this.
fn exit_code_of(value: &Value) -> Option<i32> {
    value.as_i64().and_then(|code| i32::try_from(code).ok())
}

/// The exit code a `run_command` result carries as a key of its own (#s1274). It is read on a
/// `DONE` step only: what the key holds on a running, canceled or failed step was never seen, so
/// such a step reads as it did before the key.
fn recorded_exit_code(step: &Value) -> Option<i32> {
    (step["status"] == "DONE")
        .then(|| step.get("exit_code").and_then(exit_code_of))
        .flatten()
}

fn parse_command_exit_code(text: &str) -> Option<i32> {
    // Antigravity formats `run_command` results with optional timestamp header lines and an
    // optional two-line truncation notice wrapper followed directly by `Command exited with
    // code N.`. Inspect only that header block so arbitrary command stdout containing that text
    // cannot trigger a false failure.
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Created At:")
            || trimmed.starts_with("Completed At:")
            || trimmed.starts_with("The tool's output was truncated due to being too long.")
            || trimmed.starts_with("Here is a preview with the middle of the output truncated:")
        {
            continue;
        }
        let rest = trimmed.strip_prefix("Command exited with code ")?;
        let digits = rest.strip_suffix('.').unwrap_or(rest);
        return digits.parse::<i32>().ok();
    }
    None
}

/// Extract the child `conversationId` from an `invoke_subagent` `GENERIC` tool result
/// (`Created the following subagent:\n{ "conversationId": "<uuid>", ... }`).
fn parse_subagent_id(text: &str) -> Option<String> {
    let json_part = text
        .split_once("Created the following subagent:")
        .map(|(_, rest)| rest.trim())
        .or_else(|| {
            let trimmed = text.trim();
            trimmed.starts_with('{').then_some(trimmed)
        })?;
    let value = serde_json::Deserializer::from_str(json_part)
        .into_iter::<Value>()
        .next()?
        .ok()?;
    value
        .get("conversationId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Whether a linked `GENERIC` tool result succeeded (`Some(false)`), failed (`Some(true)`), or
/// has no decided outcome (`None`, such as `RUNNING`, user-`CANCELED`, or a `DONE` `run_command`
/// with neither an `exit_code` key nor a `Command exited with code N.` header line). The key goes
/// first: the header is a sentence the client may reword, and all that clients to 1.5.27 write.
fn result_is_error(value: &Value, text: Option<&str>, is_command: bool) -> Option<bool> {
    match value["status"].as_str() {
        Some("ERROR" | "INVALID") => Some(true),
        Some("DONE") => {
            if field(value, "error").is_some() {
                return Some(true);
            }
            if is_command {
                return recorded_exit_code(value)
                    .or_else(|| text.and_then(parse_command_exit_code))
                    .map(|code| code != 0);
            }
            Some(false)
        }
        _ => None,
    }
}

/// The launched child a `send_message`'s `Recipient` names (#s912): its conversation id, as the
/// CLI's own schema has it (agy 1.5.25: "Conversation ID of the agent to message, or '@children'
/// to broadcast to all active direct subagents"). A recipient that names no child this
/// conversation launched (its parent, a conversation launched elsewhere) resumes nothing, and so
/// does a broadcast: one call resumes one agent, so the children a broadcast puts back to work
/// read ended until each reports again. No transcript on denali sends a message.
fn child_named(children: &[(String, String)], to: &str) -> Option<String> {
    let to = to.trim();
    children
        .iter()
        .find(|(id, _)| !to.is_empty() && id == to)
        .map(|(id, _)| id.clone())
}

/// What a planner step's call is, as far as linking its result needs to know.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Call {
    /// `run_command`, whose result carries the exit code, as a key or in its header.
    Command,
    /// `invoke_subagent`, with the `Role` its args name: the child it launches reports back
    /// later, and its done line names it by that role.
    Spawn(String),
    /// `send_message`, with the `Recipient` its args name (#s912): sent to a child that
    /// reported, it starts that child's next round, which its next report ends.
    Send(String),
    Other,
}

/// A report a parent's `SYSTEM_MESSAGE` step makes about one of its sub-agents.
#[derive(Debug, PartialEq)]
struct Report<'a> {
    child: &'a str,
    status: AgentStatus,
    result: Option<&'a str>,
    /// One of the CLI's notices of a child gone idle (#s912), which ends only a round still open.
    idle: bool,
}

/// Read a parent's `SYSTEM_MESSAGE` step for what it says about a sub-agent. Measured by the
/// author of MR !31885796 over 22 real conversations holding 16 sub-agents: such a step comes
/// from `source: SYSTEM`, its `content` wraps one `<SYSTEM_MESSAGE>…</SYSTEM_MESSAGE>` whose
/// first line is `[Message] timestamp=<RFC3339> sender=<sender> priority=<priority> content=…`,
/// and the text runs on to the closing tag. A child reports back once per round of work (the
/// launch and each `send_message` to it, 38 of 38 reports naming it as the sender); an error
/// or a cancel comes from `sender=system` in two fixed wordings that name the child by id in
/// quotes. Everything else, the browser host facts a browser sub-agent sends (`sender=system`,
/// `[BROWSER_HOST_FACTS subagent=<id>] …`) among them, says nothing about a child's state.
///
/// A step holds ONE message (every one of the 38 reports measured was a step of its own), so
/// only the first header after the open tag is read, and the text runs to the LAST closing tag,
/// which a report quoting the tag keeps whole. The header is the open tag's that a header
/// follows, so a preamble naming the tag does not hide it. Anything off the measured shape (a
/// header split otherwise, another wording of an error or a cancel) reads as no report, which
/// leaves the child running rather than ending it on a guess.
///
/// #s912 adds two `sender=system` wordings that NO TRANSCRIPT HAS SHOWN: they are read from the
/// strings of the installed CLI (agy 1.5.25), and none of the 38 reports measured was one. A child
/// that stops without sending its caller a message is reported as `Subagent <id> has gone idle.
/// This was the subagent's most recent response: <text>` (completed, that text its result) or
/// `Subagent <id> went idle without reporting anything back. …` (ended, the outcome unknown), the
/// id unquoted, so it is all that comes before the wording, and only a launched child's exact
/// conversation id is taken (a quoted one goes to the cancel's branch, which refuses it). Once a
/// send can put a child back to work, a round that ends this way would otherwise leave it running
/// for good. Whether the CLI also sends one after a round the child reported is not known, so the
/// linker lets one end only a round still open. Three cases it cannot tell: a round a broadcast to
/// `@children` started is not open (one call resumes one agent), so its idle notice, and the
/// response it carries, draw nothing; a notice of round N that arrives after the send that
/// opens round N+1 ends N+1 early (#s921); and an idle notice that arrives after the one that
/// everything was stopped ([`all_stopped`]) draws nothing either, its round being closed.
fn report(content: &str) -> Option<Report<'_>> {
    let (sender, text) = message(content)?;
    if sender != "system" {
        return Some(Report {
            child: sender,
            status: AgentStatus::Completed,
            result: (!text.is_empty()).then_some(text),
            idle: false,
        });
    }
    // The cancel names the child in quotes; an idle notice, unquoted, never reaches here.
    if let Some(after) = text.strip_prefix("Subagent \"") {
        let (child, tail) = after.split_once('"')?;
        return tail
            .starts_with(" has been explicitly canceled by the user")
            .then_some(Report {
                child,
                status: AgentStatus::Killed,
                result: None,
                idle: false,
            });
    }
    // The id is what comes before the wording; the linker takes it only where it is exactly the
    // conversation id of a child this conversation launched.
    if let Some(after) = text.strip_prefix("Subagent ") {
        if let Some((child, tail)) = after.split_once(" has gone idle.") {
            let response = tail
                .trim_start()
                .strip_prefix("This was the subagent's most recent response:")
                .map(str::trim)
                .filter(|r| !r.is_empty());
            return Some(Report {
                child,
                status: AgentStatus::Completed,
                result: response,
                idle: true,
            });
        }
        if let Some((child, _)) = after.split_once(" went idle without reporting anything back") {
            return Some(Report {
                child,
                status: AgentStatus::Unknown,
                result: None,
                idle: true,
            });
        }
    }
    if text.starts_with("The subagent ") {
        let (_, after) = text.split_once(" with id \"")?;
        let (child, tail) = after.split_once('"')?;
        return tail.starts_with(" encountered an error").then_some(Report {
            child,
            status: AgentStatus::Failed,
            result: Some(text),
            idle: false,
        });
    }
    None
}

/// The sender and the text of the one message a `SYSTEM_MESSAGE` step's `content` wraps (the
/// shape is `report`'s).
fn message(content: &str) -> Option<(&str, &str)> {
    const OPEN: &str = "<SYSTEM_MESSAGE>";
    fn token<'a>(rest: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
        let (value, rest) = rest.split_once(' ')?;
        (!value.is_empty() && !value.contains('\n'))
            .then_some(())
            .and_then(|()| rest.strip_prefix(key))
            .map(|rest| (value, rest))
    }
    let rest = content.match_indices(OPEN).find_map(|(at, _)| {
        content[at + OPEN.len()..]
            .trim_start()
            .strip_prefix("[Message] timestamp=")
    })?;
    let (rest, _) = rest.rsplit_once("</SYSTEM_MESSAGE>")?;
    let (_, rest) = token(rest, "sender=")?;
    let (sender, rest) = token(rest, "priority=")?;
    let (_, rest) = token(rest, "content=")?;
    Some((sender, rest.trim()))
}

/// A call that went on in the background, until its end is told.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct BackgroundTask {
    /// The client's id for it, `<conversation id>/task-<step>`.
    task: String,
    /// Whether a `run_command` started it, whose end has a shape.
    command: bool,
    /// What the client calls it: a command's own text, on one line.
    description: String,
}

/// The task id and the description a call's `RUNNING` result gives when the call went on in the
/// background (#s1279, agy 1.6.4): after its time line, `Tool is running as a background task with
/// task id: <id>`, `Task Description: <the command>` and `Task logs are available at: file://…`.
fn background_task(text: &str) -> Option<(&str, String)> {
    let head = text.trim_start();
    let rest = match head.strip_prefix("Created At:") {
        Some(_) => head.split_once('\n')?.1,
        None => head,
    };
    let rest = rest.strip_prefix("Tool is running as a background task with task id: ")?;
    let (task, rest) = rest.split_once('\n').unwrap_or((rest, ""));
    let said = rest
        .strip_prefix("Task Description: ")
        .map(|d| {
            d.rsplit_once("\nTask logs are available at:")
                .map_or(d, |(d, _)| d)
        })
        .unwrap_or_default();
    let line = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let task = task.trim();
    (!task.is_empty()).then(|| (task, line.chars().take(240).collect()))
}

/// What the client says of a background task's end.
#[derive(Debug, PartialEq)]
struct TaskEnd<'a> {
    task: &'a str,
    canceled: bool,
    /// What is under `with result:`.
    text: &'a str,
}

/// Read a `SYSTEM_MESSAGE` step's `content` for a background task's end (#s1279). Measured on
/// diablo, agy 1.6.4, 2026-12-26, eight tasks of made-up commands: the task itself is the sender,
/// and the text is `Task id "<task>" finished with result:` for a command that ended with any exit
/// code, or `Task id "<task>" was canceled with result:` for one the agent stopped (`manage_task`)
/// and for one that a signal ended. Whatever else a task says of itself, which is a first line that
/// opens with `Task` and names it in quotes, is a wording we have not seen, an end told in other words
/// among them (#s1335): it is reported and nothing is read from it. Only a task's own message is: an
/// agent writes to another in words of its own, under its conversation's id. A task still running when
/// the client goes away is ended by the notice it sends once the session goes on (`all_stopped`).
fn task_end(content: &str) -> Option<TaskEnd<'_>> {
    let (task, text) = message(content)?;
    let measured = text
        .strip_prefix("Task id \"")
        .and_then(|rest| rest.strip_prefix(task)?.strip_prefix("\" "))
        .and_then(|rest| {
            [
                ("finished with result:", false),
                ("was canceled with result:", true),
            ]
            .into_iter()
            .find_map(|(words, canceled)| Some((rest.strip_prefix(words)?, canceled)))
        });
    let Some((text, canceled)) = measured else {
        let first = text.lines().next().unwrap_or_default();
        let by_a_task = task
            .rsplit_once("/task-")
            .is_some_and(|(_, step)| step.parse::<u64>().is_ok());
        if by_a_task && first.starts_with("Task ") && first.contains(&format!("\"{task}\"")) {
            note_unknown(
                "antigravity",
                UnknownAt::RecordType,
                "SYSTEM_MESSAGE of a background task that neither finished nor was canceled",
                None,
                None,
            );
        }
        return None;
    };
    Some(TaskEnd {
        task,
        canceled,
        text: text.trim_start_matches(['\r', '\n']),
    })
}

/// The client's notice that it stopped everything a session had running, sent once the session goes
/// on after the client went away.
#[derive(Debug, PartialEq)]
struct AllStopped<'a> {
    /// Whether the sub-agents were stopped too, until a message to one opens it again.
    children: bool,
    /// The notice's own sentence, which says why.
    said: &'a str,
}

/// Read a `SYSTEM_MESSAGE` step's `content` for that notice (#s1337). The sender is `system`, and the
/// installed client (agy 1.6.4) holds two wordings: `[Notice] All your subagents and background tasks
/// have been stopped due to <why>. If you want a subagent to continue working, …`, which two sessions
/// on diablo have right after the next prompt, neither with a command running; and `[Notice] All your
/// background tasks have been stopped due to <why>. Interrupted subagents are being resumed
/// automatically …`, seen in none. The client's own reader of a transcript takes either as the end of
/// every command it keeps a list of, which leaves out those started as daemons. Here it ends those
/// too, as the notice says all.
fn all_stopped(content: &str) -> Option<AllStopped<'_>> {
    let (sender, text) = message(content)?;
    let rest = (sender == "system")
        .then(|| text.strip_prefix("[Notice] All your "))
        .flatten()?;
    let tasks = rest.strip_prefix("subagents and ");
    if !tasks
        .unwrap_or(rest)
        .starts_with("background tasks have been stopped")
    {
        note_unknown(
            "antigravity",
            UnknownAt::RecordType,
            "SYSTEM_MESSAGE notice about all of a session's tasks in another shape",
            None,
            None,
        );
        return None;
    }
    let line = text.lines().next().unwrap_or_default();
    let said = [" If you want a subagent", " Interrupted subagents are"]
        .into_iter()
        .find_map(|next| line.split_once(next))
        .map_or(line, |(said, _)| said);
    Some(AllStopped {
        children: tasks.is_some(),
        said: said.strip_prefix("[Notice] ").unwrap_or(said).trim_end(),
    })
}

/// A duration as Go writes one, which is how the client says how long a task ran: `26s`, `3m5s`,
/// `1h0m2s`. `None` for one worded another way; no time at all, `0s`, reads as zero.
fn go_duration(text: &str) -> Option<ToolDuration> {
    let (mut secs, mut digits) = (0u64, String::new());
    for c in text.trim().chars() {
        let unit = match c {
            '0'..='9' => {
                digits.push(c);
                continue;
            }
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let n: u64 = std::mem::take(&mut digits).parse().ok()?;
        secs = secs.checked_add(n.checked_mul(unit)?)?;
    }
    (digits.is_empty() && !text.trim().is_empty()).then_some(ToolDuration { secs, nanos: 0 })
}

/// The row a background task's end makes, as Claude Code's is (#s1221): it stands where the end
/// arrived and nothing goes on the call, whose turn may have closed by then.
///
/// Under `finished with result:` come the client's two lines on a long output it cut in the middle,
/// when it did; `Duration: 26s`; `Command exited with code N.`; then `Command output:` and what it
/// printed, or `No output from the command.`; and last `Log: file://<its log>`. The time and the
/// exit code are read above that mark alone, so a command that prints such lines itself says
/// nothing of how it ended. The exit code decides the outcome, and without one it is `Unknown`. A
/// canceled task was running, so it was stopped while it ran.
fn background_end(task: BackgroundTask, end: &TaskEnd<'_>) -> TaskDelivery {
    let text = match end.text.rsplit_once("\nLog: file://") {
        Some((text, log)) if !log.trim_end().contains('\n') => text,
        _ => end.text,
    };
    let lines: Vec<&str> = text.lines().collect();
    let mark = lines.iter().position(|line| {
        matches!(
            line.trim(),
            "Command output:" | "No output from the command."
        )
    });
    // Off the measured shape: the text is kept whole, and nothing is read from it.
    let (head, printed) = match mark.filter(|_| !end.canceled) {
        Some(at) => (&lines[..at], &lines[at + 1..]),
        None => (&lines[..0], &lines[..]),
    };
    let said = |line: &str, key: &str| line.trim().strip_prefix(key).map(str::to_owned);
    let time = head
        .iter()
        .find_map(|line| said(line, "Duration: "))
        .and_then(|d| go_duration(&d));
    let duration = time.filter(|d| d.secs > 0);
    let exit_code = head
        .iter()
        .find_map(|line| said(line, "Command exited with code "))
        .and_then(|code| code.trim_end_matches('.').parse::<i32>().ok());
    // Every end measured of a command that was not canceled gives its exit code and its time, so one
    // without a code or a time we can read is worded another way, wherever in it the wording differs.
    if (exit_code.is_none() || time.is_none()) && task.command && !end.canceled {
        note_unknown(
            "antigravity",
            UnknownAt::RecordType,
            "SYSTEM_MESSAGE of a background command's end in another shape",
            None,
            None,
        );
    }
    let status = match exit_code {
        _ if end.canceled => ToolStatus::Cancelled,
        Some(0) => ToolStatus::Completed,
        Some(_) => ToolStatus::Failed,
        None => ToolStatus::Unknown,
    };
    // What it printed, under the client's words on a cut where there are any.
    let output = head
        .iter()
        .filter(|line| {
            said(line, "Duration: ").is_none() && said(line, "Command exited with code ").is_none()
        })
        .chain(printed)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let output = strip_ansi(&output).trim_matches('\n').to_string();
    delivery(
        task,
        // The row's head when the client gave the task no description.
        match end.canceled {
            true => "A background task was canceled",
            false => "A background task ended",
        },
        (status, exit_code, duration),
        Some(output).filter(|o| !o.trim().is_empty() && o.trim() != "Tool execution was canceled"),
    )
}

/// The row of a background task that ended so: `(status, exit_code, duration)`.
fn delivery(
    task: BackgroundTask,
    line: &str,
    (status, exit_code, duration): (ToolStatus, Option<i32>, Option<ToolDuration>),
    output: Option<String>,
) -> TaskDelivery {
    let execution = ToolExecution {
        status: Some(status),
        exit_code,
        duration,
        outside_sandbox: false,
        hidden_failure: None,
        stop_timing_unknown: false,
        wait: None,
        allowed_by_hook: false,
    };
    TaskDelivery {
        line: line.into(),
        description: Some(task.description).filter(|d| !d.is_empty()),
        execution: Some(execution),
        output,
        // The client's own words over a cut output say what is missing: its middle, not its start.
        cut: false,
        full_output: None,
        mid_turn: true,
        // `--json` had no line for it, as for a main session's of Claude Code's.
        stated: None,
    }
}

/// In the CLI's JSONL projection, each result occupies the step immediately after its
/// planner step plus the call ordinal. Native call IDs are absent. Use the step position
/// so an omitted log row cannot shift every subsequent result to the previous call.
#[derive(Default)]
pub(crate) struct ResultLinker {
    /// `(planner_step, Vec<(call_ordinal, call)>)`
    batch: Option<(u64, Vec<(usize, Call)>)>,
    /// The sub-agents this conversation launched, `(conversationId, Role)` in launch order: a
    /// `SYSTEM_MESSAGE` is read as a report only when it names one of them, so a message from
    /// anyone else (a parent writing to the child whose transcript this is) is no child's end.
    children: Vec<(String, String)>,
    /// The children whose round has ended (#s912): a report or a notice ended it, and no message
    /// has reached the child since. The CLI's idle notices end only a round still open.
    ended: Vec<String>,
    /// The calls that went on in the background and whose end was not told yet (#s1279).
    tasks: Vec<BackgroundTask>,
}

impl LinePreprocessor for ResultLinker {
    fn state(&self) -> Value {
        serde_json::json!({
            "batch": self.batch,
            "children": self.children,
            "ended": self.ended,
            "tasks": self.tasks,
        })
    }

    fn restore(&mut self, state: &Value) {
        self.batch = state
            .get("batch")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or(None);
        self.children = state
            .get("children")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        self.ended = state
            .get("ended")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        self.tasks = state
            .get("tasks")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
    }

    fn process(&mut self, line: &str) -> PreprocessedLine {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return PreprocessedLine::Include;
        };
        if unknown_watching_keys() {
            note_shape(&value);
        }
        if !is_step(&value) {
            return PreprocessedLine::Include;
        }
        let step = value["step_index"].as_u64().unwrap_or_default();
        match value["type"].as_str() {
            Some("PLANNER_RESPONSE") => {
                let ordinals: Vec<_> = calls(&value)
                    .map(|(ordinal, call)| {
                        let kind = match call["name"].as_str() {
                            Some("run_command") => Call::Command,
                            Some("invoke_subagent") => {
                                Call::Spawn(field(&call["args"], "Role").unwrap_or_default().into())
                            }
                            Some("send_message") => Call::Send(
                                field(&call["args"], "Recipient").unwrap_or_default().into(),
                            ),
                            _ => Call::Other,
                        };
                        (ordinal, kind)
                    })
                    .collect();
                self.batch = (!ordinals.is_empty()).then_some((step, ordinals));
            }
            Some("USER_INPUT" | "ERROR_MESSAGE") => self.batch = None,
            Some("SYSTEM_MESSAGE") if value["source"] == "SYSTEM" => {
                // #s1279: the end of a call of this conversation's that went on in the background.
                if let Some((end, at)) =
                    field(&value, "content").and_then(task_end).and_then(|end| {
                        let at = self.tasks.iter().position(|t| t.task == end.task)?;
                        Some((end, at))
                    })
                {
                    let row = background_end(self.tasks.remove(at), &end);
                    return PreprocessedLine::Messages(vec![
                        Message::LineStart(timestamp(&value)),
                        Message::TaskDelivery(Box::new(row)),
                    ]);
                }
                // #s1337: the end of all of them, and of each sub-agent's open round when it says so.
                if let Some(all) = field(&value, "content").and_then(all_stopped) {
                    let mut out = vec![Message::LineStart(timestamp(&value))];
                    out.extend(self.tasks.drain(..).map(|task| {
                        let how = (ToolStatus::Cancelled, None, None);
                        let line = "A background task was stopped";
                        Message::TaskDelivery(Box::new(delivery(
                            task,
                            line,
                            how,
                            Some(all.said.into()),
                        )))
                    }));
                    for (id, role) in self.children.iter().filter(|_| all.children) {
                        if self.ended.contains(id) {
                            continue;
                        }
                        self.ended.push(id.clone());
                        out.push(Message::Completion {
                            tool_use_id: String::new(),
                            task_id: id.clone(),
                            status: Some(AgentStatus::Stopped),
                            description: role.clone(),
                            result: None,
                        });
                    }
                    if out.len() > 1 {
                        return PreprocessedLine::Messages(out);
                    }
                }
                let reported = field(&value, "content")
                    .and_then(report)
                    .and_then(|report| {
                        let (id, role) = self.children.iter().find(|(id, _)| id == report.child)?;
                        let ended = self.ended.contains(id);
                        if report.idle && ended {
                            return None;
                        }
                        if !ended {
                            self.ended.push(id.clone());
                        }
                        Some(Message::Completion {
                            tool_use_id: String::new(),
                            task_id: report.child.into(),
                            status: Some(report.status),
                            description: role.clone(),
                            result: report.result.map(Into::into),
                        })
                    });
                if let Some(done) = reported {
                    return PreprocessedLine::Messages(vec![
                        Message::LineStart(timestamp(&value)),
                        done,
                    ]);
                }
            }
            Some("GENERIC") if value["source"] == "MODEL" => {
                let ts = timestamp(&value);
                let text = field(&value, "content").or_else(|| field(&value, "error"));
                if let Some((planner_step, ordinals)) = &mut self.batch {
                    let ordinal = step
                        .checked_sub(*planner_step)
                        .and_then(|distance| distance.checked_sub(1))
                        .and_then(|index| usize::try_from(index).ok());
                    if let Some((ordinal, call, position)) = ordinal.and_then(|i| {
                        ordinals
                            .binary_search_by_key(&i, |(ord, _)| *ord)
                            .ok()
                            .map(|p| (i, ordinals[p].1.clone(), p))
                    }) {
                        ordinals.drain(..=position);
                        let is_error = result_is_error(&value, text, call == Call::Command);
                        if let Some((task, description)) = text
                            .filter(|_| value["status"] == "RUNNING")
                            .and_then(background_task)
                        {
                            self.tasks.push(BackgroundTask {
                                task: task.into(),
                                command: call == Call::Command,
                                description,
                            });
                        }
                        // The launch the result confirms, under the same rule `join_result`
                        // reads it by: a child this conversation will hear back from.
                        if let (Call::Spawn(role), Some("DONE"), Some(false)) =
                            (&call, value["status"].as_str(), is_error)
                        {
                            if let Some(id) = text.and_then(parse_subagent_id) {
                                if !self.children.iter().any(|(known, _)| *known == id) {
                                    self.children.push((id, role.clone()));
                                }
                            }
                        }
                        // #s912: a message that reached a child this conversation launched names
                        // it to the result, as Claude's receipt names the agent it resumed.
                        let resumed = match (&call, value["status"].as_str(), is_error) {
                            (Call::Send(to), Some("DONE"), Some(false)) => {
                                child_named(&self.children, to)
                            }
                            _ => None,
                        };
                        if let Some(id) = &resumed {
                            self.ended.retain(|e| e != id);
                        }
                        let exit_code = (call == Call::Command)
                            .then(|| recorded_exit_code(&value))
                            .flatten();
                        let tur = match (resumed, exit_code) {
                            (Some(id), _) => serde_json::json!({
                                "status": value["status"],
                                "resumedAgentId": id,
                            }),
                            (None, Some(code)) => serde_json::json!({
                                "status": value["status"],
                                "exit_code": code,
                            }),
                            (None, None) => value["status"].clone(),
                        };
                        return PreprocessedLine::Messages(vec![
                            Message::LineStart(ts),
                            Message::ToolResult {
                                tool_use_id: tool_id(*planner_step, ordinal),
                                text: text.unwrap_or_default().into(),
                                tur,
                                is_error,
                            },
                        ]);
                    }
                    if !ordinals.is_empty() && unknown_watching_keys() {
                        note_unknown(
                            "antigravity",
                            UnknownAt::RecordType,
                            "GENERIC outside expected tool result positions",
                            None,
                            None,
                        );
                    }
                }
                if let Some(text) = text {
                    return PreprocessedLine::Messages(vec![
                        Message::LineStart(ts),
                        Message::SystemNote {
                            text: text.into(),
                            kind: NoteKind::Plain,
                        },
                    ]);
                }
            }
            _ => {}
        }
        PreprocessedLine::Include
    }
}

fn build_tool(id: &str, raw_name: &str, input: &Value, cwd: &str) -> Block {
    if raw_name == "invoke_subagent" {
        return Block::SubAgent(SubAgent {
            agent_id: String::new(),
            tool_use_id: id.into(),
            agent_type: field(input, "TypeName").unwrap_or("agent").into(),
            phase: None,
            description: field(input, "Role").unwrap_or_default().into(),
            prompt: field(input, "Prompt").unwrap_or_default().into(),
            status: AgentStatus::Running,
            result: None,
            output_file: None,
            blocks: Vec::new(),
            subtree_cost: None,
        });
    }
    let (name, key) = match raw_name {
        "run_command" => ("Bash", "CommandLine"),
        "read_file" => ("Read", "Path"),
        "write_file" => ("Write", "Path"),
        "edit_file" => ("Edit", "Path"),
        "list_directory" => ("LS", "Path"),
        "grep_search" => ("Grep", "Query"),
        "find_by_name" => ("Glob", "Pattern"),
        _ => (raw_name, "toolSummary"),
    };
    let target = if key == "toolSummary" {
        None
    } else {
        field(input, key).map(str::to_owned)
    };
    let target = target.unwrap_or_else(|| {
        field(input, "toolSummary")
            .unwrap_or_default()
            .chars()
            .take(240)
            .collect()
    });
    // Like the Claude adapter, show the change carried by the invocation.
    // Preserve empty strings (deletion and empty file creation) and whitespace.
    let text = |key| input[key].as_str();
    let diff = match raw_name {
        "write_file" => text("Content").map(|content| ("", content)),
        "edit_file" => text("Target").zip(text("Replacement")),
        _ => None,
    };
    Block::ToolUse {
        name: name.into(),
        target,
        diffs: diff
            .into_iter()
            .map(|(old, new)| (old.into(), new.into()))
            .collect(),
        output: None,
        patch: None,
        read_lines: None,
        cwd: cwd.into(),
        execution: None,
        published: None,
        asked: None,
        delivered: Vec::new(),
        sent: None,
        sent_to: None,
        saved_output: None,
        background_output: None,
        saved_copy: None,
        prompt_warning: None,
        resumes: None,
        own_file: None,
    }
}

fn join_result(block: &mut Block, text: &str, tur: &Value, is_error: Option<bool>) {
    // The linker hands a message that reached a launched child `{status, resumedAgentId}`
    // (#s912), a command whose step carries its exit code `{status, exit_code}` (#s1274), and
    // every other result its step's status alone.
    let status = tur.get("status").unwrap_or(tur);
    let resumed = tur.get("resumedAgentId").and_then(Value::as_str);
    match block {
        Block::SubAgent(sa) => {
            if let Some(id) = parse_subagent_id(text) {
                sa.agent_id = id;
            }
            match status.as_str() {
                Some("DONE") if is_error == Some(true) => {
                    sa.status = AgentStatus::Failed;
                    sa.result = (!text.is_empty()).then(|| text.into());
                }
                // The `invoke_subagent` result only confirms the launch: the child then works in
                // the background and reports back to the parent in a `SYSTEM_MESSAGE` step
                // (`ResultLinker` reads it as the child's end, see `report`). A launch that names
                // no child can never be reported on, so it reads `Unknown` (terminal, never
                // claiming `Completed`) rather than running for good.
                Some("DONE") => {
                    if sa.agent_id.is_empty() {
                        sa.status = AgentStatus::Unknown;
                        sa.result = (!text.is_empty()).then(|| text.into());
                    } else {
                        sa.status = AgentStatus::AsyncLaunched;
                    }
                }
                Some("ERROR" | "INVALID") => {
                    sa.status = AgentStatus::Failed;
                    sa.result = (!text.is_empty()).then(|| text.into());
                }
                Some("CANCELED" | "CANCELLED") => {
                    sa.status = AgentStatus::Killed;
                }
                _ => {}
            }
        }
        Block::ToolUse {
            name,
            output,
            execution,
            resumes,
            ..
        } => {
            *output = (!text.is_empty()).then(|| text.into());
            *resumes = resumed.map(String::from);
            let exit_code = (name == "Bash")
                .then(|| recorded_exit_code(tur).or_else(|| parse_command_exit_code(text)))
                .flatten();
            let status = match status.as_str() {
                Some("DONE") if is_error == Some(true) => ToolStatus::Failed,
                Some("DONE") if is_error == Some(false) => ToolStatus::Completed,
                Some("DONE") => ToolStatus::Unknown,
                Some("ERROR" | "INVALID") => ToolStatus::Failed,
                Some("CANCELED" | "CANCELLED") => ToolStatus::Cancelled,
                _ => return,
            };
            *execution = Some(ToolExecution {
                status: Some(status),
                exit_code,
                duration: None,
                outside_sandbox: false,
                hidden_failure: None,
                // #s956: a CANCELED step does not say whether it was stopped before it ran or
                // while it ran, so an edit's card claims neither.
                stop_timing_unknown: status == ToolStatus::Cancelled,
                wait: None,
                allowed_by_hook: false,
            });
        }
        _ => {}
    }
}

/// Recursively resolve and fold Antigravity sub-agent transcripts into their parent's
/// `Block::SubAgent` entries, rolling up `subtree_cost` across descendants.
pub(crate) fn enrich_tree(path: &Path, blocks: &mut [Block]) {
    let mut seen = HashSet::new();
    seen.insert(normalized_path(path));
    enrich_descendants(path, blocks, &mut seen);
}

fn enrich_descendants(root: &Path, blocks: &mut [Block], seen: &mut HashSet<PathBuf>) {
    let ids: Vec<String> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::SubAgent(sa) if !sa.agent_id.is_empty() => Some(sa.agent_id.clone()),
            _ => None,
        })
        .collect();
    if ids.is_empty() {
        return;
    }
    let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut sources = super::discover::subagent_sources(root, &id_refs).into_iter();
    for block in blocks {
        let Block::SubAgent(agent) = block else {
            continue;
        };
        if agent.agent_id.is_empty() {
            continue;
        }
        let Some(child_path) = sources.next().flatten() else {
            continue;
        };
        if !seen.insert(normalized_path(&child_path)) {
            continue;
        }
        let Ok((mut child_blocks, _, metrics)) =
            parse_path_timed_for(&crate::adapters::AntigravityAdapter, &child_path)
        else {
            continue;
        };
        enrich_descendants(&child_path, &mut child_blocks, seen);
        agent.subtree_cost = subtree_cost(&metrics, &child_blocks);
        agent.blocks = child_blocks;
    }
}

fn subtree_cost(metrics: &Metrics, blocks: &[Block]) -> Option<UsdCost> {
    let descendants: UsdCost = blocks
        .iter()
        .filter_map(|block| match block {
            Block::SubAgent(agent) => agent.subtree_cost,
            _ => None,
        })
        .sum();
    match metrics.cost_usd {
        Some(own) => Some(own + descendants),
        None if descendants > 0.0 => Some(descendants),
        None => None,
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Tools that pause waiting for a human answer rather than executing work, so idle gaps
/// ending on their result do not inflate agent active time.
pub(crate) fn tool_is_interactive(name: &str) -> bool {
    matches!(name, "ask_question")
}

pub(crate) const SHAPING: Shaping = Shaping {
    build_tool,
    join_result,
    keep_orphan: |_| true,
    finish_turns: claude_replay_engine::seam::coalesce_spans,
    time_call: None,
    file_call: None,
};

/// The token keys a step can carry, all four folded by `metrics.rs`. A step carrying none of them
/// reports no usage at all, which is a different thing from reporting it as zero.
const USAGE_KEYS: &[&str] = &[
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];

/// What the Antigravity cost and cards depend on (#363, #s850), for `--field-coverage`: the counts
/// a step is priced from and the `model` that says at which price, the prompt a card and a turn
/// show, and every step's `created_at` (the session span and each turn's time).
///
/// **Which records a row is asked of decides what it can catch.** The two counts every model step
/// must carry, `input_tokens` and `output_tokens`, are asked of EVERY `PLANNER_RESPONSE`, so that a
/// client dropping its usage altogether moves these rates to 0 — the case this report was built
/// for ("a usage block that stops arriving"). Asked only of a step that already reports usage, they
/// would have no records left to count and the rows would vanish instead, which reads exactly like
/// an agent nobody ran. Their rate therefore sits below one wherever a step legitimately spends
/// nothing, and only a move is news. The `model` and the two cache parts answer the narrower
/// question — when a step DOES report usage, does it say which model spent it, and which part was
/// cached — so they are asked of `reports_usage`, with the two wide rows as the alarm if usage
/// stops. `reports_usage` is a little wider than what the fold prices: the fold also returns early
/// where every count is zero.
///
/// `created_at` is asked of every step by `step_index` and `type` alone, never through `is_step`,
/// which requires the timestamp itself and would always read 1. A step without it is dropped whole
/// by `decode_line`, so the rate stands for records that never render, not for a lost time.
///
/// `cache_write_tokens` reads 0 on every transcript measured so far: this client has not been seen
/// to record a cache write (#s715's conversation on agy 1.5.27 wrote no such field). The row says
/// that rather than nothing, since the catalog prices a write (`cache_write_micros` on every
/// Gemini row), so a write the step leaves out is a cost the fold cannot see.
///
/// **An agy step states no client version**, as `note_shape` says, so every row of this agent keys
/// under `?`, and the drop flag — the newest version against the best of the ones before it — can
/// never fire here: the fill rates are what this agent can offer, to be read across sweeps by eye.
/// This adapter overrides no `record_version`, so the trait default would bucket by a top-level
/// `version` string if the client ever wrote one, and `--unknown` would report that key as new,
/// since `version` is outside `STEP_KEYS`. Short of that, a version would have to come from outside
/// the transcript — the per-conversation SQLite beside the brain directory, or the status-line
/// payload `limits.rs` reads — which the per-record seam cannot reach. Measured over six
/// conversations on two boxes, 2026-12-05: the five written up to 2026-11-13 carry no `model` and
/// the one after it does, which is exactly the move this report cannot flag, and which `--unknown`
/// does report per session as `model.unpriced`.
///
/// A row is named for the record type as the transcript writes it, which is how `--unknown` names
/// this agent's shapes (`PLANNER_RESPONSE.truncated_fields`), so the two sweeps of one daily review
/// speak the same names. `step.` is the every-step row, as Codex's `record.timestamp` is its
/// every-record one; here every record is a step.
pub(crate) const COVERAGE_FIELDS: &[CoverageField] = &[
    CoverageField {
        name: "PLANNER_RESPONSE.input_tokens",
        applies: is_model_step,
        present: |v| v["input_tokens"].is_u64(),
    },
    CoverageField {
        name: "PLANNER_RESPONSE.output_tokens",
        applies: is_model_step,
        present: |v| v["output_tokens"].is_u64(),
    },
    CoverageField {
        name: "PLANNER_RESPONSE.model",
        applies: reports_usage,
        present: has_model,
    },
    CoverageField {
        name: "PLANNER_RESPONSE.cache_read_tokens",
        applies: reports_usage,
        present: |v| v["cache_read_tokens"].is_u64(),
    },
    CoverageField {
        name: "PLANNER_RESPONSE.cache_write_tokens",
        applies: reports_usage,
        present: |v| v["cache_write_tokens"].is_u64(),
    },
    CoverageField {
        name: "USER_INPUT.content",
        applies: |v| v["type"] == "USER_INPUT",
        present: |v| field(v, "content").is_some(),
    },
    CoverageField {
        name: "step.created_at",
        applies: |v| v["step_index"].is_u64() && v["type"].is_string(),
        present: |v| field(v, "created_at").is_some(),
    },
];

/// A model's own response step, whether or not it reports what it spent. Not every step the model
/// wrote: a tool result is a `GENERIC` of source `MODEL`.
fn is_model_step(value: &Value) -> bool {
    value["type"] == "PLANNER_RESPONSE"
}

/// A model step that reports usage at all: what the fold reads its counts and price from.
fn reports_usage(value: &Value) -> bool {
    is_model_step(value) && USAGE_KEYS.iter().any(|key| value[*key].is_u64())
}

fn has_model(value: &Value) -> bool {
    field(value, "model").is_some()
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use serde_json::json;

    fn field_named(name: &str) -> &'static CoverageField {
        COVERAGE_FIELDS
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no coverage field named {name}"))
    }

    fn step(extra: Value) -> Value {
        let mut v = json!({
            "step_index": 1, "type": "PLANNER_RESPONSE", "source": "MODEL", "status": "DONE",
            "created_at": "2026-11-23T01:43:40Z",
        });
        let (Some(base), Some(extra)) = (v.as_object_mut(), extra.as_object()) else {
            panic!("both are objects");
        };
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
        v
    }

    /// #s850: the counts a model step must carry are asked of every model step, so usage that
    /// stops arriving moves a rate instead of emptying the rows; the model and the cache parts are
    /// asked of a step that reports usage; and `created_at` is asked without reading the field the
    /// question is about.
    #[test]
    fn antigravity_declares_what_its_cost_and_cards_read() {
        let priced = step(json!({
            "model": "gemini-3.8-flash-medium",
            "input_tokens": 9689, "output_tokens": 1, "cache_read_tokens": 0,
        }));
        // The five conversations on hong-devserver: usage reported, no model, so unpriced.
        let modelless = step(json!({"input_tokens": 23728, "output_tokens": 17784}));
        let spent_nothing = step(json!({"status": "ERROR"}));
        let wrote_cache = step(json!({"input_tokens": 7, "cache_write_tokens": 12}));
        let prompt = json!({
            "step_index": 0, "type": "USER_INPUT", "source": "USER_EXPLICIT", "status": "DONE",
            "created_at": "2026-10-25T00:17:21Z", "content": "Check two things",
        });

        // The alarm for usage that stops arriving: a step that spends nothing is still counted,
        // and reads as absent, so the rate falls instead of the row disappearing.
        for name in [
            "PLANNER_RESPONSE.input_tokens",
            "PLANNER_RESPONSE.output_tokens",
        ] {
            let count = field_named(name);
            assert!(
                (count.applies)(&priced) && (count.present)(&priced),
                "{name}"
            );
            assert!(
                (count.applies)(&spent_nothing) && !(count.present)(&spent_nothing),
                "{name}: a model step that reports no usage is counted and reads absent"
            );
            assert!(!(count.applies)(&prompt), "{name}: a prompt spends nothing");
        }
        let input = field_named("PLANNER_RESPONSE.input_tokens");
        let output = field_named("PLANNER_RESPONSE.output_tokens");
        assert!(
            (input.present)(&wrote_cache) && !(output.present)(&wrote_cache),
            "each count row reads its own key"
        );
        assert!(
            !(input.present)(&step(json!({"input_tokens": "9689"}))),
            "a count that is not a number prices as 0, so it is not present"
        );

        let model = field_named("PLANNER_RESPONSE.model");
        assert!((model.applies)(&priced) && (model.present)(&priced));
        assert!(
            (model.applies)(&modelless) && !(model.present)(&modelless),
            "a step that spent tokens is asked which model spent them"
        );
        assert!(
            !(model.applies)(&spent_nothing),
            "a step that reports no usage is not asked for a model"
        );
        assert!(
            !(model.applies)(&prompt),
            "a prompt is not asked for a model"
        );
        assert!(
            !(model.present)(&step(json!({"input_tokens": 1, "model": "  "}))),
            "a blank model is no model"
        );

        let reads = field_named("PLANNER_RESPONSE.cache_read_tokens");
        let writes = field_named("PLANNER_RESPONSE.cache_write_tokens");
        assert!((reads.applies)(&priced) && (reads.present)(&priced));
        assert!(
            (reads.applies)(&modelless) && !(reads.present)(&modelless),
            "a step reporting usage with no cache read of its own reads absent, not zero"
        );
        assert!(
            (writes.applies)(&priced) && !(writes.present)(&priced),
            "a write the step leaves out is absent, not zero: the cost cannot see it"
        );
        assert!(
            (writes.applies)(&wrote_cache) && (writes.present)(&wrote_cache),
            "a step that records a cache write reads present"
        );
        assert!(
            (writes.applies)(&step(json!({"cache_write_tokens": 3}))),
            "a cache write alone is usage, so the row is asked of the step"
        );
        assert!(!(reads.applies)(&spent_nothing) && !(writes.applies)(&spent_nothing));

        let content = field_named("USER_INPUT.content");
        assert!((content.applies)(&prompt) && (content.present)(&prompt));
        assert!(
            !(content.applies)(&priced),
            "a model step is not the prompt"
        );
        let empty_prompt = json!({
            "step_index": 0, "type": "USER_INPUT", "source": "USER_EXPLICIT", "status": "DONE",
            "created_at": "2026-10-25T00:17:21Z",
        });
        assert!(
            (content.applies)(&empty_prompt) && !(content.present)(&empty_prompt),
            "a prompt with no content is counted and reads absent"
        );

        let stamp = field_named("step.created_at");
        assert!((stamp.applies)(&prompt) && (stamp.present)(&prompt));
        assert!((stamp.applies)(&spent_nothing) && (stamp.present)(&spent_nothing));
        // Only the timestamp is missing, so is_step answers about THAT field and nothing else.
        let undated = json!({
            "step_index": 3, "type": "GENERIC", "source": "MODEL", "status": "DONE",
        });
        let mut dated = undated.clone();
        dated["created_at"] = json!("2026-10-25T00:17:40Z");
        assert!(
            (stamp.applies)(&undated) && !(stamp.present)(&undated),
            "a step with no timestamp is still asked for one, which is_step could not ask"
        );
        assert!(
            is_step(&dated) && !is_step(&undated),
            "the timestamp is the only difference, so is_step requires the field this row watches"
        );

        // A typo in USAGE_KEYS would shrink a denominator in silence; the keys are the projection's.
        for key in USAGE_KEYS {
            assert!(STEP_KEYS.contains(key), "{key} is not a step key");
        }
    }

    #[test]
    fn result_linker_reports_tool_failure_outcomes_honestly() {
        let mut linker = ResultLinker::default();
        let planner = json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-12-07T15:00:00Z",
            "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "true"}},
                {"name": "run_command", "args": {"CommandLine": "false"}},
                {"name": "read_file", "args": {"Path": "/missing"}},
                {"name": "read_file", "args": {"Path": "/ok"}},
                {"name": "run_command", "args": {"CommandLine": "sleep 10"}},
                {"name": "run_command", "args": {"CommandLine": "sleep 20"}},
                {"name": "run_command", "args": {"CommandLine": "big_fail"}},
                {"name": "run_command", "args": {"CommandLine": "unknown_hdr"}},
                {"name": "run_command", "args": {"CommandLine": "bad_args"}}
            ]
        });
        assert!(matches!(
            linker.process(&planner.to_string()),
            PreprocessedLine::Include
        ));

        let outcomes = [
            // Exit code 0 whose stdout mentions "Command exited with code 1." must stay success.
            (
                2,
                "DONE",
                None,
                Some("Created At: 2026-12-07T23:00:00+08:00\nCompleted At: 2026-12-07T23:00:01+08:00\nCommand exited with code 0.\n\nCommand output:\nCommand exited with code 1."),
                Some(false),
            ),
            // Non-zero exit code in header is a failure.
            (
                3,
                "DONE",
                None,
                Some("Created At: 2026-12-07T23:00:00+08:00\nCompleted At: 2026-12-07T23:00:01+08:00\nCommand exited with code 255."),
                Some(true),
            ),
            // ERROR status is a failure.
            (4, "ERROR", Some("file does not exist"), None, Some(true)),
            // Plain DONE tool result is a success.
            (5, "DONE", None, Some("Showing lines 1-5 of 5"), Some(false)),
            // CANCELED and RUNNING are undecided (None).
            (6, "CANCELED", None, Some("Step was canceled"), None),
            (7, "RUNNING", None, Some("still running"), None),
            // Truncated output wrapper followed by non-zero exit code is a failure.
            (
                8,
                "DONE",
                None,
                Some("The tool's output was truncated due to being too long. You can find the full output in a file at file:///tmp/out.txt\nHere is a preview with the middle of the output truncated:\nCommand exited with code 1.\n\nCommand output:\nfailed"),
                Some(true),
            ),
            // DONE run_command whose header lacks `Command exited with code N.` stays undecided.
            (9, "DONE", None, Some("plain text without header"), None),
            // INVALID status (malformed tool call arguments) is a failure.
            (
                10,
                "INVALID",
                None,
                Some("Error invalid tool call: invalid arguments"),
                Some(true),
            ),
        ];

        for (step_index, status, error, content, want) in outcomes {
            let mut row = json!({
                "step_index": step_index, "source": "MODEL", "type": "GENERIC",
                "status": status, "created_at": "2026-12-07T15:00:02Z"
            });
            if let Some(e) = error {
                row["error"] = json!(e);
            }
            if let Some(c) = content {
                row["content"] = json!(c);
            }
            let PreprocessedLine::Messages(msgs) = linker.process(&row.to_string()) else {
                panic!("step {step_index} must link as ToolResult");
            };
            let got = msgs.iter().find_map(|m| match m {
                Message::ToolResult { is_error, .. } => Some(*is_error),
                _ => None,
            });
            assert_eq!(got, Some(want), "step {step_index} status={status}");
        }

        // Non-command tool whose output begins with "Command exited with code 1." must stay
        // success, and ResultLinker state must round-trip across a cursor resume.
        let mut linker = ResultLinker::default();
        let planner = json!({
            "step_index": 10, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-12-07T15:01:00Z",
            "tool_calls": [
                {"name": "read_file", "args": {"Path": "/notes.txt"}},
                {"name": "run_command", "args": {"CommandLine": "false"}}
            ]
        });
        assert!(matches!(
            linker.process(&planner.to_string()),
            PreprocessedLine::Include
        ));
        let saved = linker.state();
        let mut resumed = ResultLinker::default();
        resumed.restore(&saved);
        let read_res = json!({
            "step_index": 11, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-12-07T15:01:01Z",
            "content": "Command exited with code 1."
        });
        let PreprocessedLine::Messages(msgs) = resumed.process(&read_res.to_string()) else {
            panic!("read_file result must link after restore");
        };
        assert!(msgs.iter().any(|m| matches!(
            m,
            Message::ToolResult {
                is_error: Some(false),
                ..
            }
        )));
        let cmd_res = json!({
            "step_index": 12, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-12-07T15:01:02Z",
            "content": "Command exited with code 2."
        });
        let PreprocessedLine::Messages(msgs) = resumed.process(&cmd_res.to_string()) else {
            panic!("run_command result must link after restore");
        };
        assert!(msgs.iter().any(|m| matches!(
            m,
            Message::ToolResult {
                is_error: Some(true),
                ..
            }
        )));
    }

    #[test]
    fn join_result_records_exit_code_failed_status_and_invalid_steps() {
        let mut ok_cmd = build_tool("t1", "run_command", &json!({"CommandLine": "true"}), "");
        join_result(
            &mut ok_cmd,
            "Created At: 2026-12-07T23:00:00+08:00\nCommand exited with code 0.",
            &json!("DONE"),
            Some(false),
        );
        let Block::ToolUse { execution, .. } = ok_cmd else {
            panic!("expected ToolUse");
        };
        let exec = execution.expect("execution set");
        assert_eq!(exec.status, Some(ToolStatus::Completed));
        assert_eq!(exec.exit_code, Some(0));

        let mut fail_cmd = build_tool("t2", "run_command", &json!({"CommandLine": "false"}), "");
        join_result(
            &mut fail_cmd,
            "Created At: 2026-12-07T23:00:00+08:00\nCompleted At: 2026-12-07T23:00:01+08:00\nCommand exited with code 255.",
            &json!("DONE"),
            Some(true),
        );
        let Block::ToolUse { execution, .. } = fail_cmd else {
            panic!("expected ToolUse");
        };
        let exec = execution.expect("execution set");
        assert_eq!(exec.status, Some(ToolStatus::Failed));
        assert_eq!(exec.exit_code, Some(255));

        let mut invalid_cmd = build_tool("t3", "run_command", &json!({"CommandLine": "x"}), "");
        join_result(
            &mut invalid_cmd,
            "Error invalid tool call: bad arg",
            &json!("INVALID"),
            Some(true),
        );
        let Block::ToolUse { execution, .. } = invalid_cmd else {
            panic!("expected ToolUse");
        };
        let exec = execution.expect("execution set");
        assert_eq!(exec.status, Some(ToolStatus::Failed));
        assert_eq!(exec.exit_code, None);

        // DONE run_command with no recognizable exit-code header (is_error == None) must report
        // ToolStatus::Unknown rather than fabricating Completed.
        let mut unknown_cmd =
            build_tool("t5", "run_command", &json!({"CommandLine": "echo hi"}), "");
        join_result(
            &mut unknown_cmd,
            "plain output without header",
            &json!("DONE"),
            None,
        );
        let Block::ToolUse { execution, .. } = unknown_cmd else {
            panic!("expected ToolUse");
        };
        let exec = execution.expect("execution set");
        assert_eq!(exec.status, Some(ToolStatus::Unknown));
        assert_eq!(exec.exit_code, None);

        // Non-command tool whose output looks like an exit header must stay Completed with no exit_code.
        let mut read = build_tool("t4", "read_file", &json!({"Path": "/notes.txt"}), "");
        join_result(
            &mut read,
            "Command exited with code 1.",
            &json!("DONE"),
            Some(false),
        );
        let Block::ToolUse { execution, .. } = read else {
            panic!("expected ToolUse");
        };
        let exec = execution.expect("execution set");
        assert_eq!(exec.status, Some(ToolStatus::Completed));
        assert_eq!(exec.exit_code, None);
        assert!(!exec.stop_timing_unknown, "a finished call was not stopped");
    }

    /// #s1274: agy 1.6.4 writes a command's exit code as a key of its result, and the key is read
    /// before the header sentence, which clients to 1.5.27 write alone. Each result goes through the
    /// linker and the join, as a transcript's does.
    #[test]
    fn a_command_result_is_read_by_its_exit_code_key_then_by_its_header() {
        use ToolStatus::{Cancelled, Completed, Failed, Unknown};
        const REWORDED: &str = "The command ended.\n\nCommand output:\nx";
        let header = |code: i32| format!("Command exited with code {code}.\n\nCommand output:\nx");
        let read = |tool: &str, fields: Value, content: &str| {
            let planner = json!({
                "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "created_at": "2026-12-25T10:00:00Z",
                "tool_calls": [{"name": tool, "args": {"CommandLine": "x", "Path": "/x"}}]
            });
            let mut result = json!({
                "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
                "created_at": "2026-12-25T10:00:01Z", "content": content
            });
            for (key, value) in fields.as_object().unwrap() {
                result[key] = value.clone();
            }
            let mut linker = ResultLinker::default();
            linker.process(&planner.to_string());
            let PreprocessedLine::Messages(messages) = linker.process(&result.to_string()) else {
                panic!("the result must link: {result}");
            };
            let mut call = build_tool("agy-1-0", tool, &planner["tool_calls"][0]["args"], "");
            for message in &messages {
                if let Message::ToolResult {
                    text,
                    tur,
                    is_error,
                    ..
                } = message
                {
                    join_result(&mut call, text, tur, *is_error);
                }
            }
            let Block::ToolUse { execution, .. } = call else {
                panic!("expected ToolUse");
            };
            execution.map(|e| (e.status.expect("a status"), e.exit_code))
        };
        let ran = |fields: Value, content: &str| read("run_command", fields, content);

        for code in [126, 0, -1] {
            let status = if code == 0 { Completed } else { Failed };
            let want = Some((status, Some(code)));
            let key = json!({ "exit_code": code });
            assert_eq!(ran(key.clone(), REWORDED), want, "the key alone");
            assert_eq!(ran(key, &header(code)), want, "both, as 1.6.4 writes");
            assert_eq!(ran(json!({}), &header(code)), want, "the header alone");
        }
        assert_eq!(
            ran(json!({"exit_code": 7}), &header(0)),
            Some((Failed, Some(7))),
            "the key answers where the two differ"
        );
        assert_eq!(ran(json!({}), REWORDED), Some((Unknown, None)), "neither");

        // A value that is no exit code is not read, and the header still is.
        for odd in [json!("126"), json!(null), json!(1.5), json!(4294967296_i64)] {
            let key = json!({ "exit_code": odd });
            assert_eq!(ran(key.clone(), REWORDED), Some((Unknown, None)), "{key}");
            assert_eq!(
                ran(key.clone(), &header(3)),
                Some((Failed, Some(3))),
                "{key}"
            );
        }

        // A recorded error decides over a zero exit, as it does over the header's.
        assert_eq!(
            ran(json!({"exit_code": 0, "error": "lost"}), REWORDED),
            Some((Failed, Some(0)))
        );
        // The key was seen on DONE alone, so a step in another state reads as it did.
        for (state, want) in [
            ("ERROR", Some((Failed, None))),
            ("CANCELED", Some((Cancelled, None))),
            ("RUNNING", None),
        ] {
            let fields = json!({ "status": state, "exit_code": 0 });
            assert_eq!(ran(fields, REWORDED), want, "{state}");
        }
        // Another tool never takes an exit code.
        assert_eq!(
            read("read_file", json!({"exit_code": 1}), &header(1)),
            Some((Completed, None))
        );
    }

    /// #s956: a CANCELED step does not say whether it was stopped before it ran or while it ran,
    /// so the call is Cancelled with its timing unknown, and an edit's card claims neither (the
    /// wording is the presenter's, `present::not_applied`).
    #[test]
    fn a_canceled_step_is_stopped_at_an_unknown_point() {
        for (tool, args) in [
            ("edit_file", json!({"Path": "/w/x.rs"})),
            ("run_command", json!({"CommandLine": "sleep 9"})),
        ] {
            let mut call = build_tool("t6", tool, &args, "");
            join_result(&mut call, "Step was canceled", &json!("CANCELED"), None);
            let Block::ToolUse { execution, .. } = call else {
                panic!("expected ToolUse");
            };
            let exec = execution.expect("execution set");
            assert_eq!(exec.status, Some(ToolStatus::Cancelled), "{tool}");
            assert!(
                exec.stop_timing_unknown,
                "{tool}: before or during is not said"
            );
        }
    }

    #[test]
    fn invoke_subagent_emits_subagent_block_and_enriches_child_transcript() {
        use claude_replay_engine::seam::{build_sub_agents, TranscriptAdapter};
        use rusqlite::Connection;

        let root = std::env::temp_dir().join(format!("cr-agy-subagent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let root_id = "aaaaaaaa-1111-2222-3333-444444444444";
        let child_id = "bbbbbbbb-1111-2222-3333-444444444444";

        let root_logs = root
            .join("brain")
            .join(root_id)
            .join(".system_generated/logs");
        let child_logs = root
            .join("brain")
            .join(child_id)
            .join(".system_generated/logs");
        std::fs::create_dir_all(&root_logs).unwrap();
        std::fs::create_dir_all(&child_logs).unwrap();

        let root_path = root_logs.join("transcript_full.jsonl");
        let child_path = child_logs.join("transcript_full.jsonl");

        let subagent_content = format!(
            "Created At: 2026-12-07T15:00:01Z\nCompleted At: 2026-12-07T15:00:01Z\nCreated At: 2026-12-07T15:00:01Z\nCompleted At: 2026-12-07T15:00:01Z\nCreated the following subagent:\n{{\n  \"conversationId\": \"{child_id}\",\n  \"logAbsoluteUri\": \"file:///tmp/child.jsonl\"\n}}"
        );
        let root_lines = [
            json!({
                "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
                "created_at": "2026-12-07T15:00:00Z", "content": "Audit the module"
            }),
            json!({
                "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "created_at": "2026-12-07T15:00:01Z", "model": "gemini-3.8-flash-medium",
                "input_tokens": 1000, "output_tokens": 50,
                "tool_calls": [
                    {
                        "name": "invoke_subagent",
                        "args": {
                            "TypeName": "research",
                            "Role": "Codebase Researcher",
                            "Prompt": "Inspect adapter files"
                        }
                    },
                    {
                        "name": "invoke_subagent",
                        "args": {
                            "TypeName": "research",
                            "Role": "Failed Spawn",
                            "Prompt": "Should fail"
                        }
                    }
                ]
            }),
            json!({
                "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
                "created_at": "2026-12-07T15:00:02Z", "content": subagent_content
            }),
            json!({
                "step_index": 3, "source": "MODEL", "type": "GENERIC", "status": "ERROR",
                "created_at": "2026-12-07T15:00:03Z", "error": "spawn quota exceeded"
            }),
        ];
        std::fs::write(
            &root_path,
            root_lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let child_lines = [
            json!({
                "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
                "created_at": "2026-12-07T15:00:02Z", "content": "Inspect adapter files"
            }),
            json!({
                "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "created_at": "2026-12-07T15:00:04Z", "model": "gemini-3.8-flash-medium",
                "input_tokens": 20000, "cache_read_tokens": 1000, "output_tokens": 500,
                "content": "Findings ready."
            }),
        ];
        std::fs::write(
            &child_path,
            child_lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        {
            let db = Connection::open(root.join("conversation_summaries.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    workspace_uris TEXT,
                    parent_conversation_id TEXT NOT NULL DEFAULT ''
                );",
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Root', '[]', '')",
                [root_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Child', '[]', ?2)",
                [child_id, root_id],
            )
            .unwrap();
        }

        let adapter = &crate::adapters::AntigravityAdapter;
        let (mut blocks, _, _) = parse_path_timed_for(adapter, &root_path).unwrap();
        let sub_map = build_sub_agents(&blocks);
        assert!(
            sub_map.contains_key(child_id),
            "spawned sub-agent must appear in sub_agents index"
        );
        assert_eq!(
            adapter.subagent_sources(&root_path, &[child_id]),
            vec![Some(child_path.clone())]
        );

        adapter.enrich(&root_path, &mut blocks);
        let launched = blocks
            .iter()
            .find_map(|b| match b {
                Block::SubAgent(sa) if sa.agent_id == child_id => Some(sa),
                _ => None,
            })
            .expect("launched SubAgent block");
        assert_eq!(launched.agent_type, "research");
        assert_eq!(launched.description, "Codebase Researcher");
        assert_eq!(launched.prompt, "Inspect adapter files");
        // Launched, and no report back from it yet: it runs in the background (#s909).
        assert_eq!(launched.status, AgentStatus::AsyncLaunched);
        assert!(!launched.status.is_terminal());
        assert_eq!(
            sub_map[child_id].status,
            AgentStatus::AsyncLaunched,
            "sub_agents index mirrors the launch"
        );
        assert!(
            !launched.blocks.is_empty(),
            "enrich must populate child transcript blocks"
        );
        assert!(
            launched.subtree_cost.is_some_and(|c| c > 0.0),
            "enrich must roll up child subtree_cost"
        );

        let failed = blocks
            .iter()
            .find_map(|b| match b {
                Block::SubAgent(sa) if sa.description == "Failed Spawn" => Some(sa),
                _ => None,
            })
            .expect("failed SubAgent block");
        assert!(failed.agent_id.is_empty());
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(failed.result.as_deref(), Some("spawn quota exceeded"));

        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;
    use claude_replay_engine::seam::{unknown_shapes, unknown_watch_keys};
    use serde_json::json;

    /// #s1275: the `response_id` agy 1.6.4 writes on a model step is known, so the sweep says
    /// nothing about it, and a key the list does not hold on the same step is still reported.
    /// Removing it from `STEP_KEYS` turns this red. The report is process-global and an agy row
    /// carries no example to filter by, so the made-up key is named for this case alone and the
    /// case reads only the names it could have caused.
    #[test]
    fn a_response_id_on_a_model_step_is_known() {
        unknown_watch_keys(true);
        note_shape(&json!({
            "step_index": 1, "type": "PLANNER_RESPONSE", "source": "MODEL", "status": "DONE",
            "created_at": "2026-12-25T01:00:00Z", "model": "gemini-3.1-pro-high",
            "input_tokens": 7, "output_tokens": 3,
            "response_id": "r0aB1cD2eF3gH4iJ5kL6mN7",
            "aKeyBesideResponseIdS1275": 1,
        }));
        let mine: Vec<String> = unknown_shapes()
            .into_iter()
            .filter(|s| s.agent == "antigravity" && s.at == UnknownAt::RecordKey)
            .map(|s| s.name)
            .filter(|name| name.contains("response_id") || name.contains("S1275"))
            .collect();
        assert_eq!(
            mine,
            vec!["PLANNER_RESPONSE.aKeyBesideResponseIdS1275".to_string()],
            "response_id is known on a model step; the made-up key beside it is reported"
        );
    }
}

#[cfg(test)]
mod report_tests {
    use super::{report, Report};
    use claude_replay_engine::seam::AgentStatus;

    const CHILD: &str = "aaaaaaaa-1111-2222-3333-444444444444";

    fn wrapped(preamble: &str, header_and_text: &str) -> String {
        format!("{preamble}<SYSTEM_MESSAGE>\n{header_and_text}\n</SYSTEM_MESSAGE>")
    }

    fn line(sender: &str, text: &str) -> String {
        format!(
            "[Message] timestamp=2026-12-08T09:00:05Z sender={sender} priority=MESSAGE_PRIORITY_HIGH content={text}"
        )
    }

    fn done(result: Option<&str>) -> Option<Report<'_>> {
        Some(Report {
            child: CHILD,
            status: AgentStatus::Completed,
            result,
            idle: false,
        })
    }

    #[test]
    fn a_report_reads_its_whole_text_to_the_last_closing_tag() {
        let quoting = wrapped(
            "",
            &line(CHILD, "It ends with </SYSTEM_MESSAGE> in a quote.\nDone."),
        );
        assert_eq!(
            report(&quoting),
            done(Some("It ends with </SYSTEM_MESSAGE> in a quote.\nDone."))
        );
        // An empty report still ends the round, with nothing to show.
        assert_eq!(report(&wrapped("", &line(CHILD, ""))), done(None));
        // Windows line ends around the header and the text.
        let crlf = format!(
            "<SYSTEM_MESSAGE>\r\n{}\r\n</SYSTEM_MESSAGE>",
            line(CHILD, "ok")
        );
        assert_eq!(report(&crlf), done(Some("ok")));
    }

    #[test]
    fn a_preamble_naming_the_tag_does_not_hide_the_header() {
        let content = wrapped(
            "Messages arrive wrapped in <SYSTEM_MESSAGE> tags.\n",
            &line(CHILD, "ok"),
        );
        assert_eq!(report(&content), done(Some("ok")));
    }

    #[test]
    fn anything_off_the_measured_shape_is_no_report() {
        for content in [
            // No closing tag.
            format!("<SYSTEM_MESSAGE>\n{}", line(CHILD, "ok")),
            // No header after any open tag.
            "<SYSTEM_MESSAGE>\nplain words\n</SYSTEM_MESSAGE>".to_string(),
            // The header split otherwise: two spaces, a key out of order.
            wrapped("", &line(CHILD, "ok").replace(" sender=", "  sender=")),
            wrapped("", &line(CHILD, "ok").replace(" priority=", " level=")),
            // A header cut across lines.
            wrapped("", &line(CHILD, "ok").replace(" priority=", "\npriority=")),
            // The system's error and cancel wordings with another tail after the id.
            wrapped(
                "",
                &line(
                    "system",
                    &format!("The subagent R (research) with id \"{CHILD}\" was paused."),
                ),
            ),
            wrapped(
                "",
                &line("system", &format!("Subagent \"{CHILD}\" has been paused.")),
            ),
            // Host facts from the system.
            wrapped(
                "",
                &line(
                    "system",
                    &format!("[BROWSER_HOST_FACTS subagent={CHILD}] viewport"),
                ),
            ),
        ] {
            assert_eq!(report(&content), None, "{content:?}");
        }
    }
}
