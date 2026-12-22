use claude_replay_engine::seam::CoverageField;
use claude_replay_engine::seam::CreatedBy;
use claude_replay_engine::seam::{
    epoch_secs, note_unknown, parse_marker, parse_path_timed_for, relativize, AgentStatus,
    AssistantPhase, Attachment, AttachmentContent, AttachmentKind, Block, CompactTrigger,
    LinePreprocessor, LoadedAttachment, Message, Metrics, NoteKind, PreprocessedLine, ReplyContext,
    Shaping, SpanHint, SubAgent, TaskOp, Todo, ToolDuration, ToolExecution, ToolStatus, UnknownAt,
    UsdCost,
};
#[cfg(test)]
use claude_replay_engine::seam::{
    replay, stamp_user_turns, BlockIndex, EpochSeconds, SessionAccumulator,
};
use claude_replay_engine::seam::{taskq_create_ops, taskq_ops};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const AGENT_PATH_KEY_PREFIX: &str = "codex-agent-";
const SUBAGENT_THREAD_RESULT_PREFIX: &str = "\0codex-subagent-thread:";
// Adapter-private L2 names. `semantic_exec_messages` uses them to carry Codex's structured
// `parsed_cmd` actions through the ordinary ToolUse join; `codex_finish` consumes every one and
// emits only the canonical Read/Grep/LS activity vocabulary, with the command detail attached to
// the final action's output.
// They must never reach a Session or a presenter. The per-line `Message` stream a collector
// reads DOES carry them; `tool_is_call` tells it the detail is not a call.
const EXPLORE_READ: &str = "__codex_explore_read";
const EXPLORE_SEARCH: &str = "__codex_explore_search";
const EXPLORE_LIST: &str = "__codex_explore_list";
const EXPLORE_DETAIL: &str = "__codex_explore_detail";
/// Marks a result the adapter wrote about an edit (a rename, a rejected patch): the one output
/// an edit card keeps (#s21). Never in a transcript; `tur` is `Null` for every Codex record.
const EDIT_NOTE: &str = "__codex_edit_note";
/// Marks the empty result the adapter writes after a file a finished patch added (#s1139), which
/// draws nothing: what [`file_call`] reads as "this call created its file". Never in a transcript.
const FILE_ADDED: &str = "__codex_file_added";
/// The id Codex gives this machine among a session's environments (its reserved local id).
const LOCAL_ENVIRONMENT: &str = "local";

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct CodexLinePreprocessor {
    child: Option<ChildRollout>,
    /// Native header provenance for content-free format-drift observations after resume.
    #[serde(default)]
    source_version: Option<String>,
    #[serde(default)]
    source_session: Option<String>,
    /// Codex 0.147+ records the model-facing `functions.exec` wrapper as a
    /// `custom_tool_call`, then records the operation the TUI actually shows as an
    /// `event_msg/item_completed` (`CommandExecution`, `FileChange`, …). The session's
    /// CLI version selects that schema; older wrappers have no semantic mirror and must
    /// remain visible.
    #[serde(default)]
    semantic_exec: bool,
    /// Wrapper call ids whose result is transport noise. This must ride the cursor:
    /// a durable resume can land between the call and its output.
    #[serde(default)]
    transport_calls: HashSet<String>,
    /// The patches an `apply_patch` wrapper carried, by wrapper call id, until either the
    /// `FileChange` mirror arrives (the edit is drawn from that) or the wrapper's output does
    /// (#s21). A patch Codex REJECTED gets no mirror at all, so without this the attempt
    /// vanished from the transcript: 4 of 147 on the owner's machine, each a "verification
    /// failed". Rides the cursor for the same reason `transport_calls` does.
    #[serde(default)]
    unmirrored_patches: HashMap<String, Vec<String>>,
    /// Which machines the transcript has said the session has (#s1139). Rides the cursor, since
    /// the record that says so is far above most resume points.
    #[serde(default)]
    machines: Machines,
    /// Latest accepted session cwd, used to relativize paths in `FileChange` events.
    #[serde(default)]
    cwd: String,
    /// Latest per-interaction context occupancy. Codex writes the compaction boundary before
    /// its post-compaction usage snapshot, so the adapter retains the preceding snapshot here
    /// to populate the canonical divider's `before → after` fields.
    #[serde(default)]
    last_context_tokens: Option<u64>,
    /// The pre-compaction occupancy waiting for the next `token_count`. This rides the durable
    /// cursor because a live/cache split can land in the few records between the two halves.
    #[serde(default)]
    pending_compaction_pre_tokens: Option<u64>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ChildRollout {
    session_started_at: f64,
    agent_path: String,
    skipping_parent_snapshot: bool,
}

impl CodexLinePreprocessor {
    fn remember_session(&mut self, value: &Value) {
        update_preprocessor_session(value, &mut self.cwd, &mut self.semantic_exec);
        self.source_version = value
            .pointer("/payload/cli_version")
            .and_then(Value::as_str)
            .map(str::to_string);
        self.source_session = value
            .pointer("/payload/id")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
}

impl LinePreprocessor for CodexLinePreprocessor {
    /// Cursor state (#14): the whole self. The child-rollout boundary machine is learned from
    /// the transcript's FIRST lines, which a resumed fold never re-reads — without this, a
    /// resume inside the parent-snapshot region would replay the cloned parent as child
    /// history, the exact bug the preprocessor exists to prevent.
    fn state(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    fn restore(&mut self, state: &Value) {
        if let Ok(p) = serde_json::from_value::<CodexLinePreprocessor>(state.clone()) {
            *self = p;
        }
    }

    fn process(&mut self, line: &str) -> PreprocessedLine {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return PreprocessedLine::Include;
        };

        // Before the parent's records a child rollout opens with are skipped: the child's own may
        // name its environments only where they changed.
        self.machines.read(&value);

        if value.get("type").and_then(Value::as_str) == Some("session_meta") {
            if let Some(spawn) = value.pointer("/payload/source/subagent/thread_spawn") {
                if self.child.is_none() {
                    self.child = Some(ChildRollout {
                        session_started_at: value
                            .get("timestamp")
                            .and_then(Value::as_str)
                            .and_then(epoch_secs)
                            .unwrap_or_default(),
                        agent_path: spawn
                            .get("agent_path")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        skipping_parent_snapshot: false,
                    });
                }
                self.remember_session(&value);
                return PreprocessedLine::Include;
            }
            // A second session_meta in a child rollout starts a physical copy of the parent's
            // transcript. It is bootstrap context, not authored child history.
            if let Some(child) = self.child.as_mut() {
                child.skipping_parent_snapshot = true;
                return PreprocessedLine::Ignore;
            }
            self.remember_session(&value);
        }

        if let Some(child) = self.child.as_mut() {
            if child.skipping_parent_snapshot {
                let starts_this_child = value.get("type").and_then(Value::as_str)
                    == Some("event_msg")
                    && value.pointer("/payload/type").and_then(Value::as_str)
                        == Some("task_started")
                    && value
                        .pointer("/payload/started_at")
                        .and_then(Value::as_f64)
                        .is_some_and(|started| (started - child.session_started_at).abs() <= 5.0);
                if starts_this_child {
                    child.skipping_parent_snapshot = false;
                    return PreprocessedLine::Include;
                }
                return PreprocessedLine::Ignore;
            }
        }

        if value.get("type").and_then(Value::as_str) == Some("response_item")
            && value.pointer("/payload/type").and_then(Value::as_str) == Some("message")
            && value.pointer("/payload/role").and_then(Value::as_str) == Some("user")
        {
            note_reply_drift(
                &value,
                self.source_version.as_deref(),
                self.source_session.as_deref(),
            );
            let mut messages = Vec::new();
            decode_value(value, &mut self.cwd, &mut messages);
            return PreprocessedLine::Messages(messages);
        }

        if value.get("type").and_then(Value::as_str) == Some("event_msg")
            && value.pointer("/payload/type").and_then(Value::as_str) == Some("token_count")
        {
            if let Some(post_tokens) = codex_context_tokens(&value) {
                self.last_context_tokens = Some(post_tokens);
                if let Some(pre_tokens) = self.pending_compaction_pre_tokens.take() {
                    return PreprocessedLine::Messages(vec![Message::CompactUsage {
                        pre_tokens,
                        post_tokens,
                    }]);
                }
            }
        }

        if value.get("type").and_then(Value::as_str) == Some("compacted") {
            let pre_tokens = self.last_context_tokens.unwrap_or(0);
            self.pending_compaction_pre_tokens = self.last_context_tokens;
            let ts = value
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(epoch_secs);
            let mut messages = vec![
                Message::LineStart(ts),
                Message::CompactBoundary {
                    trigger: CompactTrigger::Auto,
                    pre_tokens,
                    post_tokens: 0,
                },
            ];
            if let Some(text) = value
                .pointer("/payload/message")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
            {
                messages.push(Message::CompactSummary {
                    text: text.to_string(),
                });
            }
            return PreprocessedLine::Messages(messages);
        }

        // The modern Codex tool transport is two-layered:
        //
        //   response_item/custom_tool_call name=exec   (JavaScript orchestration)
        //   event_msg/item_completed                  (the command/edit Codex renders)
        //   response_item/custom_tool_call_output      (wrapper receipt)
        //
        // Normalize only here, in the Codex adapter. The engine and every presenter keep
        // consuming their existing Claude-shaped `Bash`/`Edit` vocabulary.
        if value.get("type").and_then(Value::as_str) == Some("response_item") {
            let payload = &value["payload"];
            let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
            let call_id = payload.get("call_id").and_then(Value::as_str).unwrap_or("");

            if matches!(kind, "function_call_output" | "custom_tool_call_output")
                && self.transport_calls.remove(call_id)
            {
                let rejected = self
                    .unmirrored_patches
                    .remove(call_id)
                    .zip(rejected_patch_reason(payload));
                if let Some((patches, reason)) = rejected {
                    let ts = value
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .and_then(epoch_secs);
                    return PreprocessedLine::Messages(rejected_patch_messages(
                        call_id, ts, &patches, &reason, &self.cwd,
                    ));
                }
                return PreprocessedLine::Ignore;
            }

            if self.semantic_exec && is_wait_transport(payload) {
                if !call_id.is_empty() {
                    self.transport_calls.insert(call_id.to_string());
                }
                return PreprocessedLine::Ignore;
            }

            if let Some((raw_name, input)) = orchestrated_task_call(payload) {
                if !call_id.is_empty() {
                    self.transport_calls.insert(call_id.to_string());
                }
                let ts = value
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(epoch_secs);
                let mut messages = vec![
                    Message::LineStart(ts),
                    Message::ToolUse {
                        id: call_id.to_string(),
                        name: raw_name.to_string(),
                        input: input.clone(),
                        cwd: self.cwd.clone(),
                    },
                ];
                if let Some(op) = codex_task_op(raw_name, &input) {
                    messages.push(Message::TaskOp(op));
                }
                if raw_name == "update_plan" {
                    messages.push(Message::ToolResult {
                        tool_use_id: call_id.to_string(),
                        text: codex_plan_update_text(&input),
                        tur: Value::Null,
                        is_error: None,
                    });
                }
                return PreprocessedLine::Messages(messages);
            }

            if self.semantic_exec && is_semantic_exec_transport(payload) {
                if !call_id.is_empty() {
                    self.transport_calls.insert(call_id.to_string());
                    let patches = payload
                        .get("input")
                        .and_then(Value::as_str)
                        .filter(|code| code.contains("tools.apply_patch("))
                        .map(patch_literals)
                        .unwrap_or_default();
                    if !patches.is_empty() {
                        self.unmirrored_patches.insert(call_id.to_string(), patches);
                    }
                }
                return PreprocessedLine::Ignore;
            }
        }

        // A `FileChange` is the mirror of whichever `apply_patch` wrapper is in flight: Codex
        // writes it between the wrapper's call and its output, and names no call id to match.
        if value.pointer("/payload/item/type").and_then(Value::as_str) == Some("FileChange") {
            self.unmirrored_patches.clear();
        }

        if self.semantic_exec {
            if let Some(messages) =
                semantic_exec_messages(&value, &self.cwd, self.machines.this_one_alone())
            {
                return PreprocessedLine::Messages(messages);
            }
        }

        if value.get("type").and_then(Value::as_str) == Some("response_item")
            && value.pointer("/payload/type").and_then(Value::as_str) == Some("agent_message")
        {
            let payload = &value["payload"];
            let recipient = payload
                .get("recipient")
                .and_then(Value::as_str)
                .unwrap_or("");
            let author = payload.get("author").and_then(Value::as_str).unwrap_or("");
            let addressed_to_this_child = self
                .child
                .as_ref()
                .is_some_and(|child| !child.agent_path.is_empty() && recipient == child.agent_path);
            // A resumed fold starts above session_meta, so it cannot restore the child path.
            // Parent→descendant direction is an equivalent fallback for incoming assignments;
            // descendant→parent replies remain invisible in the parent's ordinary transcript.
            let incoming_from_parent = !author.is_empty()
                && recipient
                    .strip_prefix(author)
                    .is_some_and(|suffix| suffix.starts_with('/'));
            if addressed_to_this_child || incoming_from_parent {
                let text = payload
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|item| item.get("type").and_then(Value::as_str) == Some("input_text"))
                    .filter_map(|item| item.get("text").and_then(Value::as_str))
                    .filter(|text| !text.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    let ts = value
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .and_then(epoch_secs);
                    return PreprocessedLine::Messages(vec![
                        Message::LineStart(ts),
                        Message::UserText { text },
                    ]);
                }
            }
        }

        PreprocessedLine::Include
    }
}

fn codex_context_tokens(value: &Value) -> Option<u64> {
    value
        .pointer("/payload/info/last_token_usage/total_tokens")
        .and_then(Value::as_u64)
        .or_else(|| {
            value
                .pointer("/payload/info/last_token_usage/input_tokens")
                .and_then(Value::as_u64)
        })
}

fn update_preprocessor_session(value: &Value, cwd: &mut String, semantic_exec: &mut bool) {
    if let Some(next) = value
        .pointer("/payload/cwd")
        .and_then(Value::as_str)
        .filter(|next| !next.is_empty())
    {
        *cwd = next.to_string();
    }
    if let Some(version) = value
        .pointer("/payload/cli_version")
        .and_then(Value::as_str)
    {
        *semantic_exec = transport_ignored(version);
    }
}

/// Whether a session Codex `version` started draws each call from its mirror and leaves the
/// transport's lines (an `exec` or `wait` call and its receipt) out of the fold: 0.147 on. The
/// preprocessor ignores them, so no accumulator sees them either.
pub(crate) fn transport_ignored(version: &str) -> bool {
    codex_version_at_least(version, (0, 147, 0))
}

fn codex_version_at_least(version: &str, minimum: (u64, u64, u64)) -> bool {
    let mut parts = version.split('.').map(|part| {
        part.split_once('-')
            .map_or(part, |(number, _)| number)
            .parse::<u64>()
            .unwrap_or(0)
    });
    let found = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    found >= minimum
}

/// The orchestration calls whose outer `exec` item carries no user-facing meaning. Their
/// corresponding semantic `item_completed` record is mapped below. `write_stdin` is included:
/// a long-running command may have many polls, but Codex shows one completed command, not one
/// shell entry per poll.
fn is_semantic_exec_transport(payload: &Value) -> bool {
    if payload.get("type").and_then(Value::as_str) != Some("custom_tool_call")
        || payload.get("name").and_then(Value::as_str) != Some("exec")
    {
        return false;
    }
    let code = payload.get("input").and_then(Value::as_str).unwrap_or("");
    [
        "tools.exec_command(",
        "tools.write_stdin(",
        "tools.apply_patch(",
        "tools.web__run(",
    ]
    .iter()
    .any(|needle| code.contains(needle))
}

/// `functions.wait` polls an already-yielded orchestration cell. It is transport lifecycle,
/// not an agent action (the underlying command's `CommandExecution` event is the action).
fn is_wait_transport(payload: &Value) -> bool {
    payload.get("type").and_then(Value::as_str) == Some("function_call")
        && payload.get("name").and_then(Value::as_str) == Some("wait")
        && call_input(payload).get("cell_id").is_some()
}

/// Task/plan calls do not currently get a semantic `item_completed` mirror, so unwrap the
/// small JavaScript object literal from the outer exec and feed the existing task vocabulary.
fn orchestrated_task_call(payload: &Value) -> Option<(&'static str, Value)> {
    if payload.get("type").and_then(Value::as_str) != Some("custom_tool_call")
        || payload.get("name").and_then(Value::as_str) != Some("exec")
    {
        return None;
    }
    let code = payload.get("input").and_then(Value::as_str)?;
    for name in ["update_plan", "create_goal", "update_goal"] {
        if let Some(input) = js_tool_object(code, name) {
            return Some((name, input));
        }
    }
    None
}

/// Parse the JSON-like object passed to `tools.<name>(…)`. Codex-generated orchestration uses
/// JSON strings/arrays/values but occasionally leaves identifier-shaped object keys unquoted;
/// quote only those keys, outside strings, then let serde_json do the real parsing.
fn js_tool_object(code: &str, name: &str) -> Option<Value> {
    let marker = format!("tools.{name}(");
    let rest = code.split_once(&marker)?.1;
    let object = balanced_js_argument(rest)?;
    serde_json::from_str(&quote_bare_js_keys(object)).ok()
}

fn balanced_js_argument(input: &str) -> Option<&str> {
    let start = input.find('{')?;
    let mut depth = 0usize;
    let mut quote = None::<u8>;
    let mut escaped = false;
    for (offset, byte) in input.as_bytes()[start..].iter().copied().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == q {
                quote = None;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return input.get(start..=start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn quote_bare_js_keys(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len() + 16);
    let mut i = 0usize;
    let mut quote = None::<u8>;
    let mut escaped = false;
    let mut key_position = true;
    while i < bytes.len() {
        let byte = bytes[i];
        if !byte.is_ascii() {
            let Some(ch) = input.get(i..).and_then(|rest| rest.chars().next()) else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
            // A multi-byte char after `\` CONSUMES the escape, exactly as the byte path
            // below does — left set, it would swallow the string's closing quote and no
            // later key would ever be quoted.
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            out.push(byte as char);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => {
                quote = Some(byte);
                out.push(byte as char);
                i += 1;
            }
            b'{' | b',' => {
                key_position = true;
                out.push(byte as char);
                i += 1;
            }
            b':' => {
                key_position = false;
                out.push(':');
                i += 1;
            }
            b if key_position && (b.is_ascii_alphabetic() || b == b'_') => {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let mut after = i;
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < bytes.len() && bytes[after] == b':' {
                    out.push('"');
                    out.push_str(&input[start..i]);
                    out.push('"');
                } else {
                    out.push_str(&input[start..i]);
                }
            }
            _ => {
                out.push(byte as char);
                i += 1;
            }
        }
    }
    out
}

/// Map the TUI-facing Codex event vocabulary onto the canonical Claude-shaped tool
/// vocabulary. This is deliberately adapter-local: presenters only ever see Bash/Edit blocks
/// or canonical Read/Grep/LS activity spans. `this_machine_alone` is the preprocessor's, for a
/// patch that does not say where it ran.
fn semantic_exec_messages(
    value: &Value,
    fallback_cwd: &str,
    this_machine_alone: bool,
) -> Option<Vec<Message>> {
    if value.get("type").and_then(Value::as_str) != Some("event_msg")
        || value.pointer("/payload/type").and_then(Value::as_str) != Some("item_completed")
    {
        return None;
    }
    let item = value.pointer("/payload/item")?;
    let ts = value
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(epoch_secs);
    match item.get("type").and_then(Value::as_str)? {
        "CommandExecution" => {
            let id = item.get("id").and_then(Value::as_str).unwrap_or("");
            let command = command_execution_text(item)?;
            let cwd = command_execution_cwd(item).unwrap_or_else(|| fallback_cwd.to_string());
            let output = command_execution_output(item);
            // Both halves of the `taskq` decode arrive on this ONE item — the command that
            // ran and the records it printed — so the drafts and the ids they resolve are
            // built together, before either branch shapes the command into blocks. Ordinals
            // are namespaced by the item id, which both halves share.
            let mut task_ops = taskq_create_ops(id, &command);
            // The item is written when the command finished, with how long it ran, so its call
            // started that long before the line (#s1051 round 4): a lost call takes the records
            // made while it ran, and the line's time alone left it a window of a few seconds.
            let ran = item.get("duration").and_then(|d| {
                let secs = d.get("secs").and_then(Value::as_u64)?;
                let nanos = d.get("nanos").and_then(Value::as_u64).unwrap_or(0);
                Some(secs as f64 + nanos as f64 / 1e9)
            });
            if let (Some(end), Some(ran)) = (ts, ran) {
                for op in &mut task_ops {
                    if let TaskOp::TaskqExpect { at: at @ None, .. } = op {
                        *at = Some(end - ran);
                    }
                }
            }
            task_ops.extend(taskq_ops(id, &output));
            // An item with no output brings no result to the fold, which is where a call that
            // expected records learns it heard none (#s1053). Its records went where its
            // output did, so the item says so itself.
            if output.trim().is_empty()
                && task_ops
                    .iter()
                    .any(|op| matches!(op, TaskOp::TaskqExpect { .. }))
            {
                task_ops.push(TaskOp::TaskqUnheard {
                    tool_use_id: id.to_string(),
                    at: None,
                    background: false,
                });
            }
            let task_ops = task_ops.into_iter().map(Message::TaskOp);
            if let Some(mut exploration) = command_exploration_messages(item, id, &command, &cwd) {
                exploration.splice(
                    0..0,
                    std::iter::once(Message::LineStart(ts)).chain(task_ops),
                );
                return Some(exploration);
            }
            let mut messages = vec![Message::LineStart(ts)];
            messages.extend(task_ops);
            messages.push(Message::ToolUse {
                id: id.to_string(),
                name: "exec_command".to_string(),
                input: command_execution_input(serde_json::json!({ "cmd": command }), item),
                cwd,
            });
            if !output.trim().is_empty() {
                messages.push(Message::ToolResult {
                    tool_use_id: id.to_string(),
                    text: output,
                    tur: Value::Null,
                    is_error: Some(command_execution_failed(item)),
                });
            }
            Some(messages)
        }
        "FileChange" => {
            let changes = item.get("changes").and_then(Value::as_object)?;
            if changes.is_empty() {
                return None;
            }
            let event_id = item.get("id").and_then(Value::as_str).unwrap_or("edit");
            let applied_here = patch_applied_here(item, this_machine_alone);
            let mut messages = vec![Message::LineStart(ts)];
            for (index, (path, change)) in changes.iter().enumerate() {
                let kind = change
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("update");
                let header = match kind {
                    "add" => "*** Add File: ",
                    "delete" => "*** Delete File: ",
                    _ => "*** Update File: ",
                };
                let diff = change
                    .get("unified_diff")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                // #s21: an added or deleted file carries its text in `content` and an EMPTY
                // `unified_diff` (all 14 on the owner's machine), so the card had nothing to
                // draw. Its lines are the patch's `+` (added) or `-` (deleted) lines.
                let content = change.get("content").and_then(Value::as_str);
                let body = match (kind, content) {
                    ("add", Some(text)) if diff.is_empty() => prefixed_lines(text, '+'),
                    ("delete", Some(text)) if diff.is_empty() => prefixed_lines(text, '-'),
                    _ => diff.to_string(),
                };
                // A rename is `move_path` beside the diff (empty when only the name changed).
                let moved = change
                    .get("move_path")
                    .and_then(Value::as_str)
                    .filter(|to| !to.is_empty());
                let move_line = moved.map_or(String::new(), |to| format!("*** Move to: {to}\n"));
                let id = format!("{event_id}:{index}");
                messages.push(Message::ToolUse {
                    id: id.clone(),
                    name: "apply_patch".to_string(),
                    input: Value::String(format!("{header}{path}\n{move_line}{body}")),
                    cwd: fallback_cwd.to_string(),
                });
                if let Some(to) = moved {
                    messages.push(Message::ToolResult {
                        tool_use_id: id,
                        text: format!("Moved to {}", relativize(to, fallback_cwd)),
                        tur: serde_json::json!({ EDIT_NOTE: true }),
                        is_error: None,
                    });
                } else if kind == "add" && applied_here && names_one_file(path) {
                    messages.push(Message::ToolResult {
                        tool_use_id: id,
                        text: String::new(),
                        tur: serde_json::json!({ FILE_ADDED: true }),
                        is_error: None,
                    });
                }
            }
            Some(messages)
        }
        "Extension" if item.get("kind").and_then(Value::as_str) == Some("web.search") => {
            let id = item.get("id").and_then(Value::as_str).unwrap_or("web");
            let action = item.pointer("/action/type").and_then(Value::as_str);
            let action_url = item.pointer("/action/url").and_then(Value::as_str);
            let first_result_url = item
                .get("results")
                .and_then(Value::as_array)
                .and_then(|results| results.first())
                .and_then(|result| result.get("url"))
                .and_then(Value::as_str);
            let (name, input) = if action == Some("search") {
                let query = item
                    .pointer("/action/queries")
                    .and_then(Value::as_array)
                    .map(|queries| {
                        queries
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .filter(|query| !query.is_empty())
                    .or_else(|| {
                        item.get("query")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                ("WebSearch", serde_json::json!({ "query": query }))
            } else {
                (
                    "WebFetch",
                    serde_json::json!({
                        "description": action_url
                            .or(first_result_url)
                            .unwrap_or("open web result")
                    }),
                )
            };
            let mut messages = vec![
                Message::LineStart(ts),
                Message::ToolUse {
                    id: id.to_string(),
                    name: name.to_string(),
                    input,
                    cwd: fallback_cwd.to_string(),
                },
            ];
            let output = extension_results_text(item);
            if !output.is_empty() {
                messages.push(Message::ToolResult {
                    tool_use_id: id.to_string(),
                    text: output,
                    tur: Value::Null,
                    is_error: None,
                });
            }
            Some(messages)
        }
        _ => None,
    }
}

/// Whether a finished `FileChange` was applied, on this machine (#s1139). Codex gives every
/// finished one a status (`completed`, `failed`, `declined`; read in its source at 0.147, 0.160 and
/// 0.174), so one with none is not taken for applied. A patch can run on another machine, whose
/// paths name nothing here. A client from 2026-12-20 on says where (`environment_cwd`, its
/// `environment_id` `local` for this one). An older one does not say it here, so its patch counts
/// only while the session is known to have this machine alone ([`Machines`]).
fn patch_applied_here(item: &Value, this_machine_alone: bool) -> bool {
    item.get("status").and_then(Value::as_str) == Some("completed")
        && match item.get("environment_cwd").filter(|cwd| !cwd.is_null()) {
            Some(cwd) => {
                cwd.get("environment_id").and_then(Value::as_str) == Some(LOCAL_ENVIRONMENT)
            }
            None => this_machine_alone,
        }
}

/// Which machines a transcript has said its session has (#s1139). Codex calls them environments,
/// and its `world_state` record holds them by id: every one of them where the record is whole
/// (`full`), and otherwise a merge patch, only what changed (its source at 0.147). So a partial
/// record says which there are only after a whole one in the same transcript. A fork that points at
/// its parent's (`history_base`) opens with partial ones over what the parent's said, which is not
/// here, and may name this machine while the parent's other one goes unsaid. A session whose
/// environment context is off never says. Silence is never taken for this machine alone.
///
/// On three Macs (2026-12-22) all 26 sessions from 0.145 on say it, each naming `local` alone: 19
/// in their first record, and 7 of `codex exec` 0.178 in a partial one after a whole one that had
/// no such section.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Machines {
    /// A whole record has come, so what a partial one names is a change to something known.
    whole: bool,
    /// This machine is one of them, as last said since then.
    this_one: bool,
    /// Another has been named, whole record or not. It never goes back: a machine detached later
    /// may still be running a patch.
    another: bool,
}

impl Machines {
    fn this_one_alone(&self) -> bool {
        self.this_one && !self.another
    }

    fn read(&mut self, value: &Value) {
        self.another = self.another || names_another_environment(value);
        if value.get("type").and_then(Value::as_str) != Some("world_state") {
            return;
        }
        let full = value.pointer("/payload/full").and_then(Value::as_bool) == Some(true);
        self.whole = self.whole || full;
        if !self.whole {
            return;
        }
        let mut said = value.pointer("/payload/state").unwrap_or(&Value::Null);
        for key in ["environments", "environments", LOCAL_ENVIRONMENT] {
            match said.get(key) {
                Some(next) => said = next,
                // Nothing said of it: gone from a whole record, or with what held it, and as it
                // was after a partial one.
                None => {
                    self.this_one = self.this_one && !full && said.is_object();
                    return;
                }
            }
        }
        self.this_one = said.is_object();
    }
}

/// Whether a record names an environment other than this machine's (#s1139). Read in Codex's
/// source at 0.147 and 0.178. Three places name one: a `world_state` record's environments by id
/// ([`Machines`]); its `roster`, a list of names that a 0.178 feature, off by default, writes beside
/// an empty map (#s1181); and a patch's own text when there are several (`*** Environment ID: `,
/// right after `*** Begin Patch`). The text is looked for in the call as written, since the `exec`
/// wrapper's JavaScript may quote it any way or fill the name in: anything but `local` spelled out
/// counts as another, text that only quotes the marker included. A shell command that runs
/// `apply_patch` names its environment in an argument of its own, which only the `world_state`
/// record covers.
fn names_another_environment(value: &Value) -> bool {
    match value.get("type").and_then(Value::as_str) {
        Some("world_state") => {
            let said = &value["payload"]["state"]["environments"];
            let by_id = said["environments"].as_object();
            let listed = said["roster"].as_array();
            by_id.is_some_and(|all| all.keys().any(|id| id != LOCAL_ENVIRONMENT))
                || listed.is_some_and(|all| {
                    all.iter()
                        .any(|name| name.as_str() != Some(LOCAL_ENVIRONMENT))
                })
        }
        Some("response_item") => {
            let payload = &value["payload"];
            matches!(
                payload.get("type").and_then(Value::as_str),
                Some("custom_tool_call" | "function_call")
            ) && ["input", "arguments"]
                .iter()
                .filter_map(|key| payload.get(key).and_then(Value::as_str))
                .any(patch_names_another_environment)
        }
        _ => false,
    }
}

/// [`names_another_environment`]'s reading of a call's text.
fn patch_names_another_environment(call: &str) -> bool {
    call.split("*** Environment ID:").skip(1).any(|rest| {
        let id = rest
            .trim_start_matches(' ')
            .split(|c: char| c.is_whitespace() || matches!(c, '\\' | '"' | '\'' | '`'))
            .next();
        id != Some(LOCAL_ENVIRONMENT)
    })
}

/// Whether a patch's path names one file here whatever reads it (#s1139): absolute, since a
/// relative one is relative to the patch's own folder, and on one line, since the patch's header
/// line is where [`file_call`] reads it and would name another file.
fn names_one_file(path: &str) -> bool {
    path.starts_with('/') && !path.contains(['\n', '\r'])
}

/// Codex already parsed the shell script into the exact actions its TUI calls “Explored”. An
/// exploration is non-empty and contains only read/list/search actions; one unknown action makes
/// the whole command an ordinary “Ran” command. Preserve that decision instead of trying to
/// reverse-engineer it later from a lossy shell string.
fn command_exploration_messages(
    item: &Value,
    id: &str,
    command: &str,
    cwd: &str,
) -> Option<Vec<Message>> {
    let parsed = item.get("parsed_cmd").and_then(Value::as_array)?;
    if parsed.is_empty()
        || parsed.iter().any(|action| {
            !matches!(
                action.get("type").and_then(Value::as_str),
                Some("read" | "search" | "list_files")
            )
        })
    {
        return None;
    }

    let mut messages = Vec::with_capacity(parsed.len() + 2);
    for (index, action) in parsed.iter().enumerate() {
        let kind = action.get("type").and_then(Value::as_str)?;
        let cmd = action.get("cmd").and_then(Value::as_str).unwrap_or("");
        let path = action
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty());
        let (name, input) = match kind {
            "read" => (
                EXPLORE_READ,
                serde_json::json!({ "file_path": path.unwrap_or(cmd) }),
            ),
            "search" => {
                let query = action
                    .get("query")
                    .and_then(Value::as_str)
                    .filter(|query| !query.is_empty());
                let target = match (query, path) {
                    (Some(query), Some(path)) => {
                        format!("{query} in {}", relativize(path, cwd))
                    }
                    (Some(query), None) => query.to_string(),
                    _ => cmd.to_string(),
                };
                (EXPLORE_SEARCH, serde_json::json!({ "query": target }))
            }
            "list_files" => match path {
                Some(path) => (EXPLORE_LIST, serde_json::json!({ "path": path })),
                None => (EXPLORE_LIST, serde_json::json!({ "description": cmd })),
            },
            _ => unreachable!("validated parsed_cmd kind"),
        };
        messages.push(Message::ToolUse {
            id: format!("{id}:action:{index}"),
            name: name.to_string(),
            input,
            cwd: cwd.to_string(),
        });
    }

    // The parsed actions drive the collapsed semantic summary. The exact composite command and
    // its aggregate output remain available when the span is expanded; `codex_finish` moves this
    // private detail tool onto the final canonical action and therefore adds no fake Bash count.
    let detail_id = format!("{id}:detail");
    messages.push(Message::ToolUse {
        id: detail_id.clone(),
        name: EXPLORE_DETAIL.to_string(),
        input: command_execution_input(serde_json::json!({ "cmd": command }), item),
        cwd: cwd.to_string(),
    });
    let output = command_execution_output(item);
    if !output.trim().is_empty() {
        messages.push(Message::ToolResult {
            tool_use_id: detail_id,
            text: output,
            tur: Value::Null,
            is_error: Some(command_execution_failed(item)),
        });
    }
    Some(messages)
}

fn command_execution_input(mut input: Value, item: &Value) -> Value {
    if let Some(execution) = command_execution_metadata(item) {
        input.as_object_mut().expect("tool input object").insert(
            "__execution".to_string(),
            serde_json::to_value(execution).expect("ToolExecution serializes"),
        );
    }
    input
}

fn command_execution_metadata(item: &Value) -> Option<ToolExecution> {
    let status = item
        .get("status")
        .and_then(Value::as_str)
        .map(|status| match status {
            "completed" => ToolStatus::Completed,
            "failed" => ToolStatus::Failed,
            "declined" => ToolStatus::Declined,
            "cancelled" | "canceled" | "aborted" => ToolStatus::Cancelled,
            _ => ToolStatus::Unknown,
        });
    let exit_code = item
        .get("exit_code")
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok());
    let duration = item.get("duration").and_then(|duration| {
        let secs = duration.get("secs").and_then(Value::as_u64)?;
        let nanos = duration
            .get("nanos")
            .and_then(Value::as_u64)
            .and_then(|nanos| u32::try_from(nanos).ok())?;
        Some(ToolDuration { secs, nanos })
    });
    (status.is_some() || exit_code.is_some() || duration.is_some()).then_some(ToolExecution {
        status,
        exit_code,
        duration,
        outside_sandbox: false,
        hidden_failure: None,
        stop_timing_unknown: false,
        wait: None,
    })
}

fn extension_results_text(item: &Value) -> String {
    let Some(results) = item.get("results").and_then(Value::as_array) else {
        return String::new();
    };
    results
        .iter()
        .filter_map(|result| {
            let title = result.get("title").and_then(Value::as_str).unwrap_or("");
            let url = result.get("url").and_then(Value::as_str).unwrap_or("");
            let snippet = result.get("snippet").and_then(Value::as_str).unwrap_or("");
            let text = [title, url, snippet]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            (!text.is_empty()).then_some(text)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn command_execution_text(item: &Value) -> Option<String> {
    command_script(item.get("command")?)
}

/// The literal script behind a command value: a plain string, or an argv array whose
/// `-lc`/`-c` payload IS the script (`["/bin/zsh", "-lc", "cargo test"]`).
fn command_script(command: &Value) -> Option<String> {
    match command {
        Value::String(command) => Some(command.clone()),
        Value::Array(parts) => {
            let parts = parts.iter().filter_map(Value::as_str).collect::<Vec<_>>();
            if parts.len() >= 3 && matches!(parts.get(1), Some(&"-lc" | &"-c")) {
                parts.last().map(|command| (*command).to_string())
            } else {
                Some(parts.join(" "))
            }
        }
        _ => None,
    }
    .filter(|command| !command.trim().is_empty())
}

/// The shell script a tool CALL ran, if it ran one — the input half of the `taskq` decode
/// (`seam::taskq_create_ops`), which needs the command line rather than a tool input because
/// no two agents agree on where that line lives.
///
/// Codex writes it three ways, all of them here: `cmd` on a `function_call`'s parsed
/// arguments, `command` as a string or an argv array, and — under the orchestration
/// transport — a small JavaScript literal inside an `exec` call's code, which
/// [`js_tool_object`] already knows how to unwrap for the task calls.
fn codex_shell_script(raw_name: &str, input: &Value) -> Option<String> {
    if !matches!(
        raw_name,
        "exec" | "exec_command" | "shell" | "shell_command" | "bash"
    ) {
        return None;
    }
    if let Some(code) = input.as_str() {
        // `exec`'s input is JavaScript, not an object: `tools.exec_command({"cmd": "…"})`.
        return js_tool_object(code, "exec_command")
            .as_ref()
            .and_then(shell_script_of_object);
    }
    shell_script_of_object(input)
}

fn shell_script_of_object(input: &Value) -> Option<String> {
    ["cmd", "command"]
        .iter()
        .find_map(|key| input.get(key))
        .and_then(command_script)
}

fn command_execution_cwd(item: &Value) -> Option<String> {
    item.get("cwd")
        .and_then(Value::as_str)
        .filter(|cwd| !cwd.is_empty())
        .map(|cwd| cwd.strip_prefix("file://").unwrap_or(cwd).to_string())
}

fn command_execution_output(item: &Value) -> String {
    for key in ["formatted_output", "aggregated_output"] {
        if let Some(output) = item.get(key).and_then(Value::as_str) {
            return output.to_string();
        }
    }
    let stdout = item.get("stdout").and_then(Value::as_str).unwrap_or("");
    let stderr = item.get("stderr").and_then(Value::as_str).unwrap_or("");
    match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}{stderr}"),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (true, true) => String::new(),
    }
}

fn command_execution_failed(item: &Value) -> bool {
    item.get("exit_code")
        .and_then(Value::as_i64)
        .is_some_and(|code| code != 0)
        || item
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| status != "completed")
}

/// Whether a decoded `ToolUse` is an action (see `TranscriptAdapter::tool_is_call`). The
/// exploration-detail carrier is not: `semantic_exec_messages` emits it beside the parsed
/// read/search/list actions only so the command and its output ride the ToolUse/ToolResult
/// join, and `codex_finish` folds it into the final action — the block stream never has it.
/// A collector counting `ToolUse`s from the per-line stream would count it once per explored
/// command.
pub(crate) fn tool_is_call(name: &str) -> bool {
    name != EXPLORE_DETAIL
}

/// Whether this raw rollout line says the TURN is over (#194), Codex-format: the turn
/// lifecycle is explicit — `event_msg`/`task_complete` ends it, `task_started` opens
/// it, and any `response_item` is by definition inside a turn. Anchored on the payload
/// envelope like the liveness scan, so quoted transcripts in tool output can't fake it.
pub(crate) fn turn_ended(raw_line: &str) -> Option<bool> {
    const EVENT: &str = "\"payload\":{\"type\":\"";
    let rest = &raw_line[raw_line.find(EVENT)? + EVENT.len()..];
    let kind = &rest[..rest.find('"')?];
    match kind {
        "task_complete" | "turn_aborted" => Some(true),
        "task_started" => Some(false),
        _ if raw_line.contains("\"type\":\"response_item\"") => Some(false),
        _ => None,
    }
}

pub(crate) fn encode_agent_path(path: &str) -> String {
    let encoded = path
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{AGENT_PATH_KEY_PREFIX}{encoded}")
}

pub(crate) fn decode_agent_path(key: &str) -> Option<String> {
    let encoded = key.strip_prefix(AGENT_PATH_KEY_PREFIX)?;
    if encoded.len() % 2 != 0 {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&encoded[index..index + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
fn parse_codex(jsonl: &str) -> Vec<Block> {
    // In-memory batch entry on the shared engine (L1 `tokenize` → L2 `replay`). The
    // streaming path (the shared `SessionAccumulator`) also runs on the engine now, per line
    // via `decode_line` + `Replayer` (M9).
    replay(&tokenize(jsonl.lines()), &mut Vec::new(), &CODEX_SHAPING)
}

/// Codex's back-patch is simpler than Claude's — no `toolUseResult` metadata, and the
/// output is skipped for Edit/Write. Shim it into `Shaping::apply`'s `(&mut Block, &str,
/// &Value)` signature (the `Value` is always Null for Codex).
fn apply_output_shaping(block: &mut Block, text: &str, tur: &Value, _is_error: Option<bool>) {
    // Codex's status/exit/duration come from its own `custom_tool_call_output` records;
    // the seam's tri-state adds nothing here (and is `None` for this format anyway).
    //
    // #s21: an edit drops Codex's receipt ("Success. Updated the following files"), but a note
    // the adapter wrote ABOUT the edit — a rename, a patch Codex rejected — is the one output an
    // edit keeps, since nothing else on the card says it.
    if tur.get(EDIT_NOTE).is_some() {
        if let Block::ToolUse { output, .. } = block {
            *output = Some(text.to_string());
            return;
        }
    }
    apply_output(block, text.to_string());
}
fn codex_keep_orphan(text: &str) -> bool {
    // A child rollout id arrives as a Codex-only activity event. It is shaped as a
    // ToolResult so the shared Replayer can join it to the spawn call, but an event
    // mirrored into a child transcript has no matching call and must stay invisible.
    !text.starts_with(SUBAGENT_THREAD_RESULT_PREFIX)
}
fn codex_finish(blocks: Vec<Block>) -> Vec<Block> {
    fn flush(actions: &mut Vec<Block>, out: &mut Vec<Block>) {
        if actions.is_empty() {
            return;
        }
        out.push(Block::Thinking {
            text: String::new(),
            duration_secs: None,
            tools: std::mem::take(actions),
        });
    }

    fn canonical_activity(name: &str) -> Option<&'static str> {
        match name {
            EXPLORE_READ => Some("Read"),
            EXPLORE_SEARCH => Some("Grep"),
            EXPLORE_LIST => Some("LS"),
            _ => None,
        }
    }

    let mut out = Vec::with_capacity(blocks.len());
    let mut actions = Vec::new();
    for mut block in blocks {
        let name = match &block {
            Block::ToolUse { name, .. } => name.clone(),
            _ => String::new(),
        };
        if let Some(canonical) = canonical_activity(&name) {
            if let Block::ToolUse { name, .. } = &mut block {
                *name = canonical.to_string();
            }
            actions.push(block);
            continue;
        }
        if name == EXPLORE_DETAIL && !actions.is_empty() {
            let Block::ToolUse {
                target,
                output,
                execution,
                ..
            } = block
            else {
                unreachable!("detail name belongs to ToolUse")
            };
            let mut detail = format!("$ {target}");
            if let Some(output) = output.filter(|output| !output.is_empty()) {
                detail.push('\n');
                detail.push_str(&output);
            }
            if let Some(Block::ToolUse {
                output,
                execution: action_execution,
                ..
            }) = actions.last_mut()
            {
                *output = Some(detail);
                *action_execution = execution;
            }
            continue;
        }

        // A malformed/copy-trimmed stream could theoretically retain the detail without its
        // preceding actions. Degrade to the ordinary Bash representation instead of leaking an
        // adapter-private name into the canonical Session.
        flush(&mut actions, &mut out);
        if name == EXPLORE_DETAIL {
            if let Block::ToolUse { name, .. } = &mut block {
                *name = "Bash".to_string();
            }
        }
        out.push(block);
    }
    flush(&mut actions, &mut out);
    out
}

/// Codex's `build_tool`: collaboration spawns use the shared sub-agent block; every
/// other call follows the ordinary Codex tool shaping.
fn codex_build_tool(id: &str, raw_name: &str, input: &Value, cwd: &str) -> Block {
    if raw_name == "spawn_agent" {
        let field = |name| {
            input
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let description = field("task_name");
        return Block::SubAgent(SubAgent {
            agent_id: String::new(),
            tool_use_id: id.to_string(),
            agent_type: "agent".to_string(),
            // Codex has no workflow phases (#241).
            phase: None,
            description,
            prompt: field("message"),
            status: AgentStatus::Running,
            result: None,
            output_file: None,
            blocks: Vec::new(),
            subtree_cost: None,
        });
    }
    let (name, target, diffs) = call_details(raw_name, input, cwd);
    let execution = input
        .get("__execution")
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    Block::ToolUse {
        name,
        target,
        diffs,
        output: None,
        patch: None,
        read_lines: None,
        cwd: cwd.to_string(),
        execution,
        published: None,
        asked: None,
        delivered: Vec::new(),
        sent: None,
        sent_to: None,
        saved_output: None,
        background_output: None,
        saved_copy: None,
        resumes: None,
        own_file: None,
    }
}

/// Codex's L2 shaping: bare output back-patch, keep all orphans, and turn only the adapter's
/// structured `parsed_cmd` markers into canonical pure activity spans.
pub(crate) const CODEX_SHAPING: Shaping = Shaping {
    build_tool: codex_build_tool,
    join_result: apply_output_shaping,
    keep_orphan: codex_keep_orphan,
    finish_turns: codex_finish,
    // A Codex call carries the duration its rollout records (`execution.duration`).
    time_call: None,
    file_call: Some(file_call),
};

/// #s1139 (Hong's choices on #s1137 and #s1160): the file a Codex patch names, and whether it may
/// have created it. A patch that ADDS a file holds the whole of it, so the transcript shows all of
/// it, and it did where the adapter says so ([`FILE_ADDED`]). Codex does not record whether the
/// file it added replaced one already there, and Hong chose to count every one. A patch that
/// updates, moves or deletes a file names it without creating it. From 0.147 on each file of a
/// patch is a call of its own; before it, a patch is one call named by its first file, and only its
/// prose says it went through, so it creates nothing. Only a call that adds its file is given the
/// test: the fold holds one until its result comes, and an update has none.
fn file_call(name: &str, input: &Value, _cwd: &str) -> Option<(String, Option<CreatedBy>)> {
    if name != "apply_patch" {
        return None;
    }
    let patch = input
        .as_str()
        .or_else(|| input.get("patch").and_then(Value::as_str))?;
    let path = patch_target(patch).filter(|path| names_one_file(path))?;
    let adds = patch
        .lines()
        .any(|line| line.strip_prefix("*** Add File: ") == Some(path.as_str()));
    Some((path, adds.then_some(added_a_file as CreatedBy)))
}

/// [`file_call`]'s test: the adapter's own word, after the patch's result, that it added the file.
fn added_a_file(tur: &Value) -> bool {
    tur.get(FILE_ADDED).and_then(Value::as_bool) == Some(true)
}

/// **Layer 1 — Codex tokenize.** Map Codex's `response_item` line shapes to the canonical
/// message log (design §3.2). Pure line-shaping — no back-patch / grouping (that is the
/// shared `replay`). `replay(tokenize(x), &CODEX_SHAPING)` is asserted bit-identical to
/// `parse_lines(x)`.
#[cfg(test)]
fn tokenize<S: AsRef<str>>(lines: impl Iterator<Item = S>) -> Vec<Message> {
    let mut msgs: Vec<Message> = Vec::new();
    let mut cwd = String::new();
    for line in lines {
        decode_line(line.as_ref(), &mut cwd, &mut msgs);
    }
    msgs
}

/// Observe rejected native packages without retaining their conversation content.
fn note_reply_drift(value: &Value, version: Option<&str>, session: Option<&str>) {
    if value.get("type").and_then(Value::as_str) != Some("response_item")
        || value.pointer("/payload/type").and_then(Value::as_str) != Some("message")
        || value.pointer("/payload/role").and_then(Value::as_str) != Some("user")
    {
        return;
    }
    let parts: Vec<&str> = value
        .pointer("/payload/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("input_text"))
        .filter_map(|item| item.get("text").and_then(Value::as_str))
        .collect();
    if super::reply::rejected(&parts) {
        note_unknown(
            "codex",
            UnknownAt::TextEnvelope,
            "response_annotations",
            version.or_else(|| value.get("version").and_then(Value::as_str)),
            session.or_else(|| value.get("sessionId").and_then(Value::as_str)),
        );
    }
}

/// **Layer 1 — Codex decode, per line** (the streaming unit). One raw `response_item` line →
/// 0+ canonical messages appended to `msgs`; `cwd` is threaded across lines (set from
/// `session_meta`). `tokenize` is this over every line; the streaming driver (M9) calls it
/// one line at a time so no whole-file `Vec<Message>` is built.
pub(crate) fn decode_line(line: &str, cwd: &mut String, msgs: &mut Vec<Message>) {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    note_reply_drift(&value, None, None);
    decode_value(value, cwd, msgs);
}

/// Shared native-value decoder; the preprocessor supplies header provenance separately.
fn decode_value(value: Value, cwd: &mut String, msgs: &mut Vec<Message>) {
    let ts = value
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(epoch_secs);
    // Codex writes event_msg mirrors immediately before their canonical response_item
    // records, often at the exact same timestamp. Only canonical timeline records may
    // advance the replay clock; otherwise every reasoning duration is measured from its
    // duplicate agent_reasoning event and rounds down to 0s.
    if is_timeline_event(&value) {
        msgs.push(Message::LineStart(ts));
    }
    match value.get("type").and_then(Value::as_str) {
        Some("session_meta") => {
            // Running-current (#173): a later `session_meta` (a spawned thread) moves the
            // anchor forward; an absent/empty payload cwd keeps the previous value.
            if let Some(c) = value.pointer("/payload/cwd").and_then(Value::as_str) {
                if !c.is_empty() {
                    *cwd = c.to_string();
                }
            }
        }
        Some("response_item") => {
            let Some(payload) = value.get("payload") else {
                return;
            };
            match payload.get("type").and_then(Value::as_str) {
                Some("message") => {
                    let role = payload.get("role").and_then(Value::as_str).unwrap_or("");
                    if matches!(role, "user" | "assistant") {
                        let mut pending_image: Option<(String, String)> = None;
                        let mut declared_files: Vec<(String, String)> = Vec::new();
                        let fallback = (role == "user")
                            .then(|| {
                                payload
                                    .get("content")
                                    .and_then(Value::as_array)
                                    .and_then(|items| super::reply::message_fallback(items))
                            })
                            .flatten();
                        if let Some(text) = &fallback {
                            msgs.push(Message::UserText { text: text.clone() });
                        }
                        for item in payload
                            .get("content")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                        {
                            match item.get("type").and_then(Value::as_str) {
                                Some("input_text") if role == "user" => {
                                    // File declarations remain metadata even when presentation keeps raw text.
                                    if let Some((_, files)) = item
                                        .get("text")
                                        .and_then(Value::as_str)
                                        .and_then(desktop_prompt)
                                    {
                                        declared_files.extend(files);
                                    }
                                    if fallback.is_some() {
                                        if let Some(image) = item
                                            .get("text")
                                            .and_then(Value::as_str)
                                            .and_then(desktop_image_marker)
                                        {
                                            pending_image = Some(image);
                                        }
                                        continue;
                                    }
                                    if let Some(text) =
                                        item.get("text").and_then(Value::as_str).filter(|text| {
                                            !text.trim().is_empty()
                                                && (!is_host_context(text)
                                                    || super::reply::candidate(text))
                                        })
                                    {
                                        if let Some(context) = super::reply::parse(text) {
                                            declared_files.extend(reply_desktop_files(&context));
                                            msgs.push(Message::UserReply {
                                                text: text.to_string(),
                                                context,
                                            });
                                        } else if super::reply::candidate(text) {
                                            msgs.push(Message::UserText {
                                                text: text.to_string(),
                                            });
                                        } else if let Some((request, _)) = desktop_prompt(text) {
                                            msgs.push(Message::UserText {
                                                text: request.to_string(),
                                            });
                                        } else if let Some(image) = desktop_image_marker(text) {
                                            pending_image = Some(image);
                                        } else if text.trim() != "</image>" {
                                            msgs.push(Message::UserText {
                                                text: text.to_string(),
                                            });
                                        }
                                    }
                                }
                                Some("output_text") if role == "assistant" => {
                                    if let Some(text) = item
                                        .get("text")
                                        .and_then(Value::as_str)
                                        .filter(|text| !text.trim().is_empty())
                                    {
                                        if let Some(phase) = assistant_phase(payload) {
                                            msgs.push(Message::AssistantMessage {
                                                text: text.to_string(),
                                                phase,
                                                inferred: false,
                                            });
                                        } else {
                                            msgs.push(Message::AssistantText(text.to_string()));
                                        }
                                    }
                                }
                                Some("input_image") if role == "user" => {
                                    if let Some(mut attachment) = input_image_attachment(item) {
                                        if let Some((name, path)) = pending_image.take() {
                                            declared_files
                                                .retain(|(_, declared)| declared != &path);
                                            attachment.name = name;
                                            attachment.path = Some(path);
                                        }
                                        msgs.push(Message::Attachment(attachment));
                                    }
                                }
                                _ => {}
                            }
                        }
                        if role == "user" {
                            for (name, path) in declared_files {
                                msgs.push(Message::Attachment(Attachment {
                                    given: false,
                                    lines: None,
                                    kind: AttachmentKind::Ref,
                                    name,
                                    path: Some(path),
                                    content: AttachmentContent::None,
                                }));
                            }
                        }
                    }
                }
                Some("reasoning") => {
                    let text = payload
                        .get("summary")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|item| {
                            item.get("type").and_then(Value::as_str) == Some("summary_text")
                        })
                        .filter_map(|item| item.get("text").and_then(Value::as_str))
                        .filter(|text| !text.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        msgs.push(Message::Thinking { text, ts });
                    }
                }
                Some("function_call" | "custom_tool_call") => {
                    let raw_name = payload
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    // Raw fields only — the block is shaped in L2 via `codex_build_tool`.
                    let call_id = payload.get("call_id").and_then(Value::as_str).unwrap_or("");
                    let input = call_input(payload);
                    msgs.push(Message::ToolUse {
                        id: call_id.to_string(),
                        name: raw_name.to_string(),
                        input: input.clone(),
                        cwd: cwd.to_string(),
                    });
                    if let Some(op) = codex_task_op(raw_name, &input) {
                        msgs.push(Message::TaskOp(op));
                    }
                    // A `taskq create` in a shell command: the draft, awaiting the id its
                    // output will announce. The command carries the description whole; the
                    // record cuts it at 8192 characters (taskq rev 5; none before).
                    if let Some(cmd) = codex_shell_script(raw_name, &input) {
                        for op in taskq_create_ops(call_id, &cmd) {
                            msgs.push(Message::TaskOp(op));
                        }
                    }
                }
                Some("function_call_output" | "custom_tool_call_output") => {
                    let call_id = payload.get("call_id").and_then(Value::as_str).unwrap_or("");
                    let output = output_text(payload.get("output").unwrap_or(&Value::Null));
                    // `taskq` records ride a shell result's stdout (see `seam::taskq_ops`).
                    for op in taskq_ops(call_id, &output) {
                        msgs.push(Message::TaskOp(op));
                    }
                    msgs.push(Message::ToolResult {
                        tool_use_id: call_id.to_string(),
                        text: output,
                        tur: Value::Null,
                        // No structural failure signal exists in observed rollouts (#23):
                        // no is_error/success/exit_code anywhere in a year of stores, and
                        // prose like "Script failed" is content, not a signal. Honest
                        // unknown, for every codex result shape below too.
                        is_error: None,
                    });
                }
                Some("tool_search_call") => {
                    let id = specialized_call_id(payload);
                    let input = payload.get("arguments").cloned().unwrap_or(Value::Null);
                    msgs.push(Message::ToolUse {
                        id,
                        name: "ToolSearch".to_string(),
                        input,
                        cwd: cwd.to_string(),
                    });
                }
                Some("tool_search_output") => msgs.push(Message::ToolResult {
                    tool_use_id: specialized_call_id(payload),
                    text: display_value(payload.get("tools").unwrap_or(&Value::Null)),
                    tur: Value::Null,
                    is_error: None,
                }),
                Some("web_search_call") => {
                    let action = payload.get("action").cloned().unwrap_or(Value::Null);
                    msgs.push(Message::ToolUse {
                        id: specialized_call_id(payload),
                        name: "WebSearch".to_string(),
                        input: action,
                        cwd: cwd.to_string(),
                    });
                }
                Some("image_generation_call") => {
                    let input = serde_json::json!({
                        "description": payload
                            .get("revised_prompt")
                            .and_then(Value::as_str)
                            .unwrap_or("generate image")
                    });
                    let id = specialized_call_id(payload);
                    msgs.push(Message::ToolUse {
                        id: id.clone(),
                        name: "ImageGeneration".to_string(),
                        input,
                        cwd: cwd.to_string(),
                    });
                    if let Some(result) = payload
                        .get("result")
                        .and_then(Value::as_str)
                        .filter(|result| !result.trim().is_empty())
                    {
                        if let Some((mime, _)) = encoded_image(result) {
                            msgs.push(Message::Attachment(deferred_image(mime)));
                        } else {
                            msgs.push(Message::ToolResult {
                                tool_use_id: id,
                                text: result.to_string(),
                                tur: Value::Null,
                                is_error: None,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        Some("event_msg") => {
            let Some(payload) = value.get("payload") else {
                return;
            };
            match payload.get("type").and_then(Value::as_str) {
                Some("turn_aborted") => msgs.push(Message::SystemNote {
                    text: match payload.get("reason").and_then(Value::as_str) {
                        Some("interrupted") | None => "Turn interrupted.".to_string(),
                        Some(reason) => format!("Turn aborted: {reason}"),
                    },
                    kind: NoteKind::Plain,
                }),
                Some("task_complete") => {
                    if let Some(error) = payload.get("error").and_then(codex_error_text) {
                        msgs.push(Message::SystemNote {
                            text: format!("Turn failed: {error}"),
                            // The turn DIED (#249) — the same meaning Claude's api_error
                            // carries, so Codex gets the same state verdict for free.
                            kind: NoteKind::Failure,
                        });
                    }
                }
                Some("sub_agent_activity") => {
                    let call_id = payload
                        .get("event_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let thread_id = payload
                        .get("agent_thread_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    match payload.get("kind").and_then(Value::as_str) {
                        Some("started") if !call_id.is_empty() && !thread_id.is_empty() => {
                            msgs.push(Message::ToolResult {
                                tool_use_id: call_id.to_string(),
                                text: format!("{SUBAGENT_THREAD_RESULT_PREFIX}{thread_id}"),
                                tur: Value::Null,
                                is_error: None,
                            });
                        }
                        Some("interrupted") if !thread_id.is_empty() => {
                            msgs.push(Message::Completion {
                                tool_use_id: call_id.to_string(),
                                task_id: thread_id.to_string(),
                                status: Some(AgentStatus::Stopped),
                                description: payload
                                    .get("agent_path")
                                    .and_then(Value::as_str)
                                    .unwrap_or("agent")
                                    .to_string(),
                                result: None,
                            });
                        }
                        // `interacted` is activity, not a lifecycle transition. Keeping the spawn
                        // running is the accurate representation for a reusable Codex agent.
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Some("compacted") => {
            msgs.push(Message::CompactBoundary {
                trigger: CompactTrigger::Auto,
                pre_tokens: 0,
                post_tokens: 0,
            });
            if let Some(text) = value
                .pointer("/payload/message")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
            {
                msgs.push(Message::CompactSummary {
                    text: text.to_string(),
                });
            }
        }
        _ => {}
    }
}

fn codex_error_text(error: &Value) -> Option<String> {
    match error {
        Value::String(text) => (!text.trim().is_empty()).then(|| text.to_string()),
        Value::Object(_) => error
            .get("message")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string),
        _ => None,
    }
}

fn specialized_call_id(payload: &Value) -> String {
    payload
        .get("call_id")
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn codex_task_op(raw_name: &str, input: &Value) -> Option<TaskOp> {
    match raw_name {
        "update_plan" => Some(TaskOp::Snapshot {
            todos: input
                .get("plan")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let text = item.get("step").and_then(Value::as_str)?.trim();
                    (!text.is_empty()).then(|| Todo {
                        text: text.to_string(),
                        status: item
                            .get("status")
                            .and_then(Value::as_str)
                            .unwrap_or("pending")
                            .to_string(),
                        active_form: String::new(),
                    })
                })
                .collect(),
            // A Codex result says nothing of failure, so nothing here can be retracted (#s69).
            tool_use_id: None,
        }),
        "create_goal" => input
            .get("objective")
            .and_then(Value::as_str)
            .filter(|objective| !objective.trim().is_empty())
            .map(|objective| TaskOp::Snapshot {
                todos: vec![Todo {
                    text: objective.trim().to_string(),
                    status: "in_progress".to_string(),
                    active_form: String::new(),
                }],
                tool_use_id: None,
            }),
        "update_goal" => Some(TaskOp::Update {
            task_id: "0".to_string(),
            status: input.get("status").and_then(Value::as_str).map(|status| {
                match status {
                    "complete" | "blocked" => "completed",
                    _ => "pending",
                }
                .to_string()
            }),
            subject: None,
            description: input
                .get("status")
                .and_then(Value::as_str)
                .filter(|status| *status == "blocked")
                .map(|_| "blocked".to_string()),
            active_form: None,
            add_blocks: Vec::new(),
            add_blocked_by: Vec::new(),
        }),
        _ => None,
    }
}

/// Codex's live plan cell contains more than the final task sidecar: it shows the optional
/// explanation and every status transition at the point it happened. Keep that timeline body
/// on the canonical TodoWrite block while `TaskOp::Snapshot` continues to drive session tasks.
fn codex_plan_update_text(input: &Value) -> String {
    let mut lines = vec!["Updated Plan".to_string()];
    if let Some(explanation) = input
        .get("explanation")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
    {
        lines.push(explanation.trim().to_string());
    }
    for item in input
        .get("plan")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(step) = item
            .get("step")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|step| !step.is_empty())
        else {
            continue;
        };
        let status = match item.get("status").and_then(Value::as_str) {
            Some("completed") => "Completed",
            Some("in_progress") => "InProgress",
            Some("pending") | None => "Pending",
            Some(other) => other,
        };
        lines.push(format!("{status}: {step}"));
    }
    lines.join("\n")
}

fn input_image_attachment(item: &Value) -> Option<Attachment> {
    let url = item.get("image_url").and_then(Value::as_str)?;
    if let Some((mime, _)) = data_image(url) {
        // #193: the kept prefix carries the whole `data:<mime>;base64,` header, so an
        // elided payload classifies exactly as a raw one; the marker becomes the hint.
        // The hint's frame reconstructs the LOADED content (`Base64.b64` is payload-only),
        // so the header is stripped here — it is always inside the kept 64 bytes. A prefix
        // that unexpectedly fails to strip yields no hint, and the walk handles it.
        let header = format!("data:{mime};base64,");
        let span = parse_marker(url).and_then(|m| {
            let payload_prefix = m.prefix.strip_prefix(&header)?;
            Some(SpanHint {
                off: m.off,
                len: m.len,
                prefix: payload_prefix.to_string(),
                postfix: m.postfix,
                mime: Some(mime.to_string()),
            })
        });
        let mut a = deferred_image(mime);
        a.content = AttachmentContent::Deferred {
            at: 0,
            index: 0,
            span,
        };
        return Some(a);
    }
    (!url.trim().is_empty()).then(|| Attachment {
        given: false,
        lines: None,
        kind: AttachmentKind::Image,
        name: "remote-image".to_string(),
        path: None,
        content: AttachmentContent::None,
    })
}

/// Codex Desktop wraps a human prompt that has local files in a presentation envelope. The
/// envelope is host transport, not authored prompt text; the following `input_image` items carry
/// the real attachments. Keep this deliberately strict so a user-authored heading is untouched.
pub(crate) fn desktop_prompt(text: &str) -> Option<(&str, Vec<(String, String)>)> {
    let text = text.trim();
    let rest = text.strip_prefix("# Files mentioned by the user:")?;
    let (files, request) = rest.split_once("\n## My request:\n")?;
    let request = request.trim();
    if request.is_empty() {
        return None;
    }
    let files = files
        .lines()
        .filter_map(|line| {
            let (name, path) = line.trim().strip_prefix("## ")?.split_once(": ")?;
            let (name, path) = (name.trim(), path.trim());
            (!name.is_empty() && !path.is_empty()).then(|| (name.to_string(), path.to_string()))
        })
        .collect();
    Some((request, files))
}

/// Only the recognized envelope's trailing context can declare files, never its selections.
fn reply_desktop_files(context: &ReplyContext) -> Vec<(String, String)> {
    let tail = match &context.request {
        Some(request) => format!("{}\n## My request:\n{request}", context.context),
        None => context.context.clone(),
    };
    desktop_prompt(&tail)
        .map(|(_, files)| files)
        .unwrap_or_default()
}

/// The Desktop host places this metadata item immediately before the corresponding
/// `input_image`. It is not a second user turn. Carry its safe display name/path onto the
/// canonical attachment; the served renderer will still sign the path before exposing actions.
pub(crate) fn desktop_image_marker(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let rest = text.strip_prefix("<image name=[")?;
    let (_, path) = rest.split_once("] path=\"")?;
    let path = path.strip_suffix("\">")?.trim();
    if path.is_empty() {
        return None;
    }
    let name = Path::new(path)
        .file_name()
        .and_then(|part| part.to_str())
        .filter(|part| !part.is_empty())
        .unwrap_or("image")
        .to_string();
    Some((name, path.to_string()))
}

fn deferred_image(mime: &str) -> Attachment {
    let ext = match mime {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    };
    Attachment {
        given: false,
        lines: None,
        kind: AttachmentKind::Image,
        name: format!("image.{ext}"),
        path: None,
        content: AttachmentContent::Deferred {
            at: 0,
            index: 0,
            span: None,
        },
    }
}

fn data_image(url: &str) -> Option<(&str, &str)> {
    let (meta, b64) = url.strip_prefix("data:")?.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?;
    (mime.starts_with("image/") && !b64.is_empty()).then_some((mime, b64))
}

fn encoded_image(value: &str) -> Option<(&'static str, &str)> {
    if let Some((mime, b64)) = data_image(value) {
        let mime = match mime {
            "image/png" => "image/png",
            "image/jpeg" => "image/jpeg",
            "image/gif" => "image/gif",
            "image/webp" => "image/webp",
            _ => return None,
        };
        return Some((mime, b64));
    }
    let mime = if value.starts_with("iVBOR") {
        "image/png"
    } else if value.starts_with("/9j/") {
        "image/jpeg"
    } else if value.starts_with("R0lGOD") {
        "image/gif"
    } else if value.starts_with("UklGR") {
        "image/webp"
    } else {
        return None;
    };
    Some((mime, value))
}

pub(crate) fn nth_loaded_attachment(line: &str, index: usize) -> Option<LoadedAttachment> {
    let value = serde_json::from_str::<Value>(line).ok()?;
    let payload = value.get("payload")?;
    let (mime, b64) = match payload.get("type").and_then(Value::as_str) {
        Some("message") => payload
            .get("content")?
            .as_array()?
            .iter()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("input_image"))
            .filter_map(|item| item.get("image_url").and_then(Value::as_str))
            .filter_map(data_image)
            .nth(index)?,
        Some("image_generation_call") if index == 0 => {
            encoded_image(payload.get("result")?.as_str()?)?
        }
        _ => return None,
    };
    Some(LoadedAttachment::Base64 {
        mime: mime.to_string(),
        b64: b64.to_string(),
    })
}

fn is_timeline_event(value: &Value) -> bool {
    match value.get("type").and_then(Value::as_str) {
        Some("session_meta" | "response_item" | "compacted") => true,
        Some("event_msg") => match value.pointer("/payload/type").and_then(Value::as_str) {
            Some("turn_aborted") => true,
            Some("task_complete") => value.pointer("/payload/error").is_some(),
            _ => false,
        },
        _ => false,
    }
}

pub(crate) fn enrich_tree(path: &Path, blocks: &mut [Block]) {
    let mut seen = HashSet::new();
    seen.insert(normalized_path(path));
    let Some(relationships) = crate::agents::codex::discover::CodexRelationshipIndex::load(path)
    else {
        return;
    };
    enrich_descendants(path, blocks, &relationships, &mut seen);
}

fn enrich_descendants(
    root: &Path,
    blocks: &mut [Block],
    relationships: &crate::agents::codex::discover::CodexRelationshipIndex,
    seen: &mut HashSet<PathBuf>,
) {
    for block in blocks {
        let Block::SubAgent(agent) = block else {
            continue;
        };
        let Some(child_path) = relationships.subagent_source(root, &agent.agent_id) else {
            continue;
        };
        if !seen.insert(normalized_path(&child_path)) {
            continue;
        }
        let Ok((mut child_blocks, _, metrics)) =
            parse_path_timed_for(&crate::adapters::CodexAdapter, &child_path)
        else {
            continue;
        };
        enrich_descendants(&child_path, &mut child_blocks, relationships, seen);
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

/// **Frozen golden reference** (M9): production parses Codex through the streaming engine;
/// this pre-engine parser is retained only to pin the shared `replay` bit-identical in
/// `codex_replay_matches_parse_lines`.
#[cfg(test)]
fn parse_lines<S: AsRef<str>>(
    lines: impl Iterator<Item = S>,
    user_times: &mut Vec<Option<EpochSeconds>>,
) -> Vec<Block> {
    let mut out = Vec::new();
    // Stamp the previous canonical event's user turns on the next canonical event
    // so an ignored event_msg mirror cannot move the replay timeline.
    let mut pending_ts: Option<EpochSeconds> = None;
    let mut stamped = 0usize;
    let mut slots: HashMap<String, BlockIndex> = HashMap::new();
    let mut cwd = String::new();
    // The previous canonical event's ts: a thinking's duration is `its ts − this`
    // (mirrors the engine's `prev_ts` after `decode_line` filters LineStart events).
    let mut prev_ts = None;
    let mut source_version = None::<String>;
    let mut source_session = None::<String>;

    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line.as_ref()) else {
            continue;
        };
        note_reply_drift(&value, source_version.as_deref(), source_session.as_deref());
        let timestamp = value
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(epoch_secs);
        if is_timeline_event(&value) {
            stamp_user_turns(&out, &mut stamped, pending_ts, user_times);
            if pending_ts.is_some() {
                prev_ts = pending_ts;
            }
            pending_ts = timestamp;
        }
        match value.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                source_version = value
                    .pointer("/payload/cli_version")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                source_session = value
                    .pointer("/payload/id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                // Running-current (#173) — see `decode_line`; the golden reference mirrors it.
                if let Some(c) = value.pointer("/payload/cwd").and_then(Value::as_str) {
                    if !c.is_empty() {
                        cwd = c.to_string();
                    }
                }
            }
            Some("response_item") => {
                let Some(payload) = value.get("payload") else {
                    continue;
                };
                match payload.get("type").and_then(Value::as_str) {
                    Some("message") => {
                        push_message(payload, &mut out);
                    }
                    Some("reasoning") => {
                        let text = payload
                            .get("summary")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter(|item| {
                                item.get("type").and_then(Value::as_str) == Some("summary_text")
                            })
                            .filter_map(|item| item.get("text").and_then(Value::as_str))
                            .filter(|text| !text.trim().is_empty())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !text.is_empty() {
                            let duration_secs = match (timestamp, prev_ts) {
                                (Some(end), Some(start)) if end >= start => {
                                    Some((end - start) as u64)
                                }
                                _ => None,
                            };
                            out.push(Block::Thinking {
                                text,
                                duration_secs,
                                tools: Vec::new(),
                            });
                        }
                    }
                    Some("function_call" | "custom_tool_call") => {
                        let raw_name = payload
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        let input = call_input(payload);
                        let (name, target, diffs) = call_details(raw_name, &input, &cwd);
                        let call_id = payload.get("call_id").and_then(Value::as_str).unwrap_or("");
                        out.push(Block::ToolUse {
                            name,
                            target,
                            diffs,
                            output: None,
                            patch: None,
                            read_lines: None,
                            cwd: cwd.clone(),
                            execution: None,
                            published: None,
                            asked: None,
                            delivered: Vec::new(),
                            sent: None,
                            sent_to: None,
                            saved_output: None,
                            background_output: None,
                            saved_copy: None,
                            resumes: None,
                            own_file: None,
                        });
                        let index = out.len() - 1;
                        if !call_id.is_empty() {
                            slots.insert(call_id.to_string(), index);
                        }
                    }
                    Some("function_call_output" | "custom_tool_call_output") => {
                        let call_id = payload.get("call_id").and_then(Value::as_str).unwrap_or("");
                        let output = output_text(payload.get("output").unwrap_or(&Value::Null));
                        if let Some(index) = slots.get(call_id).copied() {
                            apply_output(&mut out[index], output);
                        } else if !output.trim().is_empty() {
                            out.push(Block::ToolResult(output));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    stamp_user_turns(&out, &mut stamped, pending_ts, user_times);
    out
}

#[cfg(test)]
fn push_message(payload: &Value, out: &mut Vec<Block>) {
    let role = payload.get("role").and_then(Value::as_str).unwrap_or("");
    if !matches!(role, "user" | "assistant") {
        return;
    }
    let mut pending_image: Option<(String, String)> = None;
    let mut declared_files: Vec<(String, String)> = Vec::new();
    let fallback = (role == "user")
        .then(|| {
            payload
                .get("content")
                .and_then(Value::as_array)
                .and_then(|items| super::reply::message_fallback(items))
        })
        .flatten();
    if let Some(text) = &fallback {
        out.push(Block::UserText(text.clone()));
    }
    for item in payload
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match item.get("type").and_then(Value::as_str) {
            Some("input_text") if role == "user" => {
                if let Some((_, files)) = item
                    .get("text")
                    .and_then(Value::as_str)
                    .and_then(desktop_prompt)
                {
                    declared_files.extend(files);
                }
                if fallback.is_some() {
                    if let Some(image) = item
                        .get("text")
                        .and_then(Value::as_str)
                        .and_then(desktop_image_marker)
                    {
                        pending_image = Some(image);
                    }
                    continue;
                }
                let Some(text) = item.get("text").and_then(Value::as_str).filter(|text| {
                    !text.trim().is_empty()
                        && (!is_host_context(text) || super::reply::candidate(text))
                }) else {
                    continue;
                };
                if let Some(context) = super::reply::parse(text) {
                    declared_files.extend(reply_desktop_files(&context));
                    out.push(Block::UserReply {
                        text: text.to_string(),
                        context,
                    });
                } else if super::reply::candidate(text) {
                    out.push(Block::UserText(text.to_string()));
                } else if let Some((request, _)) = desktop_prompt(text) {
                    out.push(Block::UserText(request.to_string()));
                } else if let Some(image) = desktop_image_marker(text) {
                    pending_image = Some(image);
                } else if text.trim() != "</image>" {
                    out.push(Block::UserText(text.to_string()));
                }
            }
            Some("input_image") if role == "user" => {
                if let Some(mut attachment) = input_image_attachment(item) {
                    if let Some((name, path)) = pending_image.take() {
                        declared_files.retain(|(_, declared)| declared != &path);
                        attachment.name = name;
                        attachment.path = Some(path);
                    }
                    out.push(Block::Attachment(attachment));
                }
            }
            Some("output_text") if role == "assistant" => {
                let Some(text) = item
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
                else {
                    continue;
                };
                if let Some(phase) = assistant_phase(payload) {
                    out.push(Block::AssistantMessage {
                        text: text.to_string(),
                        phase,
                        inferred: false,
                    });
                } else {
                    out.push(Block::AssistantText(text.to_string()));
                }
            }
            _ => {}
        }
    }
    if role == "user" {
        out.extend(declared_files.into_iter().map(|(name, path)| {
            Block::Attachment(Attachment {
                given: false,
                lines: None,
                kind: AttachmentKind::Ref,
                name,
                path: Some(path),
                content: AttachmentContent::None,
            })
        }));
    }
}

fn assistant_phase(payload: &Value) -> Option<AssistantPhase> {
    match payload.get("phase").and_then(Value::as_str) {
        Some("commentary") => Some(AssistantPhase::Commentary),
        Some("final" | "final_answer") => Some(AssistantPhase::Final),
        _ => None,
    }
}

pub(crate) fn is_host_context(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("<environment_context>")
        || text.starts_with("<permissions instructions>")
        || text.starts_with("<recommended_plugins>")
        || text.starts_with("# AGENTS.md instructions")
}

fn call_input(payload: &Value) -> Value {
    if payload.get("type").and_then(Value::as_str) == Some("function_call") {
        return payload
            .get("arguments")
            .and_then(Value::as_str)
            .and_then(|arguments| serde_json::from_str(arguments).ok())
            .unwrap_or_else(|| payload.get("arguments").cloned().unwrap_or(Value::Null));
    }
    payload.get("input").cloned().unwrap_or(Value::Null)
}

fn normalize_tool_name(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "exec" | "exec_command" | "shell" | "shell_command" | "bash" => "Bash".into(),
        "apply_patch" | "edit" | "multi_edit" | "multiedit" => "Edit".into(),
        "write" | "write_file" => "Write".into(),
        "read" | "read_file" | "view_image" => "Read".into(),
        "grep" | "search" | "search_query" => "Grep".into(),
        "glob" | "list_files" => "Glob".into(),
        // Codex's whole-plan snapshot is the same semantic operation as Claude's
        // TodoWrite. The task sidecar already shares that vocabulary via TaskOp.
        "update_plan" => "TodoWrite".into(),
        _ => name.to_string(),
    }
}

fn call_details(
    raw_name: &str,
    input: &Value,
    cwd: &str,
) -> (String, String, Vec<(String, String)>) {
    let name = normalize_tool_name(raw_name);
    let raw_patch = match input {
        Value::String(text) => Some(text.as_str()),
        Value::Object(map) => map.get("patch").and_then(Value::as_str),
        _ => None,
    };
    let mut target = raw_patch
        .and_then(patch_target)
        .map(|path| relativize(&path, cwd))
        .unwrap_or_else(|| input_target(input, cwd));
    if target.is_empty() && raw_name.eq_ignore_ascii_case("request_user_input") {
        target = input
            .get("questions")
            .and_then(Value::as_array)
            .and_then(|questions| questions.first())
            .and_then(|question| question.get("question"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
    }
    if target.is_empty() {
        if let Value::String(text) = input {
            target = text.replace('\n', " ");
        }
    }
    let diffs = if name == "Edit" {
        if let Some(patch) = raw_patch {
            patch_diffs(patch)
        } else {
            vec![(
                string_field(input, &["old_string", "old"]),
                string_field(input, &["new_string", "new"]),
            )]
        }
    } else if name == "Write" {
        vec![(String::new(), string_field(input, &["content", "text"]))]
    } else {
        Vec::new()
    };
    (name, target, diffs)
}

fn input_target(input: &Value, cwd: &str) -> String {
    for key in ["file_path", "path"] {
        if let Some(value) = input.get(key).and_then(Value::as_str) {
            return relativize(value, cwd);
        }
    }
    // Shell commands keep their physical lines. Every presenter already knows how to lay
    // out canonical multi-line Bash targets; flattening here was why a Codex compound lost
    // the same `│` command rows that Claude's Bash vocabulary preserves.
    for key in ["cmd", "command"] {
        if let Some(value) = input.get(key) {
            return value
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| display_value(value));
        }
    }
    for key in ["query", "pattern", "description"] {
        if let Some(value) = input.get(key) {
            return display_value(value);
        }
    }
    String::new()
}

fn display_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.replace('\n', " "),
        Value::Array(items) => items
            .iter()
            .map(display_value)
            .collect::<Vec<_>>()
            .join(" "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn string_field(input: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .unwrap_or("")
        .to_string()
}

/// Each line of `text` behind `mark` — the body of an added (`+`) or deleted (`-`) file in the
/// patch grammar, from the `content` a `FileChange` carries in place of a diff.
fn prefixed_lines(text: &str, mark: char) -> String {
    text.lines().map(|line| format!("{mark}{line}\n")).collect()
}

/// The patches an `apply_patch` wrapper's JavaScript carries: every double-quoted string
/// literal holding a `*** Begin Patch` (`const patch = "*** Begin Patch\n…";` is the shape of
/// all 147 on the owner's machine), decoded as JSON, which a JS double-quoted literal is but
/// for `\'`.
fn patch_literals(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = code[from..].find("\"*** Begin Patch").map(|i| from + i) {
        let bytes = code.as_bytes();
        let mut end = None;
        let mut escaped = false;
        for (offset, &byte) in bytes[at + 1..].iter().enumerate() {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                end = Some(at + 1 + offset);
                break;
            }
        }
        let Some(end) = end else { break };
        let literal = code[at..=end].replace("\\'", "'");
        if let Ok(patch) = serde_json::from_str::<String>(&literal) {
            out.push(patch);
        }
        from = end + 1;
    }
    out
}

/// One patch per FILE: the grammar lets one `apply_patch` touch several, and an edit card
/// names one file.
fn patch_files(patch: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in patch.lines() {
        let header = ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
            .iter()
            .any(|prefix| line.starts_with(prefix));
        if header {
            out.push(String::new());
        } else if out.is_empty()
            || line.starts_with("*** Begin Patch")
            || line.starts_with("*** End Patch")
        {
            continue;
        }
        if let Some(file) = out.last_mut() {
            file.push_str(line);
            file.push('\n');
        }
    }
    out
}

/// Why a wrapper's run failed, when it did: the `Script error:` Codex prints (an `apply_patch`
/// it rejected says `apply_patch verification failed: …`), or the whole output when a failed
/// run printed none. `None` for a run that did not fail — including one still running, whose
/// `FileChange` may yet arrive through a `wait`.
fn rejected_patch_reason(payload: &Value) -> Option<String> {
    let text = output_text(payload.get("output").unwrap_or(&Value::Null));
    if !text.starts_with("Script failed") && !text.contains("Script error:") {
        return None;
    }
    let reason = text
        .split_once("Script error:")
        .map_or(text.as_str(), |(_, after)| after)
        .trim();
    Some(reason.to_string())
}

/// A patch Codex rejected, as the failed edits it attempted — one per file — each carrying the
/// reason as its note. It changed nothing, and says so: the head is `failed`.
fn rejected_patch_messages(
    call_id: &str,
    ts: Option<f64>,
    patches: &[String],
    reason: &str,
    cwd: &str,
) -> Vec<Message> {
    let failed = ToolExecution {
        status: Some(ToolStatus::Failed),
        exit_code: None,
        duration: None,
        outside_sandbox: false,
        hidden_failure: None,
        stop_timing_unknown: false,
        wait: None,
    };
    let mut messages = vec![Message::LineStart(ts)];
    for (index, patch) in patches.iter().flat_map(|p| patch_files(p)).enumerate() {
        let id = format!("{call_id}:{index}");
        messages.push(Message::ToolUse {
            id: id.clone(),
            name: "apply_patch".to_string(),
            input: serde_json::json!({ "patch": patch, "__execution": failed }),
            cwd: cwd.to_string(),
        });
        messages.push(Message::ToolResult {
            tool_use_id: id,
            text: reason.to_string(),
            tur: serde_json::json!({ EDIT_NOTE: true }),
            is_error: Some(true),
        });
    }
    messages
}

fn patch_target(patch: &str) -> Option<String> {
    patch.lines().find_map(|line| {
        ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix).map(str::to_string))
    })
}

fn patch_diffs(patch: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut old = Vec::new();
    let mut new = Vec::new();
    let flush = |out: &mut Vec<(String, String)>, old: &mut Vec<String>, new: &mut Vec<String>| {
        if !old.is_empty() || !new.is_empty() {
            out.push((old.join("\n"), new.join("\n")));
            old.clear();
            new.clear();
        }
    };
    for line in patch.lines() {
        if line.starts_with("@@") || line.starts_with("*** ") {
            flush(&mut out, &mut old, &mut new);
        } else if let Some(line) = line.strip_prefix('-') {
            old.push(line.to_string());
        } else if let Some(line) = line.strip_prefix('+') {
            new.push(line.to_string());
        } else if let Some(line) = line.strip_prefix(' ') {
            old.push(line.to_string());
            new.push(line.to_string());
        }
    }
    flush(&mut out, &mut old, &mut new);
    out
}

fn output_text(value: &Value) -> String {
    match value {
        Value::String(text) => {
            if let Ok(nested) = serde_json::from_str::<Value>(text) {
                for pointer in ["/output", "/text", "/content/0/text"] {
                    if let Some(text) = nested.pointer(pointer).and_then(Value::as_str) {
                        return text.to_string();
                    }
                }
            }
            text.clone()
        }
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn apply_output(block: &mut Block, output: String) {
    match block {
        Block::SubAgent(agent) => {
            if let Some(thread_id) = output.strip_prefix(SUBAGENT_THREAD_RESULT_PREFIX) {
                agent.agent_id = thread_id.to_string();
                return;
            }
            let value = serde_json::from_str::<Value>(&output).ok();
            if let Some(agent_id) = value
                .as_ref()
                .and_then(|value| value.get("agent_id"))
                .and_then(Value::as_str)
            {
                if agent.agent_id.is_empty() {
                    // A legacy inline id never overrides the activity event's thread id —
                    // the thread id is what the relationship index resolves by.
                    agent.agent_id = agent_id.to_string();
                }
                return;
            }
            if let Some(task_name) = value
                .as_ref()
                .and_then(|value| value.get("task_name"))
                .and_then(Value::as_str)
            {
                if agent.agent_id.is_empty() {
                    // Older/copy-trimmed rollouts may lack the activity event. Preserve
                    // the previous path-key fallback, but never overwrite a real thread id.
                    agent.agent_id = encode_agent_path(task_name);
                }
                return;
            }
            if agent.agent_id.is_empty() && !output.trim().is_empty() {
                let target = agent.description.clone();
                *block = Block::ToolUse {
                    name: "spawn_agent".to_string(),
                    target,
                    diffs: Vec::new(),
                    output: Some(output),
                    patch: None,
                    read_lines: None,
                    // A description, not a path — never revealed, so no cwd anchor.
                    cwd: String::new(),
                    execution: None,
                    published: None,
                    asked: None,
                    delivered: Vec::new(),
                    sent: None,
                    sent_to: None,
                    saved_output: None,
                    background_output: None,
                    saved_copy: None,
                    resumes: None,
                    own_file: None,
                };
            }
        }
        Block::ToolUse {
            name, output: slot, ..
        } if !matches!(name.as_str(), "Edit" | "Write") && !output.trim().is_empty() => {
            *slot = Some(output);
        }
        _ => {}
    }
}

/// The α-lite elision policy (#193). One node: `image_url` — an `input_image`'s
/// `data:<mime>;base64,…` payload; classification reads only the data: header, which the
/// kept prefix preserves. NOT listed, deliberately: `image_generation_call`'s `result` —
/// the bare key `result` is too generic for a suffix rule (other records render a
/// `result`), so that value stays unelided (ceiling-bounded), fail-safe.
pub const CODEX_ELISION: claude_replay_engine::seam::Elision =
    claude_replay_engine::seam::Elision::Keys(&[&["image_url"]]);

#[cfg(test)]
mod tests {
    use super::*;
    use claude_replay_engine::seam::Block;

    /// #23: codex rollouts carry no structural failure signal (no is_error/success/
    /// exit_code in observed stores), so every result decodes with `is_error: None` —
    /// honest unknown, never a fake "succeeded".
    #[test]
    fn tool_results_report_no_error_signal() {
        let line = r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":[{"type":"input_text","text":"Script failed\nboom"}]}}"#;
        let mut cwd = String::new();
        let mut msgs = Vec::new();
        decode_line(line, &mut cwd, &mut msgs);
        let got = msgs
            .iter()
            .find_map(|m| match m {
                Message::ToolResult { is_error, .. } => Some(*is_error),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no ToolResult in {msgs:?}"));
        assert_eq!(got, None, "prose is content, not a signal");
    }

    #[test]
    fn agent_path_key_is_safe_and_reversible() {
        let path = "/root/spec_review/standards_axis";
        let key = encode_agent_path(path);

        assert_eq!(
            key,
            "codex-agent-2f726f6f742f737065635f7265766965772f7374616e64617264735f61786973"
        );
        assert!(!key.contains('/'));
        assert_eq!(decode_agent_path(&key).as_deref(), Some(path));
        assert_eq!(decode_agent_path("other-2f726f6f74"), None);
        assert_eq!(decode_agent_path("codex-agent-f"), None);
        assert_eq!(decode_agent_path("codex-agent-zz"), None);
        assert_eq!(decode_agent_path("codex-agent-ff"), None);
    }

    #[test]
    fn subagent_activity_uses_thread_id_and_final_answer_is_not_terminal() {
        let jsonl = concat!(
            r#"{"type":"session_meta","payload":{"id":"parent","cwd":"/repo","source":"cli"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"spec_review\",\"message\":\"review it\"}"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child-thread","agent_path":"/root/spec_review","kind":"started"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"{\"task_name\":\"/root/spec_review\"}"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"agent_message","author":"/root/spec_review","content":[{"type":"input_text","text":"Message Type: FINAL_ANSWER\nPayload:\nPASS"}]}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::SubAgent(agent)
                if agent.agent_id == "child-thread"
                    && agent.tool_use_id == "spawn-1"
                    && agent.description == "spec_review"
                    && agent.prompt == "review it"
                    && agent.status == AgentStatus::Running
        )));
        assert!(
            !blocks
                .iter()
                .any(|block| matches!(block, Block::AgentDone { .. })),
            "FINAL_ANSWER completes one interaction, not the persistent Codex agent"
        );
        assert!(
            !blocks
                .iter()
                .any(|block| matches!(block, Block::ToolResult(_))),
            "the identity-correlation event is adapter metadata, not visible output"
        );
    }

    #[test]
    fn interrupted_subagent_activity_emits_a_stopped_lifecycle_event() {
        let jsonl = concat!(
            r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review it\"}"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child-thread","agent_path":"/root/review","kind":"started"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child-thread","agent_path":"/root/review","kind":"interrupted"}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::AgentDone {
                agent_id,
                status: AgentStatus::Stopped,
                ..
            } if agent_id == "child-thread"
        )));
    }

    #[test]
    fn input_image_surfaces_as_a_deferred_attachment() {
        let jsonl = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"inspect"},{"type":"input_image","image_url":"data:image/png;base64,aGVsbG8="}]}}"#;

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Attachment(attachment)
                if attachment.kind == AttachmentKind::Image
                    && attachment.name == "image.png"
                    && attachment.content == (AttachmentContent::Deferred { at: 0, index: 0, span: None })
        )));
        assert_eq!(
            nth_loaded_attachment(jsonl, 0),
            Some(claude_replay_engine::seam::LoadedAttachment::Base64 {
                mime: "image/png".to_string(),
                b64: "aGVsbG8=".to_string(),
            })
        );
    }

    #[test]
    fn remote_input_image_stays_visible_without_claiming_downloadable_content() {
        let jsonl = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_image","image_url":"https://example.test/image.png"}]}}"#;

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Attachment(attachment)
                if attachment.kind == AttachmentKind::Image
                    && attachment.name == "remote-image"
                    && attachment.content == AttachmentContent::None
        )));
        assert_eq!(nth_loaded_attachment(jsonl, 0), None);
    }

    #[test]
    fn update_plan_emits_a_replace_all_task_snapshot() {
        let line = r#"{"type":"response_item","payload":{"type":"function_call","name":"update_plan","call_id":"plan-1","arguments":"{\"explanation\":\"now\",\"plan\":[{\"step\":\"inspect\",\"status\":\"completed\"},{\"step\":\"fix\",\"status\":\"in_progress\"}]}"}}"#;
        let mut messages = Vec::new();
        decode_line(line, &mut String::new(), &mut messages);

        assert!(messages.iter().any(|message| matches!(
            message,
            Message::TaskOp(TaskOp::Snapshot { todos, .. })
                if todos.len() == 2
                    && todos[0].text == "inspect"
                    && todos[0].status == "completed"
                    && todos[1].text == "fix"
                    && todos[1].status == "in_progress"
        )));
    }

    /// The escape state must survive the non-ASCII fast path: a literal backslash before
    /// a multi-byte char consumes the escape (a JS identity-escape), so the string's REAL
    /// closing quote still closes it and keys after the string still get quoted.
    #[test]
    fn escape_before_multibyte_consumes_the_escape() {
        assert_eq!(
            quote_bare_js_keys(r#"{a:"x\é",b:1}"#),
            r#"{"a":"x\é","b":1}"#
        );
    }

    /// Modern Codex wraps plan calls in JavaScript and may leave object keys unquoted. The
    /// normalizer must quote those ASCII keys without reinterpreting UTF-8 string bytes.
    #[test]
    fn orchestrated_update_plan_preserves_utf8_text() {
        let input = js_tool_object(
            r#"const r = await tools.update_plan({plan:[{step:"冻结并验证真实 E2E",status:"in_progress"}]}); text(r);"#,
            "update_plan",
        )
        .expect("plan object");
        let op = codex_task_op("update_plan", &input).expect("task snapshot");

        assert!(matches!(
            op,
            TaskOp::Snapshot { todos, .. }
                if todos.len() == 1
                    && todos[0].text == "冻结并验证真实 E2E"
                    && todos[0].status == "in_progress"
        ));
    }

    /// A Codex session that runs its work through the shared `taskq` queue must build the
    /// same task panel a Claude one does — the decode is the engine's (`seam::taskq_ops`),
    /// and this pins that Codex actually FEEDS it, on both shapes a shell call takes here.
    ///
    /// The raw `function_call` path carries the script in `arguments.cmd`. The 0.147
    /// orchestration path hides it twice over: the outer `exec` call is JavaScript and is
    /// dropped as transport, and the real command arrives on an `item_completed`
    /// `CommandExecution` as an argv array whose `-lc` payload is the script — with its
    /// output on the SAME item, which is why that half pairs create to id within one item.
    ///
    /// Both halves matter and they carry different things: the record announces the id, and
    /// the command line carries the description whole (these records, like those from before
    /// taskq rev 5, carry none; a rev 5 record carries it cut at 8192 characters).
    #[test]
    fn taskq_records_build_a_task_panel_from_either_codex_shell_shape() {
        let record = |op: &str, task: &str, subject: &str, from: &str, to: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"r{task}{op}\",\"ts\":\"2026-08-30T09:00:00Z\",\
                 \"op\":\"{op}\",\"task\":\"{task}\",\"subject\":\"{subject}\",\
                 \"changes\":{{\"status\":{{\"from\":{from},\"to\":\"{to}\"}}}}}}"
            )
        };
        let lines = [
            serde_json::json!({
                "timestamp": "2026-08-30T09:00:00Z",
                "type": "session_meta",
                "payload": {"cwd": "/repo", "originator": "codex-tui", "cli_version": "0.147.0"}
            }),
            // Shape 1 — the raw call: the script is `arguments.cmd`, the records are the
            // paired output. Two creates in ONE call, so the ordinal pairing is exercised.
            serde_json::json!({
                "timestamp": "2026-08-30T09:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call", "name": "exec_command", "call_id": "call-1",
                    "arguments": serde_json::json!({
                        "cmd": "taskq create --subject 'Land the seam move' \
                                --description 'move the decode into the engine'\n\
                                taskq create --subject 'Wire codex' --description 'both shapes'\n\
                                gh issue create --title 'not a task'"
                    }).to_string()
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-30T09:00:02Z",
                "type": "response_item",
                "payload": {"type": "function_call_output", "call_id": "call-1", "output":
                    format!("Task #1 created\n{}\nTask #2 created\n{}",
                        record("create", "1", "Land the seam move", "null", "pending"),
                        record("create", "2", "Wire codex", "null", "pending"))
                }
            }),
            // Shape 2 — the orchestration transport. The outer JavaScript is dropped, and
            // the semantic item carries the argv form plus the output together.
            serde_json::json!({
                "timestamp": "2026-08-30T09:00:03Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call", "name": "exec", "call_id": "outer-1",
                    "input": "const r = await tools.exec_command({\"cmd\":\"taskq done 1\"}); text(r);"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-30T09:00:04Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": "exec-1",
                    "command": ["/bin/zsh", "-lc", "taskq done 1"],
                    "cwd": "file:///repo", "status": "completed", "exit_code": 0,
                    "formatted_output": format!("{}\n",
                        record("done", "1", "Land the seam move", "\"in_progress\"", "completed"))
                }}
            }),
            serde_json::json!({
                "timestamp": "2026-08-30T09:00:05Z",
                "type": "response_item",
                "payload": {"type": "custom_tool_call_output", "call_id": "outer-1",
                            "output": "Script completed"}
            }),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let path = std::env::temp_dir().join(format!("codex-taskq-{}.jsonl", std::process::id()));
        std::fs::write(&path, jsonl).unwrap();
        let mut acc = SessionAccumulator::new(&crate::adapters::CodexAdapter);
        let mut reader = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        acc.advance_reader(&mut reader).unwrap();
        let tasks = acc.tasks().clone();
        std::fs::remove_file(path).ok();

        let rows = tasks
            .items
            .iter()
            .map(|t| {
                format!(
                    "#{} {} [{}] {}",
                    t.id,
                    t.subject,
                    format!("{:?}", t.status).to_lowercase(),
                    t.description
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                // The id came from the record, the description from the command (the
                // records here carry none), and
                // the `done` — which arrived by the OTHER shape entirely — still landed.
                "#q1 Land the seam move [completed] move the decode into the engine".to_string(),
                "#q2 Wire codex [pending] both shapes".to_string(),
            ],
            "`gh issue create` is another tool's verb and must not become a third task"
        );
    }

    /// The whole fold names a Codex call whose records were lost, on both shell shapes
    /// (#s1053). On the raw call the result arrives on a line of its own; on the orchestration
    /// item the command and its output come together, and an empty output — a call redirected
    /// to `/dev/null` — is no result at all, so the item itself says what it lost. Calls whose
    /// records printed are heard on either shape.
    #[test]
    fn a_codex_session_names_its_taskq_calls_whose_records_were_lost_on_either_shape() {
        let record = |rid: &str, op: &str, to: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"ts\":\"2026-12-14T10:00:00Z\",\"op\":\"{op}\",\
                 \"task\":\"3\",\"subject\":\"Wire codex\",\
                 \"changes\":{{\"status\":{{\"from\":null,\"to\":\"{to}\"}}}}}}"
            )
        };
        let raw = |id: &str, cmd: &str| {
            serde_json::json!({"timestamp": "2026-12-14T10:00:01Z", "type": "response_item",
                "payload": {"type": "function_call", "name": "exec_command", "call_id": id,
                    "arguments": serde_json::json!({"cmd": cmd}).to_string()}})
        };
        let raw_out = |id: &str, output: &str| {
            serde_json::json!({"timestamp": "2026-12-14T10:00:02Z", "type": "response_item",
                "payload": {"type": "function_call_output", "call_id": id, "output": output}})
        };
        let item = |id: &str, cmd: &str, output: &str| {
            serde_json::json!({"timestamp": "2026-12-14T10:00:03Z", "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": id,
                    "command": ["/bin/zsh", "-lc", cmd],
                    "cwd": "file:///repo", "status": "completed", "exit_code": 0,
                    "formatted_output": output}}})
        };
        let lines = [
            serde_json::json!({"timestamp": "2026-12-14T10:00:00Z", "type": "session_meta",
                "payload": {"cwd": "/repo", "originator": "codex-tui", "cli_version": "0.147.0"}}),
            raw("call-1", "taskq create --subject 'Wire codex'"),
            raw_out(
                "call-1",
                &format!("Task #3 created\n{}", record("r1", "create", "pending")),
            ),
            raw("call-2", "taskq create --subject 'Lost' > /dev/null"),
            raw_out("call-2", ""),
            item(
                "exec-1",
                "taskq claim 3",
                &format!("{}\n", record("r2", "claim", "in_progress")),
            ),
            item("exec-2", "taskq done 3 > /dev/null", ""),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let mut acc = SessionAccumulator::new(&crate::adapters::CodexAdapter);
        acc.advance_reader(&mut std::io::Cursor::new(jsonl.as_bytes()))
            .unwrap();
        let tasks = acc.tasks();
        assert_eq!(tasks.unheard_ids(), ["call-2", "exec-2"], "{tasks:#?}");
        assert!(
            tasks
                .unheard
                .iter()
                .all(|c| c.called.is_some() && c.returned.is_some()),
            "each lost call keeps the times of its call and its result (#s1051): {tasks:#?}"
        );
        assert_eq!(
            tasks
                .items
                .iter()
                .map(|t| format!("{} {:?}", t.id, t.status))
                .collect::<Vec<_>>(),
            ["q3 Completed"],
            "the lost create left no row; the lost done still moved the status by its command"
        );
    }

    /// **#s1051 round 4: a Codex command item ran from its start, not from its end.** The item
    /// brings the command and its output on one line, written when the command finished, with
    /// how long it ran. `taskq claim s5 > /dev/null && cargo test` wrote its record about 30 s
    /// before that line; the lost call takes the records made while it ran, so it must start
    /// where the command did. Taking the line's time for both ends left a 4 s window that held
    /// no record of the call's.
    #[test]
    fn a_codex_command_item_s_lost_call_starts_where_the_command_did() {
        let epoch = |s: &str| epoch_secs(s);
        let lines = [
            serde_json::json!({"timestamp": "2026-12-14T10:00:00Z", "type": "session_meta",
                "payload": {"cwd": "/repo", "originator": "codex-tui", "cli_version": "0.147.0"}}),
            serde_json::json!({"timestamp": "2026-12-14T10:01:40Z", "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": "exec-1",
                    "command": ["/bin/zsh", "-lc", "taskq claim s5 > /dev/null && cargo test"],
                    "cwd": "file:///repo", "status": "completed", "exit_code": 0,
                    "duration": {"secs": 40, "nanos": 500000000},
                    "formatted_output": "test result: ok. 3 passed\n"}}}),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let mut acc = SessionAccumulator::new(&crate::adapters::CodexAdapter);
        acc.advance_reader(&mut std::io::Cursor::new(jsonl.as_bytes()))
            .unwrap();
        let tasks = acc.tasks();
        assert_eq!(tasks.unheard_ids(), ["exec-1"], "{tasks:#?}");
        let call = &tasks.unheard[0];
        assert_eq!(
            (call.called, call.returned),
            (
                epoch("2026-12-14T10:01:00Z").map(|s| s - 0.5),
                epoch("2026-12-14T10:01:40Z")
            ),
            "the call starts its duration before the item's line, and returns at it"
        );
    }

    /// Codex 0.147's `functions.exec` transport is not a shell command. Its paired
    /// `item_completed` events are the semantic operations the real TUI renders; the adapter
    /// maps those to the existing Bash/Edit/TodoWrite vocabulary and drops wrapper receipts.
    #[test]
    fn orchestrated_exec_uses_command_filechange_and_plan_semantics() {
        let lines = [
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:00Z",
                "type": "session_meta",
                "payload": {"cwd": "/repo", "originator": "codex-tui", "cli_version": "0.147.0"}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call", "name": "exec", "call_id": "outer-command",
                    "input": "const results = await Promise.all([tools.exec_command({\"cmd\":\"git diff --check\\ngit status --short\"})]); results.forEach(text);"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:02Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": "exec-1",
                    "command": ["/bin/zsh", "-lc", "git diff --check\ngit status --short"],
                    "cwd": "file:///repo", "status": "completed", "exit_code": 0,
                    "formatted_output": " M README.md\n"
                }}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:03Z",
                "type": "response_item",
                "payload": {"type": "custom_tool_call_output", "call_id": "outer-command", "output": [
                    {"type": "input_text", "text": "Script completed\nOutput:\n"},
                    {"type": "input_text", "text": "{\"output\":\" M README.md\\n\"}"}
                ]}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:04Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call", "name": "exec", "call_id": "outer-edit",
                    "input": "const patch = \"*** Begin Patch\"; text(await tools.apply_patch(patch));"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:05Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "FileChange", "id": "exec-2", "status": "completed",
                    "changes": {
                        "/repo/README.md": {"type": "update", "unified_diff": "@@ -1 +1 @@\n-old readme\n+new readme\n"},
                        "/repo/bin/rowt": {"type": "update", "unified_diff": "@@ -2 +2 @@\n-old rowt\n+new rowt\n"}
                    }
                }}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:06Z",
                "type": "response_item",
                "payload": {"type": "custom_tool_call_output", "call_id": "outer-edit", "output": "{}"}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:07Z",
                "type": "response_item",
                "payload": {
                    "type": "function_call", "name": "wait", "call_id": "outer-wait",
                    "arguments": "{\"cell_id\":\"42\"}"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:08Z",
                "type": "response_item",
                "payload": {"type": "function_call_output", "call_id": "outer-wait", "output": "done"}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:09Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call", "name": "exec", "call_id": "outer-plan",
                    "input": "const r = await tools.update_plan({explanation:\"done\",\"plan\":[{\"step\":\"inspect\",\"status\":\"completed\"}]}); text(r);"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:10Z",
                "type": "response_item",
                "payload": {"type": "custom_tool_call_output", "call_id": "outer-plan", "output": "{}"}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:11Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call", "name": "exec", "call_id": "outer-web",
                    "input": "const r = await tools.web__run({search_query:[{q:\"rust releases\"}]}); text(r);"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:12Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "Extension", "kind": "web.search", "id": "exec-web",
                    "action": {"type": "search", "queries": ["rust releases"]},
                    "results": [{
                        "type": "text_result", "title": "Rust releases",
                        "url": "https://www.rust-lang.org/releases.html", "snippet": "Release notes"
                    }]
                }}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:13Z",
                "type": "response_item",
                "payload": {"type": "custom_tool_call_output", "call_id": "outer-web", "output": "Script completed"}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:14Z",
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call", "name": "exec", "call_id": "outer-open",
                    "input": "const r = await tools.web__run({open:[{ref_id:\"turn0search0\"}]}); text(r);"
                }
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:15Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "Extension", "kind": "web.search", "id": "exec-open",
                    "action": {"type": "openPage", "url": "https://example.test/opened"},
                    "results": [{"type": "text_result", "title": "Opened page", "snippet": "Body"}]
                }}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T06:00:16Z",
                "type": "response_item",
                "payload": {"type": "custom_tool_call_output", "call_id": "outer-open", "output": "Script completed"}
            }),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let path =
            std::env::temp_dir().join(format!("codex-semantic-exec-{}.jsonl", std::process::id()));
        std::fs::write(&path, jsonl).unwrap();
        let (blocks, _, _) = parse_path_timed_for(&crate::adapters::CodexAdapter, &path).unwrap();
        std::fs::remove_file(path).ok();

        let bash = blocks
            .iter()
            .filter_map(|block| match block {
                Block::ToolUse {
                    name,
                    target,
                    output,
                    ..
                } if name == "Bash" => Some((target.as_str(), output.as_deref())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            bash,
            [(
                "git diff --check\ngit status --short",
                Some(" M README.md\n")
            )],
            "one semantic command, not the outer JavaScript or its receipt"
        );

        let mut edits = blocks
            .iter()
            .filter_map(|block| match block {
                Block::ToolUse {
                    name,
                    target,
                    diffs,
                    ..
                } if name == "Edit" => Some((target.clone(), diffs.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        edits.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(edits.len(), 2, "one canonical edit per changed file");
        assert_eq!(edits[0].0, "README.md");
        assert_eq!(edits[0].1, [("old readme".into(), "new readme".into())]);
        assert_eq!(edits[1].0, "bin/rowt");
        assert_eq!(edits[1].1, [("old rowt".into(), "new rowt".into())]);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, output: Some(output), .. }
                if name == "TodoWrite"
                    && output == "Updated Plan\ndone\nCompleted: inspect"
        )));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, target, output: Some(output), .. }
                if name == "WebSearch"
                    && target == "rust releases"
                    && output.contains("https://www.rust-lang.org/releases.html")
        )));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, target, output: Some(output), .. }
                if name == "WebFetch"
                    && target == "https://example.test/opened"
                    && output.contains("Opened page")
        )));
        assert!(!blocks.iter().any(|block| match block {
            Block::ToolUse { name, target, .. } => {
                name == "wait" || name == "exec" || target.contains("tools.")
            }
            Block::ToolResult(text) => text.contains("Script completed"),
            _ => false,
        }));
    }

    /// #s21: every file a Codex edit changed is drawn. An added or deleted file carries its text
    /// in `content` and an empty `unified_diff`; a rename carries `move_path`; and a patch Codex
    /// REJECTED gets no `FileChange` at all, so it used to vanish with its wrapper.
    #[test]
    fn every_codex_file_change_is_drawn_and_a_rejected_patch_is_a_failed_edit() {
        let at = |s: u32| format!("2026-10-01T06:00:{s:02}Z");
        let exec = |s: u32, id: &str, code: &str| {
            serde_json::json!({"timestamp": at(s), "type": "response_item", "payload": {
                "type": "custom_tool_call", "name": "exec", "call_id": id, "input": code}})
        };
        let output = |s: u32, id: &str, out: Value| {
            serde_json::json!({"timestamp": at(s), "type": "response_item", "payload": {
                "type": "custom_tool_call_output", "call_id": id, "output": out}})
        };
        let change = |s: u32, changes: Value| {
            serde_json::json!({"timestamp": at(s), "type": "event_msg", "payload": {
                "type": "item_completed", "item": {
                    "type": "FileChange", "id": format!("fc-{s}"), "status": "completed",
                    "changes": changes}}})
        };
        let rejected = "const patch = \"*** Begin Patch\\n*** Update File: /repo/src/a.rs\\n@@\\n-alpha\\n+beta\\n*** Update File: /repo/src/b.rs\\n@@\\n-gamma\\n+delta\\n*** End Patch\";\ntext(await tools.apply_patch(patch));\n";
        let lines = [
            serde_json::json!({"timestamp": at(0), "type": "session_meta",
                "payload": {"cwd": "/repo", "originator": "codex-tui", "cli_version": "0.147.0"}}),
            exec(1, "outer-files", "const patch = \"*** Begin Patch\\n*** Add File: /repo/new.rs\\n+fn new() {}\\n*** End Patch\";\ntext(await tools.apply_patch(patch));\n"),
            change(2, serde_json::json!({
                "/repo/new.rs": {"type": "add", "unified_diff": "", "content": "fn new() {}\nfn more() {}\n"},
                "/repo/gone.rs": {"type": "delete", "unified_diff": "", "content": "fn gone() {}\n"},
                "/repo/old_name.rs": {"type": "update", "unified_diff": "", "move_path": "/repo/new_name.rs"}
            })),
            output(3, "outer-files", serde_json::json!("{}")),
            exec(4, "outer-rejected", rejected),
            output(5, "outer-rejected", serde_json::json!([
                {"type": "input_text", "text": "Script failed\nWall time 0.0 seconds\nOutput:\n"},
                {"type": "input_text", "text": "Script error:\napply_patch verification failed: Failed to find expected lines in /repo/src/a.rs"}
            ])),
            // A patch still running when its wrapper yields is not rejected: its FileChange comes
            // later, through a `wait`, and is the one edit drawn.
            exec(6, "outer-yield", "const patch = \"*** Begin Patch\\n*** Update File: /repo/late.rs\\n@@\\n-x\\n+y\\n*** End Patch\";\ntext(await tools.apply_patch(patch));\n"),
            output(7, "outer-yield", serde_json::json!("Script running with cell ID 7\nWall time 10.0 seconds\nOutput:\n")),
            change(8, serde_json::json!({
                "/repo/late.rs": {"type": "update", "unified_diff": "@@ -1 +1 @@\n-x\n+y\n"}
            })),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let path = std::env::temp_dir().join(format!(
            "codex-every-file-change-{}.jsonl",
            std::process::id()
        ));
        std::fs::write(&path, jsonl).unwrap();
        let (blocks, _, _) = parse_path_timed_for(&crate::adapters::CodexAdapter, &path).unwrap();
        std::fs::remove_file(path).ok();

        let edits = blocks
            .iter()
            .filter_map(|block| match block {
                Block::ToolUse {
                    name,
                    target,
                    diffs,
                    output,
                    execution,
                    ..
                } if name == "Edit" => Some((
                    target.as_str(),
                    diffs.clone(),
                    output.as_deref(),
                    execution.as_ref().and_then(|e| e.status),
                )),
                _ => None,
            })
            .collect::<Vec<_>>();
        let pair = |old: &str, new: &str| vec![(old.to_string(), new.to_string())];
        assert_eq!(
            edits,
            [
                // `changes` is a JSON object, read in key order.
                ("gone.rs", pair("fn gone() {}", ""), None, None),
                ("new.rs", pair("", "fn new() {}\nfn more() {}"), None, None),
                ("old_name.rs", vec![], Some("Moved to new_name.rs"), None),
                (
                    "src/a.rs",
                    pair("alpha", "beta"),
                    Some("apply_patch verification failed: Failed to find expected lines in /repo/src/a.rs"),
                    Some(ToolStatus::Failed),
                ),
                (
                    "src/b.rs",
                    pair("gamma", "delta"),
                    Some("apply_patch verification failed: Failed to find expected lines in /repo/src/a.rs"),
                    Some(ToolStatus::Failed),
                ),
                ("late.rs", pair("x", "y"), None, None),
            ]
        );
    }

    /// A real modern `CommandExecution` carries the semantic parse the Codex TUI uses for its
    /// Explored → Read/List/Search rows. Preserve that authoritative parse as one canonical pure
    /// activity span; keep the composite shell and aggregate output on the final action for the
    /// expanded view. Consecutive exploration calls coalesce just like the native cell.
    #[test]
    fn semantic_exec_maps_parsed_commands_to_canonical_activity_span() {
        let lines = [
            serde_json::json!({
                "timestamp": "2026-08-19T07:00:00Z",
                "type": "session_meta",
                "payload": {"cwd": "/repo", "originator": "codex-tui", "cli_version": "0.147.0"}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T07:00:01Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": "exec-explore-1",
                    "command": ["/bin/zsh", "-lc", "sed -n '1,40p' src/lib.rs && rg needle src && rg --files"],
                    "cwd": "file:///repo", "status": "completed", "exit_code": 0,
                    "duration": {"secs": 1, "nanos": 230000000},
                    "parsed_cmd": [
                        {"type": "read", "cmd": "sed -n '1,40p' src/lib.rs", "name": "lib.rs", "path": "/repo/src/lib.rs"},
                        {"type": "search", "cmd": "rg needle src", "query": "needle", "path": "src"},
                        {"type": "list_files", "cmd": "rg --files", "path": "."}
                    ],
                    "formatted_output": "src/lib.rs\nsrc/main.rs\n"
                }}
            }),
            serde_json::json!({
                "timestamp": "2026-08-19T07:00:02Z",
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": "exec-explore-2",
                    "command": ["/bin/zsh", "-lc", "cat README.md"],
                    "cwd": "file:///repo", "status": "completed", "exit_code": 0,
                    "parsed_cmd": [
                        {"type": "read", "cmd": "cat README.md", "name": "README.md", "path": "/repo/README.md"}
                    ],
                    "formatted_output": "hello\n"
                }}
            }),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let path =
            std::env::temp_dir().join(format!("codex-parsed-command-{}.jsonl", std::process::id()));
        std::fs::write(&path, jsonl).unwrap();
        let (blocks, _, _) = parse_path_timed_for(&crate::adapters::CodexAdapter, &path).unwrap();
        std::fs::remove_file(path).ok();

        let [Block::Thinking {
            text,
            duration_secs,
            tools,
        }] = blocks.as_slice()
        else {
            panic!("expected one coalesced pure activity span, got {blocks:#?}");
        };
        assert!(text.is_empty());
        assert_eq!(*duration_secs, None);
        assert_eq!(tools.len(), 4);
        assert!(matches!(
            &tools[0],
            Block::ToolUse { name, target, output: None, .. }
                if name == "Read" && target == "src/lib.rs"
        ));
        assert!(matches!(
            &tools[1],
            Block::ToolUse { name, target, output: None, .. }
                if name == "Grep" && target == "needle in src"
        ));
        assert!(matches!(
            &tools[2],
            Block::ToolUse { name, target, output: Some(output), execution: Some(execution), .. }
                if name == "LS"
                    && target == "."
                    && output == "$ sed -n '1,40p' src/lib.rs && rg needle src && rg --files\nsrc/lib.rs\nsrc/main.rs\n"
                    && execution.status == Some(ToolStatus::Completed)
                    && execution.exit_code == Some(0)
                    && execution.duration == Some(ToolDuration { secs: 1, nanos: 230000000 })
        ));
        assert!(matches!(
            &tools[3],
            Block::ToolUse { name, target, output: Some(output), .. }
                if name == "Read"
                    && target == "README.md"
                    && output == "$ cat README.md\nhello\n"
        ));
        assert!(!format!("{blocks:#?}").contains("__codex_explore"));
    }

    /// One unknown parsed action makes the native Codex cell a normal Ran command. Do not split
    /// or partially relabel it: the exact command and output stay in one canonical Bash block.
    #[test]
    fn semantic_exec_with_unknown_parsed_action_stays_bash() {
        let lines = [
            serde_json::json!({
                "type": "session_meta",
                "payload": {"cwd": "/repo", "cli_version": "0.147.0"}
            }),
            serde_json::json!({
                "type": "event_msg",
                "payload": {"type": "item_completed", "item": {
                    "type": "CommandExecution", "id": "exec-run",
                    "command": ["/bin/zsh", "-lc", "cat README.md && cargo test"],
                    "cwd": "file:///repo", "status": "failed", "exit_code": 7,
                    "duration": {"secs": 0, "nanos": 42000000},
                    "parsed_cmd": [
                        {"type": "read", "cmd": "cat README.md", "name": "README.md", "path": "/repo/README.md"},
                        {"type": "unknown", "cmd": "cargo test"}
                    ],
                    "formatted_output": "ok\n"
                }}
            }),
        ];
        let jsonl = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let path = std::env::temp_dir().join(format!(
            "codex-unknown-command-{}.jsonl",
            std::process::id()
        ));
        std::fs::write(&path, jsonl).unwrap();
        let (blocks, _, _) = parse_path_timed_for(&crate::adapters::CodexAdapter, &path).unwrap();
        std::fs::remove_file(path).ok();

        assert!(matches!(
            blocks.as_slice(),
            [Block::ToolUse { name, target, output: Some(output), execution: Some(execution), .. }]
                if name == "Bash"
                    && target == "cat README.md && cargo test"
                    && output == "ok\n"
                    && execution.status == Some(ToolStatus::Failed)
                    && execution.exit_code == Some(7)
                    && execution.duration == Some(ToolDuration { secs: 0, nanos: 42000000 })
        ));
    }

    #[test]
    fn semantic_exec_is_versioned_because_old_wrappers_have_no_mirror() {
        let wrapper = serde_json::json!({
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call", "name": "exec", "call_id": "outer",
                "input": "const r = await tools.exec_command({\"cmd\":\"pwd\"}); text(r);"
            }
        })
        .to_string();

        let mut old = CodexLinePreprocessor::default();
        old.process(
            &serde_json::json!({
                "type": "session_meta",
                "payload": {"cli_version": "0.144.6", "cwd": "/repo"}
            })
            .to_string(),
        );
        assert!(matches!(old.process(&wrapper), PreprocessedLine::Include));

        let mut modern = CodexLinePreprocessor::default();
        modern.process(
            &serde_json::json!({
                "type": "session_meta",
                "payload": {"cli_version": "0.147.0", "cwd": "/repo"}
            })
            .to_string(),
        );
        assert!(matches!(modern.process(&wrapper), PreprocessedLine::Ignore));
    }

    #[test]
    fn compaction_usage_snapshot_backpatches_the_dividers_context_sizes() {
        let jsonl = concat!(
            r#"{"timestamp":"2026-08-19T06:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":258400,"last_token_usage":{"input_tokens":244385,"output_tokens":200,"total_tokens":244585},"total_token_usage":{"input_tokens":1000000,"cached_input_tokens":900000,"output_tokens":10000}}}}"#,
            "\n",
            r#"{"timestamp":"2026-08-19T06:00:01Z","type":"compacted","payload":{"message":"synthetic continuation","window_number":6}}"#,
            "\n",
            r#"{"timestamp":"2026-08-19T06:00:01Z","type":"world_state","payload":{"full":true,"state":{}}}"#,
            "\n",
            r#"{"timestamp":"2026-08-19T06:00:01Z","type":"turn_context","payload":{"model":"gpt-5.6-sol"}}"#,
            "\n",
            r#"{"timestamp":"2026-08-19T06:00:02Z","type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":258400,"last_token_usage":{"input_tokens":0,"output_tokens":0,"total_tokens":17186},"total_token_usage":{"input_tokens":1000000,"cached_input_tokens":900000,"output_tokens":10000}}}}"#,
            "\n",
        );
        let path = std::env::temp_dir().join(format!(
            "codex-compaction-usage-{}.jsonl",
            std::process::id()
        ));
        std::fs::write(&path, jsonl).unwrap();
        let (blocks, _, _) = parse_path_timed_for(&crate::adapters::CodexAdapter, &path).unwrap();
        std::fs::remove_file(path).ok();

        assert!(matches!(
            blocks.as_slice(),
            [Block::Compaction {
                trigger: CompactTrigger::Auto,
                pre_tokens: 244_585,
                post_tokens: 17_186,
                summary,
                cause: None,
            }] if summary == "synthetic continuation"
        ));

        let mut live = SessionAccumulator::new(&crate::adapters::CodexAdapter);
        let mut offset = 0;
        for (index, line) in jsonl.lines().enumerate() {
            let patched = live.advance_at(offset, line);
            if index == 4 {
                assert_eq!(patched, Some(0), "the late usage must patch block zero");
            }
            offset += line.len() as u64 + 1;
        }
        assert!(matches!(
            live.snapshot().blocks().as_slice(),
            [Block::Compaction {
                pre_tokens: 244_585,
                post_tokens: 17_186,
                ..
            }]
        ));

        // A durable split can land after the boundary and before the following usage record.
        let mut before = CodexLinePreprocessor::default();
        assert!(matches!(
            before.process(jsonl.lines().next().unwrap()),
            PreprocessedLine::Include
        ));
        assert!(matches!(
            before.process(jsonl.lines().nth(1).unwrap()),
            PreprocessedLine::Messages(_)
        ));
        let state = before.state();
        let mut resumed = CodexLinePreprocessor::default();
        resumed.restore(&state);
        let update = resumed.process(jsonl.lines().nth(4).unwrap());
        assert!(matches!(
            update,
            PreprocessedLine::Messages(messages)
                if matches!(messages.as_slice(), [Message::CompactUsage {
                    pre_tokens: 244_585,
                    post_tokens: 17_186,
                }])
        ));
    }

    #[test]
    fn lifecycle_failures_and_compaction_stay_visible() {
        let jsonl = concat!(
            r#"{"timestamp":"2026-08-19T06:00:00Z","type":"compacted","payload":{"message":"synthetic continuation"}}"#,
            "\n",
            r#"{"timestamp":"2026-08-19T06:00:01Z","type":"event_msg","payload":{"type":"turn_aborted","reason":"interrupted"}}"#,
            "\n",
            r#"{"timestamp":"2026-08-19T06:00:02Z","type":"event_msg","payload":{"type":"task_complete","error":{"message":"synthetic policy failure","codex_error_info":"policy"}}}"#,
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Compaction {
                trigger: CompactTrigger::Auto,
                pre_tokens: 0,
                post_tokens: 0,
                summary,
                cause: None,
            } if summary == "synthetic continuation"
        )));
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::ToolResult(text) if text == "Turn interrupted.")));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolResult(text) if text == "Turn failed: synthetic policy failure"
        )));
        assert_eq!(
            turn_ended(
                r#"{"type":"event_msg","payload":{"type":"turn_aborted","reason":"interrupted"}}"#
            ),
            Some(true)
        );
    }

    #[test]
    fn goal_calls_create_and_complete_the_single_task() {
        let jsonl = concat!(
            r#"{"type":"response_item","payload":{"type":"function_call","name":"create_goal","call_id":"goal-1","arguments":"{\"objective\":\"ship it\"}"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call","name":"update_goal","call_id":"goal-2","arguments":"{\"status\":\"complete\"}"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call","name":"update_goal","call_id":"goal-3","arguments":"{\"status\":\"blocked\"}"}}"#,
        );
        let mut messages = Vec::new();
        for line in jsonl.lines() {
            decode_line(line, &mut String::new(), &mut messages);
        }

        assert!(messages.iter().any(|message| matches!(
            message,
            Message::TaskOp(TaskOp::Snapshot { todos, .. })
                if todos.len() == 1
                    && todos[0].text == "ship it"
                    && todos[0].status == "in_progress"
        )));
        assert!(messages.iter().any(|message| matches!(
            message,
            Message::TaskOp(TaskOp::Update { task_id, status: Some(status), .. })
                if task_id == "0" && status == "completed"
        )));
        assert!(messages.iter().any(|message| matches!(
            message,
            Message::TaskOp(TaskOp::Update {
                task_id,
                status: Some(status),
                description: Some(description),
                ..
            }) if task_id == "0" && status == "completed" && description == "blocked"
        )));
    }

    #[test]
    fn specialized_search_items_join_like_an_ordinary_tool() {
        let jsonl = concat!(
            r#"{"type":"response_item","payload":{"type":"tool_search_call","id":"search-1","call_id":"search-1","arguments":{"query":"calendar tools"},"status":"in_progress"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"tool_search_output","call_id":"search-1","status":"completed","tools":[{"name":"calendar.list","description":"List events"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"web_search_call","id":"web-1","status":"completed","action":{"type":"search","query":"rust releases"}}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, target, output: Some(output), .. }
                if name == "ToolSearch" && target == "calendar tools" && output.contains("calendar.list")
        )));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, target, .. }
                if name == "WebSearch" && target == "rust releases"
        )));
    }

    #[test]
    fn image_generation_item_keeps_its_prompt_and_defers_the_image() {
        let jsonl = r#"{"type":"response_item","payload":{"type":"image_generation_call","id":"image-1","revised_prompt":"a tiny crab","result":"iVBORw0KGgo="}}"#;

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, target, output: None, .. }
                if name == "ImageGeneration" && target == "a tiny crab"
        )));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Attachment(attachment)
                if attachment.kind == AttachmentKind::Image
                    && attachment.name == "image.png"
                    && matches!(attachment.content, AttachmentContent::Deferred { .. })
        )));
        assert_eq!(
            nth_loaded_attachment(jsonl, 0),
            Some(LoadedAttachment::Base64 {
                mime: "image/png".to_string(),
                b64: "iVBORw0KGgo=".to_string(),
            })
        );
    }

    #[test]
    fn plain_text_spawn_output_preserves_resolved_subagent() {
        let jsonl = concat!(
            r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review it\"}"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child-thread","agent_path":"/root/review","kind":"started"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"spawned agent child-thread"}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::SubAgent(agent)
                if agent.agent_id == "child-thread"
                    && agent.tool_use_id == "spawn-1"
                    && agent.description == "review"
        )));
        assert!(!blocks
            .iter()
            .any(|block| matches!(block, Block::ToolUse { name, .. } if name == "spawn_agent")));
    }

    #[test]
    fn failed_spawn_is_not_a_navigable_subagent() {
        let jsonl = concat!(
            r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review it\"}"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"collab spawn failed: agent thread limit reached"}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(
            !blocks
                .iter()
                .any(|block| matches!(block, Block::SubAgent(_))),
            "a failed spawn created no child rollout to navigate"
        );
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse {
                name,
                target,
                output: Some(output),
                ..
            } if name == "spawn_agent"
                && target == "review"
                && output == "collab spawn failed: agent thread limit reached"
        )));
    }

    #[test]
    fn legacy_spawn_output_uses_agent_id() {
        let jsonl = concat!(
            r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review it\"}"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"{\"agent_id\":\"legacy-child\",\"nickname\":\"Nash\"}"}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::SubAgent(agent) if agent.agent_id == "legacy-child"
        )));
    }

    #[test]
    fn parses_canonical_response_items_without_event_duplicates() {
        let jsonl = r#"
{"timestamp":"2026-07-18T01:00:00Z","type":"session_meta","payload":{"id":"s1","cwd":"/tmp/repo","originator":"codex-tui"}}
{"timestamp":"2026-07-18T01:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Fix it"},{"type":"input_text","text":"<environment_context>hidden</environment_context>"}]}}
{"timestamp":"2026-07-18T01:00:01Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"developer secret"}]}}
{"timestamp":"2026-07-18T01:00:02Z","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Inspect parser"}],"encrypted_content":"opaque"}}
{"timestamp":"2026-07-18T01:00:03Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call-1","output":"ok"}}
{"timestamp":"2026-07-18T01:00:04Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"call-1","arguments":"{\"cmd\":\"cargo test\"}"}}
not json
{"timestamp":"2026-07-18T01:00:05Z","type":"event_msg","payload":{"type":"agent_message","message":"Done"}}
{"timestamp":"2026-07-18T01:00:05Z","type":"response_item","payload":{"type":"message","role":"assistant","phase":"final","content":[{"type":"output_text","text":"Done"}]}}
"#;
        let blocks = parse_codex(jsonl);
        assert!(matches!(&blocks[0], Block::UserText(text) if text == "Fix it"));
        assert!(!blocks
            .iter()
            .any(|block| matches!(block, Block::UserText(text) if text.contains("developer"))));
        assert!(!blocks.iter().any(
            |block| matches!(block, Block::UserText(text) if text.contains("environment_context"))
        ));
        assert!(blocks.iter().any(
            |block| matches!(block, Block::Thinking { text, .. } if text == "Inspect parser")
        ));
        // `call-1`'s output precedes its `function_call` — a synthetic reversed pair.
        // Forward-references do not occur in real transcripts (0/209 scanned), so the
        // single-pass fold renders the not-yet-joined output as an inline orphan and the
        // Bash tool_use stays result-less.
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::ToolResult(text) if text == "ok")));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::ToolUse { name, output: None, .. } if name == "Bash"
        )));
        assert_eq!(
            blocks
                .iter()
                .filter(|block| matches!(block, Block::AssistantMessage { text, phase: AssistantPhase::Final, inferred: false } if text == "Done"))
                .count(),
            1
        );
    }

    #[test]
    fn assistant_message_phase_is_canonical_structure() {
        let blocks = parse_codex(
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"Working"}]}}
{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Done"}]}}"#,
        );
        assert!(matches!(
            &blocks[0],
            Block::AssistantMessage { text, phase: AssistantPhase::Commentary, inferred: false } if text == "Working"
        ));
        assert!(matches!(
            &blocks[1],
            Block::AssistantMessage { text, phase: AssistantPhase::Final, inferred: false } if text == "Done"
        ));
    }

    #[test]
    fn desktop_file_envelope_becomes_one_clean_turn_with_named_attachment() {
        let blocks = parse_codex(
            r##"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"\n# Files mentioned by the user:\n\n## shot.png: /tmp/shot.png\n\n## My request:\nPlease inspect this\n"},{"type":"input_text","text":"<image name=[Image #1] path=\"/tmp/shot.png\">"},{"type":"input_image","image_url":"data:image/png;base64,YQ=="},{"type":"input_text","text":"</image>"}]}}"##,
        );
        assert!(matches!(&blocks[0], Block::UserText(text) if text == "Please inspect this"));
        assert!(matches!(
            &blocks[1],
            Block::Attachment(Attachment { lines: None, kind: AttachmentKind::Image, name, path: Some(path), .. })
                if name == "shot.png" && path == "/tmp/shot.png"
        ));
        assert_eq!(
            blocks
                .iter()
                .filter(|block| matches!(block, Block::UserText(_)))
                .count(),
            1,
            "host image markers must not become fake turns"
        );
    }

    #[test]
    fn request_user_input_keeps_its_question_as_the_tool_target() {
        let (_, target, _) = call_details(
            "request_user_input",
            &serde_json::json!({
                "questions": [{
                    "id": "rollout_entry",
                    "question": "Which UI should be the default?",
                    "options": []
                }]
            }),
            "/repo",
        );
        assert_eq!(target, "Which UI should be the default?");
    }

    #[test]
    fn desktop_non_image_file_survives_as_a_path_only_attachment() {
        let blocks = parse_codex(
            r##"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# Files mentioned by the user:\n\n## notes.md: /tmp/notes.md\n\n## My request:\nSummarize it"}]}}"##,
        );
        assert!(matches!(&blocks[0], Block::UserText(text) if text == "Summarize it"));
        assert!(matches!(
            &blocks[1],
            Block::Attachment(Attachment { lines: None,
                given: false,
                kind: AttachmentKind::Ref,
                name,
                path: Some(path),
                content: AttachmentContent::None,
            }) if name == "notes.md" && path == "/tmp/notes.md"
        ));
    }

    #[test]
    fn ignored_event_messages_do_not_zero_reasoning_duration() {
        let jsonl = concat!(
            r#"{"timestamp":"2026-07-18T01:00:00.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Fix it"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:00.000Z","type":"event_msg","payload":{"type":"user_message","message":"Fix it"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:05.000Z","type":"event_msg","payload":{"type":"agent_reasoning","text":"Inspect parser"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:05.000Z","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Inspect parser"}]}}"#,
            "\n",
        );

        let blocks = parse_codex(jsonl);
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Thinking {
                text,
                duration_secs: Some(5),
                ..
            } if text == "Inspect parser"
        )));
    }

    #[test]
    fn child_rollout_hides_cloned_parent_history_and_counts_only_child_usage() {
        let jsonl = concat!(
            r#"{"timestamp":"2026-08-09T22:48:04.513Z","type":"session_meta","payload":{"id":"child-thread","cwd":"/repo","source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent-thread","depth":1,"agent_path":"/root/review"}}}}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:04.513Z","type":"session_meta","payload":{"id":"parent-thread","cwd":"/repo","source":"cli"}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:04.514Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"parent turn copied into child"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:04.515Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20}}}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:04.645Z","type":"event_msg","payload":{"type":"thread_settings_applied"}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:04.660Z","type":"event_msg","payload":{"type":"task_started","turn_id":"child-turn","started_at":1786315684}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:05.000Z","type":"response_item","payload":{"type":"agent_message","author":"/root","recipient":"/root/review","content":[{"type":"input_text","text":"Message Type: NEW_TASK\nTask name: /root/review\nSender: /root\nPayload:\nreview current change"},{"type":"encrypted_content","encrypted_content":"opaque"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:06.000Z","type":"turn_context","payload":{"model":"gpt-5.6"}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:07.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":20,"cached_input_tokens":0,"output_tokens":5}}}}"#,
            "\n",
            r#"{"timestamp":"2026-08-09T22:48:08.000Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"child answer"}]}}"#,
            "\n",
        );
        let path = std::env::temp_dir().join(format!(
            "codex-child-bootstrap-{}.jsonl",
            std::process::id()
        ));
        std::fs::write(&path, jsonl).unwrap();

        let (blocks, _, metrics) =
            parse_path_timed_for(&crate::adapters::CodexAdapter, &path).unwrap();
        std::fs::remove_file(path).ok();

        let turns = blocks
            .iter()
            .filter_map(|block| match block {
                Block::UserText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            turns,
            ["Message Type: NEW_TASK\nTask name: /root/review\nSender: /root\nPayload:\nreview current change"]
        );
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::AssistantText(text) if text == "child answer")));
        assert_eq!(metrics.input_tokens, 20);
        assert_eq!(metrics.output_tokens, 5);
    }

    #[test]
    fn parse_path_matches_string_and_extracts_apply_patch_diff() {
        let jsonl = r#"{"type":"session_meta","payload":{"id":"s1","cwd":"/tmp/repo","originator":"codex-tui"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","call_id":"patch-1","input":"*** Begin Patch\n*** Update File: /tmp/repo/src/lib.rs\n@@\n-old\n+new\n*** End Patch"}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"patch-1","output":"Done!"}}
"#;
        let expected = parse_codex(jsonl);
        let path = std::env::temp_dir().join(format!("codex-model-{}.jsonl", std::process::id()));
        std::fs::write(&path, jsonl).unwrap();
        // Through the public dispatcher (the adapter's default `parse_path_timed`).
        let (actual, _, _) =
            claude_replay_engine::seam::parse_path_timed_for(&crate::adapters::CodexAdapter, &path)
                .unwrap();
        std::fs::remove_file(path).ok();
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
        assert!(matches!(
            &actual[0],
            Block::ToolUse { name, target, diffs, .. }
                if name == "Edit" && target == "src/lib.rs"
                    && diffs == &[("old".into(), "new".into())]
        ));
    }

    /// The explicit bit-identical gate for the shared L2: `replay(tokenize(x), &CODEX_SHAPING)`
    /// must equal `parse_lines(x)` — same blocks AND same `user_times` — across the Codex
    /// cases (out-of-order result, host-context / developer suppression, reasoning,
    /// apply_patch, orphan output, assistant text, junk lines).
    #[test]
    fn codex_replay_matches_parse_lines() {
        fn equiv(jsonl: &str) {
            let mut ut_lines = Vec::new();
            let via_lines = parse_lines(jsonl.lines(), &mut ut_lines);
            let mut ut_replay = Vec::new();
            let via_replay = claude_replay_engine::seam::replay(
                &tokenize(jsonl.lines()),
                &mut ut_replay,
                &CODEX_SHAPING,
            );
            assert_eq!(
                format!("{via_lines:?}"),
                format!("{via_replay:?}"),
                "blocks differ for:\n{jsonl}"
            );
            assert_eq!(ut_lines, ut_replay, "user_times differ for:\n{jsonl}");
        }
        // Canonical: session_meta cwd, user (host-context + developer filtered), reasoning,
        // an output that arrives BEFORE its call, assistant final text, and junk lines.
        equiv(concat!(
            r#"{"timestamp":"2026-07-18T01:00:00Z","type":"session_meta","payload":{"id":"s1","cwd":"/tmp/repo"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Fix it"},{"type":"input_text","text":"<environment_context>hidden</environment_context>"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:01Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"secret"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:02Z","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Inspect"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:03Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call-1","output":"ok"}}"#,
            "\n",
            r#"{"timestamp":"2026-07-18T01:00:04Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"call-1","arguments":"{\"cmd\":\"cargo test\"}"}}"#,
            "\n",
            "not json\n",
            r#"{"timestamp":"2026-07-18T01:00:05Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}}"#,
            "\n",
        ));
        // apply_patch custom_tool_call + its output.
        equiv(concat!(
            r#"{"type":"session_meta","payload":{"cwd":"/tmp/repo"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","call_id":"p1","input":"*** Begin Patch\n*** Update File: /tmp/repo/src/lib.rs\n@@\n-old\n+new\n*** End Patch"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"p1","output":"Done!"}}"#,
            "\n",
        ));
        // Orphan output (no matching call → kept) sandwiched between plain turns.
        equiv(concat!(
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"nope","output":"orphaned"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"bye"}]}}"#,
            "\n",
        ));
    }
}

