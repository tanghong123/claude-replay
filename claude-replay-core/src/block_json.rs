//! **The structured block stream** (#34) — `--dump --json`'s emission: one JSON object per
//! [`Block`], the content half of the shell-out vocabulary (`--paths --all` is the
//! discovery half). A consumer that cannot link this crate gets the SAME normalized
//! stream every frontend renders — which tool ran, did it fail, when, what the human
//! asked — instead of writing one transcript parser per agent and, in practice, one.
//!
//! Contract (the issue's, restated):
//! - `kind` is [`block_kind`]`(b).html()` — the existing fine classification the HTML
//!   type filter uses. No third vocabulary.
//! - Timestamps are **per TURN**, because that is what the model holds: the turn cursor
//!   advances only on `UserText`/`Command` (exactly [`crate::SessionIndex`]'s build rule), and
//!   every block carries its enclosing `turn` plus that turn's `turn_ts` — named so the
//!   granularity is impossible to misread as per-block. Blocks before the first turn
//!   carry `turn: null`.
//! - [`crate::model::ToolExecution`] facts ride along where the source recorded them (`status`,
//!   `exit`, `ms`, `wait_ms`, how long a Claude call waited before it ran, #s1107, and
//!   `allowed_by`, "hook" where a hook answered its permission prompt with yes, #s1398) — failure
//!   detection without re-inferring it from output text.
//! - This is a SECOND emission of the stream, not a re-render: the text `--dump` bytes
//!   are untouched (the byte gate holds).
//!
//! Deliberately lean: a `ToolUse`'s `diffs`/`patch` internals and never-rendered `cwd`
//! stay out; `Attachment` emits its locator facts, never content bytes; a `SubAgent`
//! emits spawn facts and its `agent_id` — the child transcript is its own session,
//! discoverable via `--paths --all`, not an inline sub-stream.

use crate::model::{
    block_kind, coalesce_spans, joins_span, AgentStatus, Block, EpochSeconds, ToolStatus,
};
use crate::Session;
use serde_json::{json, Map, Value};

/// Write `session`'s blocks as JSON Lines: one object per block, `\n`-terminated.
pub fn write_block_stream<W: std::io::Write + ?Sized>(
    session: &Session,
    out: &mut W,
) -> std::io::Result<()> {
    write_blocks(session.blocks().iter(), &session.user_times, out)
}

/// [`write_block_stream`] over any run of blocks that starts at the session's first block,
/// with the session's per-turn times — how a dump that did not assemble a [`Session`] emits
/// the same bytes (`--dump --json --cache` chains the committed blocks it restored with the
/// open window it folded, #10). One projection for both, so they cannot drift.
pub fn write_blocks<'a, W: std::io::Write + ?Sized>(
    blocks: impl Iterator<Item = &'a Block>,
    times: &[Option<EpochSeconds>],
    out: &mut W,
) -> std::io::Result<()> {
    let mut line = Line {
        i: 0,
        turn: None,
        times,
    };
    // #s500: a reply the client withdrew is drawn folded under its mark, and stated where it
    // stood: its blocks, then the note's line, as before the mark. The stream is public, and the
    // mark is drawn, not stated (#s305). The fold takes only a reply of thinking and prose that
    // runs straight up to the note, but it takes the reply's blocks as they were before the
    // agent's shaping, and Claude's shaping merges thinking into the run before it
    // (`coalesce_spans`): withdrawn thinking after a Bash or Read was part of that run's line.
    // So the run the shaping made just before a mark (the blocks that join a span, since the last
    // that does not) is held back, and merged with the reply when the mark comes. Anywhere else
    // it goes out as it was, so every other stream, and every other agent's, is unchanged.
    let mut run: Vec<&'a Block> = Vec::new();
    for b in blocks {
        match b {
            Block::Withdrawn { reply, .. } => {
                let parts = run.drain(..).chain(reply.iter()).cloned().collect();
                for m in &coalesce_spans(parts) {
                    line.write(m, out)?;
                }
                line.write(b, out)?;
            }
            _ if joins_span(b) => run.push(b),
            _ => {
                for r in run.drain(..) {
                    line.write(r, out)?;
                }
                line.write(b, out)?;
            }
        }
    }
    for r in run {
        line.write(r, out)?;
    }
    Ok(())
}

/// The stream's envelope as it goes: the next line's index and the turn it is in.
struct Line<'t> {
    i: usize,
    turn: Option<usize>,
    times: &'t [Option<EpochSeconds>],
}

impl Line<'_> {
    fn write<W: std::io::Write + ?Sized>(&mut self, b: &Block, out: &mut W) -> std::io::Result<()> {
        // #s1221: a main session's row about a background task, picked up mid-turn, is drawn and
        // not stated: the stream is public, and there was no line here before the row.
        if b.is_unstated_row() {
            return Ok(());
        }
        // #s920: a sub-agent's task notice is a row of the run it arrived in on the pages. The
        // stream states it as the result line a notice between turns is, right after its run,
        // so a span's `tools` stays the calls it made.
        if let Block::Thinking {
            text,
            duration_secs,
            tools,
        } = b
        {
            if tools.iter().any(Block::is_task_row) {
                let (notices, calls): (Vec<&Block>, Vec<&Block>) =
                    tools.iter().partition(|t| t.is_task_row());
                let run = Block::Thinking {
                    text: text.clone(),
                    duration_secs: *duration_secs,
                    tools: calls.into_iter().cloned().collect(),
                };
                self.write(&run, out)?;
                for n in notices {
                    self.write(n, out)?;
                }
                return Ok(());
            }
        }
        if b.opens_turn() {
            self.turn = Some(self.turn.map_or(0, |t| t + 1));
        }
        let turn = self.turn;
        let mut o = Map::new();
        o.insert("i".into(), json!(self.i));
        o.insert("turn".into(), json!(turn));
        o.insert(
            "turn_ts".into(),
            json!(turn.and_then(|t| self.times.get(t).copied().flatten())),
        );
        // #s754: a notice from agent-accounts keeps the kind its prompt had (Hong's option 2 on
        // s752), beside the `notice` field below; it opens no turn, as in the fold. A message
        // agent-monitor relay typed is kind `peer`, as another session's message is (#s901,
        // Hong's option 1 on #s892).
        let kind = match b {
            Block::AccountNotice { .. } => "user",
            _ => block_kind(b).html(),
        };
        o.insert("kind".into(), json!(kind));
        block_fields(b, &mut o);
        if let Block::UserReply { context, .. } = b {
            o.insert("reply_context".into(), json!(context));
        }
        // #s272: a relayed message from the person, verified — what the relay wrote beside
        // their words, which `text` holds.
        if let Block::UserInbox { inbox, .. } = b {
            o.insert("inbox".into(), json!(inbox));
        }
        // #s754: a notice from agent-accounts, verified — what it says, read; `text` holds the
        // turn as it was typed.
        if let Block::AccountNotice { notice, .. } = b {
            o.insert("notice".into(), json!(notice));
        }
        // #s901 (Hong's option 1 on #s892): a message agent-monitor relay typed is stated as
        // another session's message is, its sender in `from` and its body in `text`, with what
        // the envelope says of itself besides (the sender's box, the agent it is for, the
        // transport, its id, the task and note that hold it, how to answer). The turn as typed
        // stays out: it is the envelope, which those fields state.
        // An envelope that gave nothing but its sender's name says nothing more: no `relay`.
        if let Block::PeerText { relay: Some(r), .. } = b {
            if let Value::Object(mut fields) = json!(r) {
                fields.remove("typed");
                if !fields.is_empty() {
                    o.insert("relay".into(), Value::Object(fields));
                }
            }
        }
        self.i += 1;
        out.write_all(Value::Object(o).to_string().as_bytes())?;
        out.write_all(b"\n")
    }
}