/// What Codex's cost and cards depend on (#363), for `--field-coverage`: the token count's usage
/// (the first of a session carries none yet — a steady rate below one, not news), the turn
/// context's `model` (the price), the session head's `cwd` and `cli_version`, and every record's
/// `timestamp`. Codex states its version once, in the session head, so
/// [`record_version`] answers only there and the scan carries it forward.
pub(crate) const COVERAGE_FIELDS: &[CoverageField] = &[
    CoverageField {
        name: "event_msg.token_count.info.last_token_usage",
        applies: is_token_count,
        present: has_last_token_usage,
    },
    CoverageField {
        name: "turn_context.model",
        applies: is_turn_context,
        present: has_turn_model,
    },
    CoverageField {
        name: "session_meta.cwd",
        applies: is_session_meta,
        present: has_meta_cwd,
    },
    CoverageField {
        name: "session_meta.cli_version",
        applies: is_session_meta,
        present: has_cli_version,
    },
    CoverageField {
        name: "record.timestamp",
        applies: has_type,
        present: has_record_timestamp,
    },
];

/// The client version a Codex record states: the session head's `cli_version` (#363).
pub(crate) fn record_version(v: &Value) -> Option<String> {
    if v.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    v.pointer("/payload/cli_version")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn has_type(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str).is_some()
}
fn is_token_count(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("event_msg")
        && v.pointer("/payload/type").and_then(Value::as_str) == Some("token_count")
}
fn is_turn_context(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("turn_context")
}
fn is_session_meta(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("session_meta")
}
fn has_last_token_usage(v: &Value) -> bool {
    v.pointer("/payload/info/last_token_usage")
        .is_some_and(Value::is_object)
}
fn has_turn_model(v: &Value) -> bool {
    v.pointer("/payload/model")
        .and_then(Value::as_str)
        .is_some()
}
fn has_meta_cwd(v: &Value) -> bool {
    v.pointer("/payload/cwd").and_then(Value::as_str).is_some()
}
fn has_cli_version(v: &Value) -> bool {
    v.pointer("/payload/cli_version")
        .and_then(Value::as_str)
        .is_some()
}
fn has_record_timestamp(v: &Value) -> bool {
    v.get("timestamp").and_then(Value::as_str).is_some()
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use serde_json::json;

    /// #363: Codex states its version once, in the session head, and a token count carries its
    /// usage only once the turn has spent some — the first of a session has `info: null`.
    #[test]
    fn codex_declares_its_fields_and_its_version_comes_from_the_head() {
        let head = json!({"type": "session_meta", "timestamp": "t", "payload": {"cwd": "/w", "cli_version": "0.42.0"}});
        assert_eq!(record_version(&head).as_deref(), Some("0.42.0"));
        assert_eq!(
            record_version(&json!({"type": "event_msg", "payload": {}})),
            None
        );
        let field = |name: &str| COVERAGE_FIELDS.iter().find(|f| f.name == name).unwrap();
        let usage = field("event_msg.token_count.info.last_token_usage");
        let first = json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}});
        let later = json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 1}}}});
        assert!((usage.applies)(&first) && !(usage.present)(&first));
        assert!((usage.applies)(&later) && (usage.present)(&later));
        assert!(!(usage.applies)(&head), "a head is not asked for usage");
        assert!((field("session_meta.cwd").present)(&head));
    }
}