/// The per-variant payload, appended to the envelope. Shared with the span's inner
/// tool list (which gets `kind` + these, no envelope — a span's tools have no index
/// or turn of their own).
fn block_fields(b: &Block, o: &mut Map<String, Value>) {
    match b {
        Block::UserText(t)
        | Block::UserReply { text: t, .. }
        | Block::UserInbox { text: t, .. }
        | Block::AccountNotice { text: t, .. }
        | Block::AssistantText(t)
        // #s305: a reply cut off mid-stream is prose here, as it was before the mark: the
        // stream is public, and the mark is drawn, not stated.
        | Block::AssistantCutOff(t)
        // #s378: the mark on a stopped reply is the note it holds here, as the note was before.
        | Block::SafetyStop { note: t, .. }
        // #s500: so is the mark on a withdrawn reply; the reply it folds is stated before it
        // (`write_blocks`).
        | Block::Withdrawn { note: t, .. }
        // #s920: a sub-agent's task notice is the result line it was before it had a block.
        | Block::TaskNotice(t)
        | Block::ToolResult(t) => {
            o.insert("text".into(), json!(t));
        }
        // #s1221: the line a notice with the command's output beside it had before; the output is
        // drawn, not stated.
        Block::TaskDelivery(d) => {
            o.insert("text".into(), json!(d.stated.as_ref().unwrap_or(&d.line)));
        }
        Block::QueueEvent { text } => {
            o.insert("text".into(), json!(text));
        }
        // Another session's message, and since #s901 one agent-monitor relay typed (its
        // envelope's other attributes go in `relay`, above).
        Block::PeerText { from, mode, text, .. } => {
            o.insert("text".into(), json!(text));
            o.insert("from".into(), json!(from));
            if let Some(m) = mode {
                o.insert("mode".into(), json!(m));
            }
        }
        Block::AssistantMessage {
            text,
            phase,
            inferred,
        } => {
            o.insert("text".into(), json!(text));
            o.insert(
                "phase".into(),
                json!(match phase {
                    crate::model::AssistantPhase::Commentary => "commentary",
                    crate::model::AssistantPhase::Final => "final",
                }),
            );
            if *inferred {
                o.insert("phaseInferred".into(), json!(true));
            }
        }
        Block::Thinking {
            text,
            duration_secs,
            tools,
        } => {
            o.insert("text".into(), json!(text));
            if let Some(d) = duration_secs {
                o.insert("duration_secs".into(), json!(d));
            }
            if !tools.is_empty() {
                let inner: Vec<Value> = tools
                    .iter()
                    .map(|t| {
                        let mut m = Map::new();
                        m.insert("kind".into(), json!(block_kind(t).html()));
                        block_fields(t, &mut m);
                        Value::Object(m)
                    })
                    .collect();
                o.insert("tools".into(), json!(inner));
            }
        }
        Block::ToolUse {
            name,
            target,
            output,
            read_lines,
            execution,
            sent,
            saved_output,
            ..
        } => {
            o.insert("name".into(), json!(name));
            o.insert("target".into(), json!(target));
            // #s83: the words a SendMessage call sent; `output` stays its delivery receipt.
            if let Some(text) = sent {
                o.insert("sent".into(), json!(text));
            }
            // #s115: where the client saved the whole of a cut Bash output; `output` keeps the
            // first part, opening with the notice that says so (#s114).
            if let Some(path) = saved_output {
                o.insert("saved_output".into(), json!(path));
            }
            if let Some(out) = output {
                o.insert("output".into(), json!(out));
            }
            if let Some(n) = read_lines {
                o.insert("read_lines".into(), json!(n));
            }
            if let Some(e) = execution {
                if let Some(s) = e.status {
                    o.insert("status".into(), json!(tool_status(s)));
                }
                if let Some(c) = e.exit_code {
                    o.insert("exit".into(), json!(c));
                }
                if let Some(d) = e.duration {
                    o.insert(
                        "ms".into(),
                        json!(d.secs * 1000 + u64::from(d.nanos) / 1_000_000),
                    );
                }
                // #s1107 (Hong's choice on #s1102, option 1): how long the call waited before
                // it ran, from its record to its `call-started`; only when one gave it. `ms` is
                // unchanged and still includes it.
                if let Some(w) = e.wait {
                    o.insert(
                        "wait_ms".into(),
                        json!(w.secs * 1000 + u64::from(w.nanos) / 1_000_000),
                    );
                }
                // #s1398 (Hong's choice on #s1400): a hook, not the person, allowed the call at
                // its permission prompt; absent otherwise, a yes the person gave included.
                if e.allowed_by_hook {
                    o.insert("allowed_by".into(), json!("hook"));
                }
            }
        }
        Block::Attachment(a) => {
            o.insert("label".into(), json!(a.kind.as_str()));
            o.insert("name".into(), json!(a.name));
            if let Some(p) = &a.path {
                o.insert("path".into(), json!(p));
            }
        }
        Block::SubAgent(sa) => {
            o.insert("agent_id".into(), json!(sa.agent_id));
            o.insert("agent_type".into(), json!(sa.agent_type));
            o.insert("description".into(), json!(sa.description));
            o.insert("prompt".into(), json!(sa.prompt));
            o.insert("status".into(), json!(agent_status(sa.status)));
            if let Some(r) = &sa.result {
                o.insert("result".into(), json!(r));
            }
        }
        Block::AgentDone {
            agent_id,
            agent_type,
            description,
            status,
            result,
        } => {
            o.insert("agent_id".into(), json!(agent_id));
            o.insert("agent_type".into(), json!(agent_type));
            o.insert("description".into(), json!(description));
            o.insert("status".into(), json!(agent_status(*status)));
            o.insert("done".into(), json!(true));
            if let Some(r) = result {
                o.insert("result".into(), json!(r));
            }
        }
        Block::Command { name, args, output } => {
            o.insert("name".into(), json!(name));
            o.insert("args".into(), json!(args));
            o.insert("output".into(), json!(output));
        }
        // #s828: the cause stays off the stream (`--json` unchanged); the divider says it.
        Block::Compaction {
            trigger,
            pre_tokens,
            post_tokens,
            summary,
            ..
        } => {
            o.insert("trigger".into(), json!(trigger.as_str()));
            o.insert("pre_tokens".into(), json!(pre_tokens));
            o.insert("post_tokens".into(), json!(post_tokens));
            o.insert("summary".into(), json!(summary));
        }
    }
}

/// [`ToolStatus`] as a stable lowercase word.
fn tool_status(s: ToolStatus) -> &'static str {
    match s {
        ToolStatus::Completed => "completed",
        ToolStatus::Failed => "failed",
        ToolStatus::Declined => "declined",
        ToolStatus::Blocked => "blocked",
        ToolStatus::Cancelled => "cancelled",
        ToolStatus::Unknown => "unknown",
    }
}

/// [`AgentStatus`] as a stable lowercase word.
fn agent_status(s: AgentStatus) -> &'static str {
    match s {
        AgentStatus::Running => "running",
        AgentStatus::AsyncLaunched => "async_launched",
        AgentStatus::Completed => "completed",
        AgentStatus::Failed => "failed",
        AgentStatus::Killed => "killed",
        AgentStatus::Stopped => "stopped",
        AgentStatus::Waiting => "waiting",
        AgentStatus::Unknown => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ToolDuration, ToolExecution};
    use crate::{parse_session_as, Agent};
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cr-blockjson-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    /// The envelope: one line per block, each valid JSON; `kind` is the existing fine
    /// classification; `turn` advances only on user turns and `turn_ts` is that TURN's
    /// time, repeated on every block the turn encloses.
    #[test]
    fn envelope_turns_and_timestamps_follow_the_model() {
        let p = tmp("turns.jsonl");
        std::fs::write(&p, concat!(
            "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"first\"}]},\"timestamp\":\"2026-08-21T10:00:00Z\"}\n",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"reply one\"}]},\"timestamp\":\"2026-08-21T10:00:01Z\"}\n",
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"second\"}]},\"timestamp\":\"2026-08-21T10:01:40Z\"}\n",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"reply two\"}]},\"timestamp\":\"2026-08-21T10:01:41Z\"}\n",
        )).unwrap();
        let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
        let mut buf = Vec::new();
        write_block_stream(&s, &mut buf).unwrap();
        let lines: Vec<Value> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).expect("every line is one JSON object"))
            .collect();
        assert_eq!(lines.len(), s.blocks().len(), "one line per block");

        for (i, (v, b)) in lines.iter().zip(s.blocks().iter()).enumerate() {
            assert_eq!(v["i"], i, "positions are the stream's");
            assert_eq!(
                v["kind"],
                block_kind(b).html(),
                "kind IS the existing classification"
            );
        }
        // Turn 0 opens at the first user block; its reply shares turn AND turn_ts.
        let t0 = lines[0]["turn_ts"].as_f64().expect("turn 0 has a time");
        assert_eq!(lines[0]["turn"], 0);
        assert_eq!(lines[1]["turn"], 0, "the reply belongs to the same turn");
        assert_eq!(
            lines[1]["turn_ts"].as_f64(),
            Some(t0),
            "and carries ITS time"
        );
        // The second user turn advances and gets its own (later) time.
        let second = lines
            .iter()
            .find(|v| v["text"] == "second")
            .expect("second turn present");
        assert_eq!(second["turn"], 1);
        let t1 = second["turn_ts"].as_f64().expect("turn 1 has a time");
        assert!(t1 > t0, "per-turn times are the turns' own: {t0} then {t1}");
        let _ = std::fs::remove_file(&p);
    }

    /// #s754: a verified notice from agent-accounts keeps the kind its prompt had, `user`, and its
    /// `text`, and gains `notice`, what it says read; it opens no turn, so the reply after it is in
    /// the turn before, and the turn after keeps its number.
    #[test]
    fn a_notice_is_a_user_line_with_its_notice_and_opens_no_turn() {
        crate::claude_notice::install_key_source(|| Some(vec![0u8; 32]));
        let notice = crate::claude_notice::sign_for_test(
            &[0; 32],
            "<agent-accounts v=\"1\" kind=\"resume\" at=\"2026-11-29T07:18:00+08:00\" id=\"aa-1-000001\" on=\"A\" sig=\"-\">\n<headline>Claude account A has room again.</headline>\n<note>Nothing was stopped.</note>\n<ask>Carry on where you left off.</ask>\n</agent-accounts>",
        );
        let pasted =
            format!("\n\n<pasted_content id=\"a1\">\n{notice}\n</pasted_content id=\"a1\">\n");
        let user = |text: &str, at: &str| {
            serde_json::json!({"type": "user", "cwd": "/r", "timestamp": at, "message": {"role": "user", "content": text}}).to_string()
        };
        let reply = |text: &str, at: &str| {
            serde_json::json!({"type": "assistant", "timestamp": at, "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}).to_string()
        };
        let p = tmp("notice.jsonl");
        let lines = [
            user("first", "2026-11-29T07:00:00Z"),
            reply("reply one", "2026-11-29T07:00:01Z"),
            user(&pasted, "2026-11-29T07:18:00Z"),
            reply("carrying on", "2026-11-29T07:18:01Z"),
            user("second", "2026-11-29T07:30:00Z"),
            reply("reply two", "2026-11-29T07:30:01Z"),
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
        let mut buf = Vec::new();
        write_block_stream(&s, &mut buf).unwrap();
        let lines: Vec<Value> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let n = lines
            .iter()
            .find(|v| v.get("notice").is_some())
            .unwrap_or_else(|| panic!("a notice line: {lines:#?}"));
        assert_eq!(n["kind"], "user", "the kind its prompt had");
        assert!(
            n["text"]
                .as_str()
                .unwrap()
                .contains("```pasted\n<agent-accounts"),
            "{n}"
        );
        assert_eq!(n["notice"]["kind"], "resume");
        assert_eq!(n["notice"]["headline"], "Claude account A has room again.");
        assert_eq!(n["notice"]["asks"], json!(["Carry on where you left off."]));
        assert_eq!(n["turn"], 0, "in the turn before: {lines:#?}");
        let after = lines.iter().find(|v| v["text"] == "carrying on").unwrap();
        assert_eq!(after["turn"], 0);
        let second = lines.iter().find(|v| v["text"] == "second").unwrap();
        assert_eq!(second["turn"], 1, "the turn after keeps its number");
        let _ = std::fs::remove_file(&p);
    }

    /// #s1177: a block of his messages, typed as one paste, is one `user` line for each with its
    /// own `inbox`, as when each came alone: each its own turn, all at the record's time.
    #[test]
    fn a_block_of_relayed_messages_is_a_user_line_for_each() {
        crate::claude_inbox::install_key_source(|| {
            Some(crate::claude_inbox::InboxKey {
                key: vec![0u8; 32],
                dir: "/tmp/inbox-fixture".into(),
            })
        });
        let one = |id: &str, words: &str| {
            crate::claude_inbox::sign_for_test(
                &[0; 32],
                &format!("<aries-inbox v=\"1\" from=\"Hong\" via=\"dashboard\" kind=\"message\" at=\"2026-10-26T16:35:20+08:00\" id=\"{id}\" sig=\"-\">\n<do>answer him</do>\n{words}\n</aries-inbox>"),
            )
        };
        let stream = |name: &str, prompts: &[String]| -> Vec<Value> {
            let p = tmp(name);
            let mut lines: Vec<String> = prompts
                .iter()
                .map(|text| serde_json::json!({"type": "user", "cwd": "/r", "timestamp": "2026-10-26T08:35:21Z", "message": {"role": "user", "content": format!("\n\n<pasted_content id=\"a1\">\n{text}\n</pasted_content id=\"a1\">\n")}}).to_string())
                .collect();
            lines.push(serde_json::json!({"type": "assistant", "timestamp": "2026-10-26T08:35:30Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "both noted"}]}}).to_string());
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            String::from_utf8(buf)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        };
        let messages = [
            one("dash-1", "the red button"),
            one("dash-2", "and the blue one"),
        ];
        let together = stream("block.jsonl", &[messages.join("\n")]);
        assert_eq!(together, stream("apart.jsonl", &messages));
        let read: Vec<(&str, &str, &str, &Value)> = together[..2]
            .iter()
            .map(|v| {
                (
                    v["kind"].as_str().unwrap(),
                    v["text"].as_str().unwrap(),
                    v["inbox"]["id"].as_str().unwrap(),
                    &v["turn"],
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                ("user", "the red button", "dash-1", &json!(0)),
                ("user", "and the blue one", "dash-2", &json!(1)),
            ]
        );
        assert_eq!(together.len(), 3, "{together:#?}");
    }

    /// #s901 (Hong's option 1 on #s892): a message agent-monitor relay typed is stated on `--json`
    /// as another session's message is, kind `peer`, its sender in `from` and its body in `text`,
    /// never the person's prompt; what the envelope says of itself besides is in `relay`, and the
    /// turn as typed is not stated.
    #[test]
    fn a_relayed_message_is_a_peer_line_as_another_sessions_is() {
        let envelope = "<relayed-session-message from-name=\"Aries\" from-box=\"hong-devserver\" to=\"di-agentdev\" via=\"herdr\" id=\"T6698\" task=\"agentdev#s1649\" note=\"2026-12-07T02:15:49Z\" reply=\"note on agentdev#s1649\">\nAries: the queue has ready work.\n</relayed-session-message>";
        let pasted =
            format!("\n\n<pasted_content id=\"a1\">\n{envelope}\n</pasted_content id=\"a1\">\n");
        let user = |text: &str, at: &str| {
            serde_json::json!({"type": "user", "cwd": "/r", "timestamp": at, "origin": {"kind": "human"}, "message": {"role": "user", "content": text}}).to_string()
        };
        let reply = |text: &str, at: &str| {
            serde_json::json!({"type": "assistant", "timestamp": at, "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}).to_string()
        };
        // Another session's message, as Claude Code records one, and an envelope that gave only
        // its sender's name.
        let peer = serde_json::json!({"type": "user", "cwd": "/r", "timestamp": "2026-12-07T02:20:00Z",
            "isMeta": true, "promptSource": "system", "turnOrigin": "peer",
            "origin": {"kind": "peer", "from": "uds:/tmp/s.sock", "verifiedPeerPid": 1, "msg_id": "m1",
                "name": "skua-HD", "fromMode": "bypass", "body": "skua-HD here: the release is out."},
            "message": {"role": "user", "content": "Another Claude session sent a message:\n<cross-session-message from=\"uds:/tmp/s.sock\" from-name=\"skua-HD\" from-mode=\"bypass\">\nskua-HD here: the release is out.\n</cross-session-message>"}})
        .to_string();
        let bare = "<relayed-session-message from-name=\"tern\">\nnothing more to say\n</relayed-session-message>";
        let p = tmp("relay.jsonl");
        let lines = [
            user("first", "2026-12-07T02:00:00Z"),
            reply("reply one", "2026-12-07T02:00:01Z"),
            user(&pasted, "2026-12-07T02:15:50Z"),
            reply("claimed", "2026-12-07T02:15:51Z"),
            peer,
            reply("noted", "2026-12-07T02:20:01Z"),
            user(bare, "2026-12-07T02:25:00Z"),
            reply("ok", "2026-12-07T02:25:01Z"),
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
        let mut buf = Vec::new();
        write_block_stream(&s, &mut buf).unwrap();
        let lines: Vec<Value> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 8, "{lines:#?}");
        let keys = |v: &Value| -> Vec<String> {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort_unstable();
            k
        };
        // Another session's message, as it always was: kind `peer`, its sender, mode and body.
        let m = &lines[4];
        assert_eq!(
            keys(m),
            ["from", "i", "kind", "mode", "text", "turn", "turn_ts"],
            "{m}"
        );
        assert_eq!(m["kind"], "peer");
        assert_eq!(m["from"], "skua-HD");
        assert_eq!(m["mode"], "bypass");
        assert_eq!(m["text"], "skua-HD here: the release is out.");
        assert_eq!(m["turn"], 2);
        // An envelope that gave only its sender's name is a peer's line with nothing more.
        let b = &lines[6];
        assert_eq!(
            keys(b),
            ["from", "i", "kind", "text", "turn", "turn_ts"],
            "{b}"
        );
        assert_eq!(b["kind"], "peer");
        assert_eq!(b["from"], "tern");
        assert_eq!(b["text"], "nothing more to say");
        assert_eq!(b["turn"], 3);
        let r = &lines[2];
        assert_eq!(
            keys(r),
            ["from", "i", "kind", "relay", "text", "turn", "turn_ts"],
            "a peer's keys and the relay's: {r}"
        );
        assert_eq!(
            r["kind"], "peer",
            "another session's message, not the person's prompt"
        );
        assert_eq!(r["from"], "Aries");
        assert_eq!(
            r["text"], "Aries: the queue has ready work.",
            "the body alone: {r}"
        );
        assert_eq!(r["turn"], 1, "a turn of its own: {lines:#?}");
        assert_eq!(
            r["relay"],
            json!({"from_box": "hong-devserver", "to": "di-agentdev", "via": "herdr", "id": "T6698",
                "task": "agentdev#s1649", "note": "2026-12-07T02:15:49Z", "reply": "note on agentdev#s1649"}),
            "every attribute but the sender's name, which is `from`, and not the turn as typed: {r}"
        );
        assert!(
            lines
                .iter()
                .all(|l| l["kind"] != "user" || l["text"] == "first"),
            "the person's only prompt is their own: {lines:#?}"
        );
        let _ = std::fs::remove_file(&p);
    }

    /// #s500: a reply the client withdrew folds under its mark on every page, and the stream
    /// states it as before the mark: the same lines, byte for byte, as the same transcript read
    /// as a client before 2.1.325 wrote it, with no `retractedMessageUuids` on its note.
    #[test]
    fn a_withdrawn_reply_is_in_the_stream_where_it_stood() {
        let note = "The previous response failed to produce a valid tool call. Please retry the tool call now.";
        let lines = |ids: bool| -> String {
            let mut n = serde_json::json!({"type":"user","uuid":"n-1","timestamp":"2026-11-14T17:00:03.000Z",
                "isMeta":true,"turnCompanion":true,"retractedMessageUuids":["w-think","w-text"],
                "message":{"role":"user","content":note}});
            if !ids {
                n.as_object_mut().unwrap().remove("retractedMessageUuids");
            }
            [
                json!({"type":"user","cwd":"/r","uuid":"u-1","timestamp":"2026-11-14T17:00:00.000Z","message":{"role":"user","content":"count the nests"}}),
                json!({"type":"assistant","uuid":"w-think","timestamp":"2026-11-14T17:00:01.000Z","message":{"id":"msg-w","role":"assistant","stop_reason":"tool_use","content":[{"type":"thinking","thinking":"The count needs the file.","signature":"x"}]}}),
                json!({"type":"assistant","uuid":"w-text","timestamp":"2026-11-14T17:00:02.000Z","message":{"id":"msg-w","role":"assistant","stop_reason":"tool_use","content":[{"type":"text","text":"Counting the nests now."}]}}),
                n,
                json!({"type":"assistant","uuid":"r-1","timestamp":"2026-11-14T17:00:04.000Z","message":{"id":"msg-r","role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_w1","name":"Bash","input":{"command":"wc -l nests.md"}}]}}),
                json!({"type":"user","uuid":"t-1","timestamp":"2026-11-14T17:00:05.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_w1","content":"40 nests.md"}]}}),
                json!({"type":"assistant","uuid":"e-1","timestamp":"2026-11-14T17:00:06.000Z","message":{"id":"msg-e","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Forty nests."}]}}),
            ]
            .iter()
            .map(|v| v.to_string() + "\n")
            .collect()
        };
        let stream = |name: &str, ids: bool| -> (String, usize) {
            let p = tmp(name);
            std::fs::write(&p, lines(ids)).unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let marks = s
                .blocks()
                .iter()
                .filter(|b| matches!(b, Block::Withdrawn { .. }))
                .count();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            (String::from_utf8(buf).unwrap(), marks)
        };
        let (marked, marks) = stream("withdrawn.jsonl", true);
        let (plain, none) = stream("withdrawn-plain.jsonl", false);
        assert_eq!(
            (marks, none),
            (1, 0),
            "premise: the note naming the reply folds it under a mark, and only that one"
        );
        assert_eq!(
            marked, plain,
            "the stream states the withdrawn reply and the note as before the mark"
        );
        assert!(
            marked.contains("Counting the nests now.")
                && marked.contains("The count needs the file."),
            "the reply's text and thinking are both in it: {marked}"
        );
    }

    /// #s997 (Hong's choice on #s998): the nudge after a background task's update states the text
    /// the agent was sent (`ownNoteText`, client 2.1.345) on its result line, where it stated the
    /// record's `content`, one sentence short; without the key it states `content` as before.
    #[test]
    fn a_note_states_the_text_the_agent_was_sent() {
        let content = "<system-reminder>\nAbout the update above only: other background work is still running.\n</system-reminder>";
        let sent = "<system-reminder>\nAbout the update above only: other background work is still running. They may read only your last message, so if you do write, end by asking again, in full and with its reasons, for any decision that you asked them for and still need, but do not repeat offers of extra work.\n</system-reminder>";
        let stream = |name: &str, own: Option<&str>| -> Vec<Value> {
            let mut n = json!({"type":"user","version":"2.1.345","uuid":"n-1","timestamp":"2026-12-11T10:00:31.000Z",
                "isMeta":true,"turnCompanion":true,"message":{"role":"user","content":content}});
            if let Some(t) = own {
                n["ownNoteText"] = t.into();
            }
            let text: String = [
                json!({"type":"user","version":"2.1.345","cwd":"/r","uuid":"u-1","timestamp":"2026-12-11T10:00:00.000Z","message":{"role":"user","content":"count the nests"}}),
                json!({"type":"assistant","version":"2.1.345","uuid":"a-1","timestamp":"2026-12-11T10:00:05.000Z","message":{"id":"msg-a","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Counting."}]}}),
                n,
            ]
            .iter()
            .map(|v| v.to_string() + "\n")
            .collect();
            let p = tmp(name);
            std::fs::write(&p, text).unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            String::from_utf8(buf)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        };
        for (name, own, drawn, other) in [
            ("own-note-text.jsonl", Some(sent), sent, content),
            ("own-note-text-absent.jsonl", None, content, sent),
        ] {
            let lines = stream(name, own);
            let texts: Vec<&Value> = lines.iter().map(|l| &l["text"]).collect();
            assert!(
                texts.contains(&&json!(drawn.trim())),
                "{name}: the note's line states the text drawn: {lines:#?}"
            );
            assert!(
                !texts.contains(&&json!(other.trim())),
                "{name}: and never the other: {lines:#?}"
            );
        }
    }

    /// #s920 review: a turn that ended with thinking alone leaves its run open; the notice between
    /// turns still closes it, so the next turn's Read is a run of its own, as on main. And a notice
    /// picked up mid-turn among edits alone is a line among the edits' own lines.
    #[test]
    fn a_notice_between_turns_and_one_among_edits_keep_the_streams_lines() {
        let notice = |cmd: &str| {
            format!("<task-notification>\n<task-id>b920</task-id>\n<status>completed</status>\n<summary>Background command \"{cmd}\" completed (exit code 0)</summary>\n</task-notification>")
        };
        let side = |mut v: Value| {
            let o = v.as_object_mut().unwrap();
            o.insert("isSidechain".into(), json!(true));
            o.insert("agentId".into(), json!("a920"));
            v.to_string() + "\n"
        };
        let at = |s: u32| format!("2026-12-08T10:00:{s:02}.000Z");
        let body: String = [
            json!({"type":"user","cwd":"/r","timestamp":at(0),"message":{"role":"user","content":"count the nests"}}),
            json!({"type":"assistant","timestamp":at(1),"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"count","run_in_background":true}}]}}),
            json!({"type":"user","timestamp":at(2),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_b","content":"started"}]}}),
            json!({"type":"assistant","timestamp":at(3),"message":{"role":"assistant","content":[{"type":"thinking","thinking":"wait for it"}]}}),
            json!({"type":"user","timestamp":at(30),"isMeta":true,"origin":{"kind":"task-notification"},"message":{"role":"user","content":notice("first")}}),
            json!({"type":"assistant","timestamp":at(31),"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_r","name":"Read","input":{"file_path":"/r/count.txt"}}]}}),
            json!({"type":"user","timestamp":at(32),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_r","content":"40"}]}}),
            json!({"type":"assistant","timestamp":at(33),"message":{"role":"assistant","content":[{"type":"text","text":"Forty. Noting it."}]}}),
            json!({"type":"assistant","timestamp":at(34),"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_e","name":"Edit","input":{"file_path":"/r/n.md","old_string":"a","new_string":"b"}}]}}),
            json!({"type":"attachment","timestamp":at(34),"attachment":{"type":"queued_command","commandMode":"task-notification","prompt":notice("second")}}),
            json!({"type":"user","timestamp":at(35),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_e","content":"ok"}]}}),
            json!({"type":"assistant","timestamp":at(36),"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_w","name":"Write","input":{"file_path":"/r/m.md","content":"x"}}]}}),
            json!({"type":"user","timestamp":at(37),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_w","content":"ok"}]}}),
            json!({"type":"assistant","timestamp":at(38),"message":{"role":"assistant","content":[{"type":"text","text":"Noted."}]}}),
        ]
        .into_iter()
        .map(side)
        .collect();
        let p = tmp("task-notice-between.jsonl");
        std::fs::write(&p, body).unwrap();
        let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
        let mut buf = Vec::new();
        write_block_stream(&s, &mut buf).unwrap();
        let _ = std::fs::remove_file(&p);
        let lines: Vec<Value> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let shape: Vec<(String, String, Vec<String>)> = lines
            .iter()
            .map(|v| {
                (
                    v["kind"].as_str().unwrap().to_string(),
                    v["text"].as_str().unwrap_or("").to_string(),
                    v["tools"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|t| t["kind"].as_str().unwrap().to_string())
                                .collect()
                        })
                        .unwrap_or_default(),
                )
            })
            .collect();
        let line = |k: &str, t: &str, calls: &[&str]| {
            (
                k.to_string(),
                t.to_string(),
                calls.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            shape,
            [
                line("user", "count the nests", &[]),
                line("act", "wait for it", &["bash"]),
                line(
                    "tool",
                    "Background command \"first\" completed (exit code 0)",
                    &[]
                ),
                line("act", "", &["read"]),
                line("assistant", "Forty. Noting it.", &[]),
                line("edit", "", &[]),
                line(
                    "tool",
                    "Background command \"second\" completed (exit code 0)",
                    &[]
                ),
                line("write", "", &[]),
                line("assistant", "Noted.", &[]),
            ],
            "{lines:#?}"
        );
    }

    /// #s1221 (a guard): the stream is public, and a background command's end changes nothing in
    /// it, whether the client recorded the command's output beside the notice (Claude Code 2.1.356)
    /// or not: in a main session, where one picked up mid-turn has no line and one between turns
    /// the line it had, and in a sub-agent's, where both have one. So the bytes, each line's index
    /// and turn among them, are those of the same transcript without the key; and a main session's
    /// are those of one that never had the mid-turn notice.
    #[test]
    fn a_background_commands_end_leaves_the_stream_as_it_was() {
        let at = |s: u32| format!("2026-12-23T10:00:{s:02}.000Z");
        let notice = |task: &str| {
            format!("<task-notification>\n<task-id>{task}</task-id>\n<status>failed</status>\n<summary>Background command \"count {task}\" failed with exit code 3</summary>\n</task-notification>")
        };
        let given = |task: &str| {
            json!({"taskId": task, "status": "completed",
                "statusMessage": format!("Exited with code 3. Full output: /tmp/skua/{task}.output"),
                "createdAt": at(0), "lastUpdatedAt": at(9),
                "result": {"content": [{"type": "text", "text": "41 nests"}], "isError": true}, "roundLayout": 2})
        };
        let call = |id: &str, name: &str, s: u32| {
            [
                json!({"type":"assistant","timestamp":at(s),"message":{"role":"assistant","content":[{"type":"tool_use","id":id,"name":name,"input":{"command":"count","file_path":"/w/nests.md","old_string":"a","new_string":"b"}}]}}),
                json!({"type":"user","timestamp":at(s),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}}),
            ]
        };
        let say = |text: &str, s: u32| json!({"type":"assistant","timestamp":at(s),"message":{"role":"assistant","content":[{"type":"text","text":text}]}});
        let mid = |task: &str, s: u32| json!({"type":"attachment","timestamp":at(s),"yieldCallId":"toolu_y","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":notice(task),"taskDelivery":given(task)}});
        let records: Vec<Value> = [
            vec![
                json!({"type":"user","cwd":"/w","timestamp":at(0),"message":{"role":"user","content":"count the nests"}}),
                // With no run open; in a run of calls; and among edits alone.
                mid("b1", 1),
            ],
            call("toolu_1", "Bash", 2).to_vec(),
            vec![mid("b2", 3)],
            call("toolu_2", "Read", 4).to_vec(),
            vec![say("Two are in.", 5)],
            call("toolu_3", "Edit", 6).to_vec(),
            vec![mid("b3", 7)],
            call("toolu_4", "Edit", 8).to_vec(),
            vec![
                say("Edited.", 9),
                json!({"type":"user","timestamp":at(20),"origin":{"kind":"task-notification"},"taskDelivery":given("b4"),"message":{"role":"user","content":notice("b4")}}),
                json!({"type":"user","timestamp":at(21),"isMeta":true,"origin":{"kind":"task-notification"},"taskDelivery":given("b5"),"message":{"role":"user","content":format!("[SYSTEM NOTIFICATION]\n\n{}", notice("b5"))}}),
                say("All are in.", 22),
                json!({"type":"user","timestamp":at(30),"message":{"role":"user","content":"thanks"}}),
                say("Welcome.", 31),
            ],
        ]
        .concat();
        let stream = |records: &[Value], side: bool| {
            let body: String = records
                .iter()
                .map(|v| {
                    let mut v = v.clone();
                    if side {
                        v["isSidechain"] = json!(true);
                        v["agentId"] = json!("a1221");
                    }
                    v.to_string() + "\n"
                })
                .collect();
            let p = tmp("background-ends.jsonl");
            std::fs::write(&p, body).unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            String::from_utf8(buf).unwrap()
        };
        // The same transcripts as a client that wrote neither key leaves them.
        let older: Vec<Value> = records
            .iter()
            .map(|v| {
                let mut v = v.clone();
                for o in ["", "/attachment"] {
                    if let Some(o) = v.pointer_mut(o).and_then(Value::as_object_mut) {
                        o.remove("taskDelivery");
                        o.remove("yieldCallId");
                    }
                }
                v
            })
            .collect();
        let main = stream(&records, false);
        assert_eq!(main, stream(&older, false), "a main session's");
        let without: Vec<Value> = records
            .iter()
            .filter(|v| v["type"] != "attachment")
            .cloned()
            .collect();
        assert_eq!(main, stream(&without, false), "with no mid-turn notice");
        let sub = stream(&records, true);
        assert_eq!(sub, stream(&older, true), "a sub-agent's");
        let lines = |s: &str| s.matches("Background command").count();
        assert_eq!(
            (lines(&main), lines(&sub)),
            (2, 5),
            "premise: the lines stated: {main}{sub}"
        );
        assert!(!main.contains("41 nests") && !sub.contains("41 nests"));
    }

    /// #s920: a sub-agent's task notice picked up mid-turn is a row of its run on the pages; the
    /// stream states it as the result line a notice between turns is, right after the run, whose
    /// `tools` stay the calls it made.
    #[test]
    fn a_task_notice_in_a_run_is_a_result_line_after_it() {
        let notice = |cmd: &str| {
            format!("<task-notification>\n<task-id>b920</task-id>\n<status>completed</status>\n<summary>Background command \"{cmd}\" completed (exit code 0)</summary>\n</task-notification>")
        };
        let side = |mut v: Value| {
            let o = v.as_object_mut().unwrap();
            o.insert("isSidechain".into(), json!(true));
            o.insert("agentId".into(), json!("a920"));
            v.to_string() + "\n"
        };
        let body: String = [
            json!({"type":"user","cwd":"/r","timestamp":"2026-12-08T10:00:00.000Z","message":{"role":"user","content":"count the nests"}}),
            json!({"type":"assistant","timestamp":"2026-12-08T10:00:01.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Counting."}]}}),
            json!({"type":"user","timestamp":"2026-12-08T10:00:02.000Z","isMeta":true,"origin":{"kind":"task-notification"},"message":{"role":"user","content":notice("first")}}),
            json!({"type":"assistant","timestamp":"2026-12-08T10:00:03.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_r","name":"Bash","input":{"command":"wc -l nests.md"}}]}}),
            json!({"type":"attachment","timestamp":"2026-12-08T10:00:03.500Z","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":notice("second")}}),
            json!({"type":"user","timestamp":"2026-12-08T10:00:04.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_r","content":"40 nests.md"}]}}),
            json!({"type":"assistant","timestamp":"2026-12-08T10:00:05.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Forty nests."}]}}),
        ]
        .into_iter()
        .map(side)
        .collect();
        let p = tmp("task-notice.jsonl");
        std::fs::write(&p, body).unwrap();
        let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
        assert!(
            s.blocks()
                .iter()
                .any(|b| matches!(b, Block::Thinking { tools, .. }
                if matches!(tools.as_slice(), [Block::ToolUse { .. }, Block::TaskNotice(_)]))),
            "premise: the mid-turn notice is a row of the Bash run: {:#?}",
            s.blocks()
        );
        let mut buf = Vec::new();
        write_block_stream(&s, &mut buf).unwrap();
        let _ = std::fs::remove_file(&p);
        let lines: Vec<Value> = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let shape: Vec<(String, String)> = lines
            .iter()
            .map(|v| {
                (
                    v["kind"].as_str().unwrap().to_string(),
                    v["text"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect();
        let line = |k: &str, t: &str| (k.to_string(), t.to_string());
        assert_eq!(
            shape,
            [
                line("user", "count the nests"),
                line("assistant", "Counting."),
                line(
                    "tool",
                    "Background command \"first\" completed (exit code 0)"
                ),
                line("act", ""),
                line(
                    "tool",
                    "Background command \"second\" completed (exit code 0)"
                ),
                line("assistant", "Forty nests."),
            ],
            "{lines:#?}"
        );
        assert_eq!(
            lines[3]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["bash"],
            "the run's tools are its calls: {lines:#?}"
        );
        assert_eq!(
            lines
                .iter()
                .map(|v| v["i"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            (0..lines.len() as u64).collect::<Vec<_>>()
        );
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(
            keys(&lines[4]),
            keys(&lines[2]),
            "the same line a notice between turns is"
        );
    }

    /// #s993 (Hong's choice on #s994): a Claude call carries `ms` as a Codex call does, its time
    /// read from its record's timestamp and its result record's; a success adds no `status`.
    #[test]
    fn a_claude_call_carries_ms_from_its_result() {
        let p = tmp("call-time.jsonl");
        let lines = [
            r#"{"type":"user","cwd":"/w","timestamp":"2026-12-11T09:59:59.000Z","message":{"role":"user","content":"rename the tern field"}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:00:00.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"/w/tern.rs","old_string":"a","new_string":"b"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-11T10:12:34.250Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"e1","content":"The file /w/tern.rs has been updated."}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:12:35.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Renamed."}]}}"#,
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
        let mut buf = Vec::new();
        write_block_stream(&s, &mut buf).unwrap();
        let _ = std::fs::remove_file(&p);
        let edit = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|v| v["name"] == "Edit")
            .expect("the edit's line");
        assert_eq!(edit["ms"], 754_250, "{edit}");
        assert!(edit.get("status").is_none(), "{edit}");
    }

    /// #s1101: a `call-started` line (client 2.1.349), written before the thinking of the message
    /// that makes its call and stamped after the call, is no line time. #s1107: it gives its call
    /// a `wait_ms`, any wait, under a second too. Apart from that the stream is the same with it
    /// as without it, byte for byte, the call's `ms` included, which still runs from the call's
    /// own record to its result.
    #[test]
    fn a_call_started_line_adds_only_wait_ms_to_the_stream() {
        let prompt = r#"{"type":"user","cwd":"/w","timestamp":"2026-12-17T01:00:00.000Z","message":{"role":"user","content":"list the notes"}}"#;
        let started = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:05.057Z","toolUseId":"b1","name":"Bash","input":{"command":"ls notes"},"promptUuid":"u1","lastRowUuid":"u1"}"#;
        let lines = [
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:04.000Z","message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"look","signature":"sig"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:05.000Z","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls notes"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-17T01:00:08.250Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"a.md"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:09.000Z","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"One note."}]}}"#,
        ];
        let stream = |name: &str, head: &[&str]| -> String {
            let p = tmp(name);
            let all: Vec<&str> = head.iter().chain(lines.iter()).copied().collect();
            std::fs::write(&p, all.join("\n") + "\n").unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            String::from_utf8(buf).unwrap()
        };
        let with = stream("call-started-with.jsonl", &[prompt, started]);
        let without = stream("call-started-without.jsonl", &[prompt]);
        let thinking = with
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|v| v["tools"].is_array())
            .expect("the thinking span's line");
        let bash = &thinking["tools"][0];
        assert_eq!(
            (&bash["name"], &bash["ms"]),
            (&json!("Bash"), &json!(3_250)),
            "the call's time, from its record to its result: {thinking}"
        );
        assert_eq!(
            thinking["duration_secs"], 4,
            "the thinking timed from the prompt: {thinking}"
        );
        assert_eq!(
            bash["wait_ms"], 57,
            "the call's wait, 01:00:05.000 to 01:00:05.057: {thinking}"
        );
        assert_only_wait_ms_differs(&with, &without);
    }

    /// `with` is `without` byte for byte, but for the lines that carry a `wait_ms`, which are the
    /// same once it is taken out.
    fn assert_only_wait_ms_differs(with: &str, without: &str) {
        fn strip(v: &mut Value) {
            match v {
                Value::Object(o) => {
                    o.remove("wait_ms");
                    o.values_mut().for_each(strip);
                }
                Value::Array(a) => a.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let (a, b): (Vec<&str>, Vec<&str>) = (with.lines().collect(), without.lines().collect());
        assert_eq!(a.len(), b.len(), "as many lines:\n{with}\n--\n{without}");
        for (x, y) in a.iter().zip(&b) {
            if x.contains("\"wait_ms\"") {
                let mut x = serde_json::from_str::<Value>(x).unwrap();
                strip(&mut x);
                assert_eq!(x, serde_json::from_str::<Value>(y).unwrap(), "but the wait");
            } else {
                assert_eq!(x, y, "the same line, byte for byte");
            }
        }
    }

    /// #s1107 (Hong's choice on #s1102, option 1): a call with a `call-started` carries `wait_ms`,
    /// that record's timestamp minus the call record's, whether it comes before the call record
    /// in the file or after it; one without carries none. `ms` is what it was, from the call's
    /// record to its result, and the rest of the stream is byte-identical.
    #[test]
    fn a_call_started_gives_its_call_wait_ms() {
        let prompt = r#"{"type":"user","cwd":"/w","timestamp":"2026-12-17T01:00:00.000Z","message":{"role":"user","content":"count the terns"}}"#;
        let before = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:06.600Z","toolUseId":"b1","name":"Edit","input":{"file_path":"/w/tern.rs","old_string":"a","new_string":"b"},"promptUuid":"u1","lastRowUuid":"u1"}"#;
        let call1 = r#"{"type":"assistant","timestamp":"2026-12-17T01:00:05.000Z","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Edit","input":{"file_path":"/w/tern.rs","old_string":"a","new_string":"b"}}]}}"#;
        let result1 = r#"{"type":"user","timestamp":"2026-12-17T01:00:08.250Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"The file /w/tern.rs has been updated."}]}}"#;
        let call2 = r#"{"type":"assistant","timestamp":"2026-12-17T01:00:09.000Z","message":{"id":"m2","role":"assistant","content":[{"type":"tool_use","id":"b2","name":"Write","input":{"file_path":"/w/skua.md","content":"skua"}}]}}"#;
        let after = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:10.600Z","toolUseId":"b2","name":"Write","input":{"file_path":"/w/skua.md","content":"skua"},"promptUuid":"u1","lastRowUuid":"u1"}"#;
        let result2 = r#"{"type":"user","timestamp":"2026-12-17T01:00:11.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b2","content":"File created successfully at: /w/skua.md"}]}}"#;
        let call3 = r#"{"type":"assistant","timestamp":"2026-12-17T01:00:12.000Z","message":{"id":"m3","role":"assistant","content":[{"type":"tool_use","id":"b3","name":"Edit","input":{"file_path":"/w/petrel.rs","old_string":"c","new_string":"d"}}]}}"#;
        let result3 = r#"{"type":"user","timestamp":"2026-12-17T01:00:13.500Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b3","content":"The file /w/petrel.rs has been updated."}]}}"#;
        let answer = r#"{"type":"assistant","timestamp":"2026-12-17T01:00:14.000Z","message":{"id":"m4","role":"assistant","content":[{"type":"text","text":"Done."}]}}"#;
        let stream = |name: &str, lines: &[&str]| -> String {
            let p = tmp(name);
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            String::from_utf8(buf).unwrap()
        };
        let with = stream(
            "wait-with.jsonl",
            &[
                prompt, before, call1, result1, call2, after, result2, call3, result3, answer,
            ],
        );
        let without = stream(
            "wait-without.jsonl",
            &[
                prompt, call1, result1, call2, result2, call3, result3, answer,
            ],
        );
        fn calls(v: &Value, out: &mut Vec<Value>) {
            match v {
                Value::Object(o) => {
                    if o.get("kind").and_then(Value::as_str) != Some("thinking")
                        && o.contains_key("ms")
                    {
                        out.push(v.clone());
                    }
                    o.values().for_each(|x| calls(x, out));
                }
                Value::Array(a) => a.iter().for_each(|x| calls(x, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for l in with.lines() {
            calls(&serde_json::from_str(l).unwrap(), &mut found);
        }
        let call = |target: &str| {
            found
                .iter()
                .find(|c| c["target"].as_str().is_some_and(|t| t.contains(target)))
                .unwrap_or_else(|| panic!("the {target} call: {found:#?}"))
                .clone()
        };
        let (tern, skua, petrel) = (call("tern.rs"), call("skua.md"), call("petrel.rs"));
        assert_eq!(
            (&tern["ms"], &tern["wait_ms"]),
            (&json!(3_250), &json!(1_600)),
            "a call-started before the call record: {tern}"
        );
        assert_eq!(
            (&skua["ms"], &skua["wait_ms"]),
            (&json!(2_000), &json!(1_600)),
            "a call-started after the call record: {skua}"
        );
        assert_eq!(petrel["ms"], 1_500, "{petrel}");
        assert!(
            petrel.get("wait_ms").is_none(),
            "no call-started, no wait_ms: {petrel}"
        );
        assert_only_wait_ms_differs(&with, &without);
    }

    /// #s1398 (Hong's choice on #s1400): a call a hook allowed at its permission prompt carries
    /// `allowed_by`, "hook"; one the person allowed carries nothing, and apart from that field the
    /// two streams hold the same values.
    #[test]
    fn a_call_a_hook_allowed_says_so_in_the_stream() {
        let stream = |name: &str, by: &str| -> String {
            let p = tmp(name);
            let lines = [
                r#"{"type":"user","cwd":"/w","timestamp":"2026-12-29T01:00:00.000Z","message":{"role":"user","content":"count the terns"}}"#.to_string(),
                r#"{"type":"assistant","timestamp":"2026-12-29T01:00:05.000Z","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"count-terns"}}]}}"#.to_string(),
                format!(r#"{{"type":"user","timestamp":"2026-12-29T01:00:08.000Z","permissionDecision":{{"decision":"accept",{by},"reasonCode":"safetyCheck"}},"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"b1","content":"42"}}]}}}}"#),
                r#"{"type":"assistant","timestamp":"2026-12-29T01:00:09.000Z","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"Forty-two."}]}}"#.to_string(),
            ];
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
            let s = parse_session_as(Agent::CLAUDE, &p).unwrap();
            let mut buf = Vec::new();
            write_block_stream(&s, &mut buf).unwrap();
            let _ = std::fs::remove_file(&p);
            String::from_utf8(buf).unwrap()
        };
        let (hook, person) = (
            stream(
                "allowed-hook.jsonl",
                r#""source":"hook","reasonType":"hook""#,
            ),
            // The person's yes has no `reasonType` in any record measured.
            stream("allowed-person.jsonl", r#""source":"user_temporary""#),
        );
        assert_eq!(hook.matches(r#""allowed_by":"hook""#).count(), 1, "{hook}");
        assert!(!person.contains("allowed_by"), "{person}");
        fn drop_it(v: &mut Value) {
            match v {
                Value::Object(o) => {
                    o.remove("allowed_by");
                    o.values_mut().for_each(drop_it);
                }
                Value::Array(a) => a.iter_mut().for_each(drop_it),
                _ => {}
            }
        }
        let read = |s: &str| -> Vec<Value> {
            s.lines()
                .map(|l| {
                    let mut v = serde_json::from_str(l).unwrap();
                    drop_it(&mut v);
                    v
                })
                .collect()
        };
        assert_eq!(read(&hook), read(&person), "nothing else moves");
    }

    /// The execution facts: `status`/`exit`/`ms` from [`ToolExecution`], names stable and
    /// lowercase, `ms` a plain integer — nothing re-inferred from output text.
    #[test]
    fn tool_execution_facts_ride_along() {
        let b = Block::ToolUse {
            name: "Bash".into(),
            target: "cargo test".into(),
            diffs: Vec::new(),
            output: Some("2 passed".into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: Some(ToolExecution {
                status: Some(ToolStatus::Failed),
                exit_code: Some(101),
                duration: Some(ToolDuration {
                    secs: 0,
                    nanos: 530_000_000,
                }),
                outside_sandbox: false,
                hidden_failure: None,
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            }),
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
        };
        let mut o = Map::new();
        block_fields(&b, &mut o);
        let v = Value::Object(o);
        assert_eq!(v["name"], "Bash");
        assert_eq!(v["target"], "cargo test");
        assert_eq!(v["output"], "2 passed");
        assert_eq!(v["status"], "failed");
        assert_eq!(v["exit"], 101);
        assert_eq!(v["ms"], 530);
        assert!(
            v.get("sent").is_none(),
            "only a message sent carries `sent`"
        );
        // #s1138: a call naming a file the session created is the pages' stamp only: the stream
        // writes it as it writes any call.
        let mut own = b.clone();
        if let Block::ToolUse { own_file, .. } = &mut own {
            *own_file = Some("/w/notes.md".into());
        }
        let mut with_own = Map::new();
        block_fields(&own, &mut with_own);
        assert_eq!(Value::Object(with_own), v, "the stream carries no own_file");
        // #s1397: the warning a refused call's permission prompt showed is drawn on the pages and in
        // the TUI only: the stream writes the call as it writes one without it.
        let mut warned = b.clone();
        if let Block::ToolUse { prompt_warning, .. } = &mut warned {
            *prompt_warning = Some("This counts every nest.".into());
        }
        let mut with_warning = Map::new();
        block_fields(&warned, &mut with_warning);
        assert_eq!(
            Value::Object(with_warning),
            v,
            "the stream carries no prompt_warning"
        );
        // #s600: the word for a call a hook or a permission rule stopped before it ran.
        let mut blocked = b.clone();
        if let Block::ToolUse {
            execution: Some(e), ..
        } = &mut blocked
        {
            e.status = Some(ToolStatus::Blocked);
        }
        let mut o = Map::new();
        block_fields(&blocked, &mut o);
        assert_eq!(Value::Object(o)["status"], "blocked");
        // #s827: what a command's output reported that its exit code hid is the pages' and the
        // TUI's mark only: a call carrying nothing else writes what a call with no execution does.
        let with = |execution: Option<ToolExecution>| {
            let mut call = b.clone();
            if let Block::ToolUse { execution: e, .. } = &mut call {
                *e = execution;
            }
            let mut o = Map::new();
            block_fields(&call, &mut o);
            Value::Object(o)
        };
        assert_eq!(
            with(Some(ToolExecution {
                status: None,
                exit_code: None,
                duration: None,
                outside_sandbox: false,
                hidden_failure: Some(crate::model::HiddenFailure::Tests),
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            })),
            with(None),
            "--json does not carry it"
        );
    }

    /// #s83: a SendMessage carries the words it sent as `sent`, beside its receipt as `output`.
    #[test]
    fn a_message_sent_rides_along() {
        let b = Block::ToolUse {
            name: "SendMessage".into(),
            target: "Reply to skua-HD".into(),
            diffs: Vec::new(),
            output: Some(r#"{"success":true,"message":"sent"}"#.into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: Some("both are done".into()),
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let mut o = Map::new();
        block_fields(&b, &mut o);
        let v = Value::Object(o);
        assert_eq!(v["sent"], "both are done");
        assert_eq!(v["output"], r#"{"success":true,"message":"sent"}"#);
        assert!(
            v.get("saved_output").is_none(),
            "only a cut output carries `saved_output`"
        );
    }

    /// #s115: a cut Bash output names the file holding the whole of it as `saved_output`.
    #[test]
    fn a_cut_outputs_saved_file_rides_along() {
        let b = Block::ToolUse {
            name: "Bash".into(),
            target: "cargo test".into(),
            diffs: Vec::new(),
            output: Some("[Output too large: …]\n\nline 1".into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: Some("/w/tool-results/b1.txt".into()),
            background_output: Some("/private/tmp/claude-502/-w/s1/tasks/b1.output".into()),
            saved_copy: Some("/private/tmp/claude-502/-w/s1/scratchpad/c1/page.html".into()),
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let mut o = Map::new();
        block_fields(&b, &mut o);
        let o = Value::Object(o);
        assert_eq!(o["saved_output"], "/w/tool-results/b1.txt");
        // #s808: a background command's output file is the pages' alone, offered as a link; the
        // `--json` stream is unchanged (its `output` still holds the client's sentence naming it).
        // #s814: so is an Artifact read's saved copy, which its text names.
        assert!(
            o.get("background_output").is_none() && o.get("saved_copy").is_none(),
            "--json carries no background_output and no saved_copy: {o}"
        );
    }
}
