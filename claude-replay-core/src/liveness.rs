//! **Transcript-tree liveness signals** — agent-neutral file reads that answer "is this
//! session doing anything?", moved down from the `jdi` supervisor (#98 §10) so a consumer
//! that is not the viewer binary (the monitor, a separate repo later) can link them without
//! dragging in clap, ratatui and the whole TUI.
//!
//! Two signals, and they are deliberately BOTH needed (#82): mtime growth misses a session
//! blocked in a long tool call (transcripts are only written when a result *lands*, so a
//! `cargo build` leaves the whole tree untouched while the session is maximally busy), and
//! the in-flight check alone misses ordinary streaming growth between tool calls.

use std::path::Path;

/// The most recent write anywhere in a session's transcript TREE: the root transcript
/// plus every child transcript under its `<stem>/subagents/` dir — the signal that the
/// session is actively working even when the root is quiet (a sub-agent holds the turn).
/// `None` when nothing is readable.
pub fn latest_tree_activity(transcript: &Path) -> Option<std::time::SystemTime> {
    let mut latest = std::fs::metadata(transcript)
        .and_then(|m| m.modified())
        .ok();
    let subagents = transcript
        .parent()
        .zip(claude_replay_engine::source::stem(transcript))
        .map(|(dir, stem)| dir.join(stem).join("subagents"));
    if let Some(entries) = subagents.and_then(|d| std::fs::read_dir(d).ok()) {
        for e in entries.flatten() {
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                latest = Some(latest.map_or(m, |cur| cur.max(m)));
            }
        }
    }
    latest
}

/// How far back the in-flight scan reads. Large enough that a tool call's `tool_use` line is
/// still inside the window when its result lands pages later; bounded so the check is O(1)
/// in transcript size.
const INFLIGHT_TAIL_BYTES: u64 = 262_144;

/// One Codex tool family that can leave a call dangling in the tail: a call record plus the
/// SEPARATE output record that closes it. Both fields are `payload.type` values, matched
/// exactly — never as free substrings, because a tool output can quote a transcript.
///
/// Self-contained record kinds are deliberately absent. The Codex reader also renders
/// `web_search_call` and `image_generation_call` as tool uses (`agents::codex::model`), but
/// those arrive as ONE complete record with no output counterpart — the search results and
/// the image bytes are inside the call record itself. Tracking them here could only ever
/// leave a permanently unmatched id, i.e. a finished session reported busy forever. That is
/// the mirror image of the #82 gap this check exists to close, and the worse half: #82 kills
/// working sessions, this would keep dead ones alive.
struct CodexToolPattern {
    /// `payload.type` of a call record.
    call: &'static str,
    /// `payload.type` of the record that closes it.
    result: &'static str,
    /// Keys that may carry the call identity, in precedence order — the FIRST key present on
    /// the record wins, exactly as the Codex reader's `specialized_call_id` pairs the two
    /// records. Taking every key instead is a bug on real rollouts: a `tool_search_call`
    /// carries both `id` (`tsc_…`) and `call_id` (`call_…`), and only the `call_id` repeats
    /// on the `tool_search_output` (whose own `id` is `tso_…`), so the call's `id` would
    /// dangle for the rest of the session.
    id_keys: &'static [&'static str],
}

const CODEX_TOOL_PATTERNS: &[CodexToolPattern] = &[
    CodexToolPattern {
        call: "function_call",
        result: "function_call_output",
        id_keys: &["call_id"],
    },
    CodexToolPattern {
        call: "custom_tool_call",
        result: "custom_tool_call_output",
        id_keys: &["call_id"],
    },
    CodexToolPattern {
        call: "tool_search_call",
        result: "tool_search_output",
        id_keys: &["call_id", "id"],
    },
];

/// The last [`INFLIGHT_TAIL_BYTES`] of a transcript as whole lines; `None` where it can't be
/// read. The last line may still be one the writer has not finished.
fn whole_lines_tail(transcript: &Path) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    // The JSONL's tail, a compressed rollout's decoded one (#s383).
    let mut f = claude_replay_engine::source::open(transcript).ok()?;
    let len = f.len().unwrap_or(0);
    // One byte before the window, so a window opening exactly on a line's start keeps that line.
    let start = len.saturating_sub(INFLIGHT_TAIL_BYTES + 1);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    // #s365: the window starts at a fixed byte, so its first line is usually the end of a record
    // whose start lies outside it, and nothing can be said about that record: not its type, so
    // the blob filter of the in-flight scan never sees a cut `api-request-blob`, and not its
    // calls' results, which lie before the window. Read as a line, it made a finished `claude -p`
    // worker read `exited-mid-work` (12 of 364 that ended on `end_turn` on aries-black, 6 of 174
    // on hong-devserver, measured 2026-11-05; none of those 174 once the line goes). A real call
    // is lost this way only if its own record reaches past the window, whose `tool_use` head was
    // then outside it already.
    if start > 0 {
        let cut = raw.iter().position(|&b| b == b'\n');
        raw.drain(..cut.map_or(raw.len(), |i| i + 1));
    }
    Some(raw)
}

/// What the client writes after a turn's end while no turn runs (measured on client 2.1.358,
/// aries#s8007): these top-level types, whatever they hold.
const WRITTEN_AT_THE_PROMPT: &[&str] = &[
    "agent-name",
    "api-request-route",
    "atis-latch",
    "bridge-session",
    "cost-state",
    "custom-title",
    "data-flow-incomplete",
    "data-flow-records",
    "derived-from",
    "file-history-snapshot",
    "history-suppression",
    "last-prompt",
    "mode",
    "permission-mode",
    "pr-link",
    "session-owner",
    "tools-used",
];

/// Whether a Claude transcript's tail says the session's **own turn has ended with a background
/// helper still running**, and nothing has started since: the prompt stands, though the client's
/// record reads `busy` and herdr reads `working` (aries#s8007). True only on positive evidence.
/// The tail ends with a whole line; its last main-chain `turn_duration` counts a pending
/// background agent; and every main-chain line after it is one the client writes with no turn
/// running (`WRITTEN_AT_THE_PROMPT`, a `system` `informational` or `bridge_status` line, a
/// queued message put in and taken out again). A sidechain's lines are the helper's and say
/// nothing. Anything else is false: a prompt or a reply, an attachment, a dequeued message, a
/// compaction, a line that doesn't parse, no turn's end in the tail, a file that can't be read.
///
/// It is the transcript's half only. A compaction at the prompt writes nothing until it ends, so
/// the caller reads the screen too.
pub fn turn_ended_beside_helpers(transcript: &Path) -> bool {
    let Some(tail) = whole_lines_tail(transcript) else {
        return false;
    };
    let Some(lines) = tail.strip_suffix(b"\n") else {
        return false;
    };
    // Since the last turn's end that counted a helper, while nothing else has happened: how
    // many queued messages stand.
    let mut standing: Option<u32> = None;
    for line in lines.split(|&b| b == b'\n') {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
            standing = None;
            continue;
        };
        if v.get("isSidechain").and_then(serde_json::Value::as_bool) == Some(true) {
            continue;
        }
        let text = |key: &str| v.get(key).and_then(serde_json::Value::as_str);
        standing = match (text("type"), text("subtype"), standing) {
            (Some("system"), Some("turn_duration"), _) => v
                .get("pendingBackgroundAgentCount")
                .and_then(serde_json::Value::as_u64)
                .filter(|n| *n >= 1)
                .map(|_| 0),
            (Some("system"), Some("informational" | "bridge_status"), queued) => queued,
            (Some("queue-operation"), _, Some(queued)) => match text("operation") {
                Some("enqueue") => Some(queued + 1),
                Some("remove") => Some(queued.saturating_sub(1)),
                _ => None,
            },
            (Some(kind), _, queued) if WRITTEN_AT_THE_PROMPT.contains(&kind) => queued,
            _ => None,
        };
    }
    standing == Some(0)
}

/// Whether the transcript's TAIL holds an **in-flight tool call** — a `tool_use` (Claude)
/// or Codex call with no matching result yet. Mid-tool is BUSY BY CONSTRUCTION even when
/// every file mtime is stale: transcripts are only written when a result LANDS, so during a
/// long `cargo build`/test run the whole tree sits untouched (#82 — the gap in #32's
/// quiet-tree signal that got working sessions SIGKILLed).
///
/// Scans the last `INFLIGHT_TAIL_BYTES` (256 KiB) only; a use whose result predates the window
/// can't appear dangling (uses are collected from within the window, results may close
/// them from anywhere in it) — which holds only for the transcript's own WHOLE records, so a
/// COPY of a call (Claude Code's API-call log, #s329), the client's data-flow ledger naming one
/// (#s652), the client's note that the person declined a call (#s1106) and the line the window's
/// edge cuts (#s365) are never read. Covers sub-agent work too: while a child runs, the parent's spawning
/// `tool_use` is itself unresolved in the ROOT tail. A `call-started` (#s1101) is the call it
/// names, which may not be on disk yet while it runs.
pub fn inflight_tool_in_tail(agent: crate::Agent, transcript: &Path) -> bool {
    !inflight_tools_in_tail(agent, transcript).is_empty()
}

/// One unresolved call from the in-flight scan (#194): its pairing id and the tool's
/// name as the raw record carried it (best-effort — a name the scan cannot see is an
/// empty string, never a reason to drop the pending fact).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InflightTool {
    pub id: String,
    pub name: String,
    /// The client wrote that the call STARTED (#s1101: Claude Code 2.1.349's `call-started`),
    /// which it does only once the call is past the permission gate: it runs, it does not wait
    /// for a person.
    pub started: bool,
}

/// [`inflight_tool_in_tail`], upgraded to say WHICH calls are unresolved — the S2
/// carrier of design/agent-states.md: the consumer joins `name` against the adapter's
/// `tool_is_interactive` (#21) to tell a modal wait from a running tool. Same window,
/// same lossy-decode rationale, same pairing rules as the boolean form. `agent` is the one that wrote
/// the transcript: its adapter says which ids its calls have (`calls_have_any_id`, #s1282).
pub fn inflight_tools_in_tail(agent: crate::Agent, transcript: &Path) -> Vec<InflightTool> {
    let Some(whole) = whole_lines_tail(transcript) else {
        return Vec::new();
    };
    // LOSSY on purpose. A strict decode that meets one bad byte discards the ENTIRE signal and
    // answers "idle", which is the direction that gets a working session reaped (#82): the
    // window's edge did that on 7 of 558 real rollouts (~1.3%) by opening inside a character.
    // That character now goes with the cut line; whatever else is bad costs one replacement
    // char in one field, not the whole check.
    let buf = String::from_utf8_lossy(&whole);
    let any_id = crate::adapter(agent).calls_have_any_id();
    // Insertion-ordered id → name (#194): the order calls were made is the order the
    // consumer wants to report them; a re-seen id keeps its first name.
    let mut uses: Vec<(String, String)> = Vec::new();
    let mut results: std::collections::HashSet<String> = std::collections::HashSet::new();
    // #s1101: the calls the client wrote as started.
    let mut started: std::collections::HashSet<String> = std::collections::HashSet::new();
    fn note_use(uses: &mut Vec<(String, String)>, id: String, name: &str) {
        if !uses.iter().any(|(u, _)| *u == id) {
            uses.push((id, name.to_string()));
        }
    }
    // Field-level extraction: `key":"value"` occurrences on each line. Claude marks calls
    // as `"type":"tool_use"` with `"id":"toolu_…"` and results via `"tool_use_id"`; Codex
    // marks calls with `"type":"<call_type>"` and closes them with matching result records,
    // both carrying one of the id keys (`call_id` or `id`).
    fn field_values<'a>(line: &'a str, key: &str) -> impl Iterator<Item = &'a str> {
        let pat = format!("\"{key}\":\"");
        let mut rest = line;
        let mut out = Vec::new();
        while let Some(i) = rest.find(&pat) {
            let v = &rest[i + pat.len()..];
            if let Some(end) = v.find('"') {
                out.push(&v[..end]);
                rest = &v[end..];
            } else {
                break;
            }
        }
        out.into_iter()
    }
    /// A Codex record's own kind, read from the `payload` envelope it is always serialized
    /// with (`{"type":"response_item","payload":{"type":"…"`). Anchoring here rather than
    /// searching the line keeps a tool output that QUOTES a transcript — this repo's own
    /// sessions do exactly that — from being mistaken for the record it quotes.
    fn codex_payload_type(line: &str) -> Option<&str> {
        const ANCHOR: &str = "\"payload\":{\"type\":\"";
        let rest = &line[line.find(ANCHOR)? + ANCHOR.len()..];
        rest.find('"').map(|end| &rest[..end])
    }
    /// The identity a Codex call and its output are paired by: the first of `keys` present on
    /// the record, mirroring the reader's `specialized_call_id`. `None` when absent or empty —
    /// an id we cannot read is not an id we can wait for.
    fn call_identity(line: &str, keys: &[&str]) -> Option<String> {
        let raw = keys.iter().find_map(|k| field_values(line, k).next())?;
        (!raw.is_empty()).then(|| raw.to_string())
    }
    for line in buf.lines() {
        // #s329: Claude Code's log of its API calls (#s134) is never a call or a result. An
        // `api-request-blob` holds a message as sent, the ids of its calls or results included,
        // and lands on either side of the record it copies (over 270 transcripts on hong-devserver
        // on 2026-11-05: 92% of its calls and 38% of its results after the record, the rest
        // before). A window whose edge fell between a result and a blob after it read the call as
        // running: a finished `claude -p` worker whose process was gone read `exited-mid-work`
        // (11 of 131 that ended on `end_turn` on aries-black over three days, measured
        // 2026-10-30), and a live one could read as a permission wait. Each such line puts its
        // type first.
        // #s652: nor is its data-flow ledger (client 2.1.329), whose call entries carry the
        // call's `tool_use_id`, which read here as its result: 333 of 17,124 call entries on
        // hong-devserver (14 days, 2026-11-22) came before the call's result (331 before the
        // call's own record, 2 while it ran), and the pairing below ignores order, so each of
        // those calls read as answered until it was. The type comes first there too.
        // #s1106: nor is the client's note that the person declined a call (2.1.352,
        // `declined-call`), whose `call.input` nests the call's input unescaped, so a tool whose
        // input quotes a call or a result read as one. Passed by, not read as closing the call it
        // names: its error result came right after it (2 of 2 measured on maunakea, 2026-12-17)
        // and closes it, so the call reads as its own record left it until then.
        if line.starts_with("{\"type\":\"api-request")
            || line.starts_with("{\"type\":\"data-flow-")
            || line.starts_with("{\"type\":\"declined-call\"")
        {
            continue;
        }
        // #s1101: Claude Code 2.1.349 writes `call-started` once a call is past the permission
        // gate, BEFORE the assistant record that carries the call (1,395 of 1,414 measured on
        // maunakea, 2026-12-17), so while the call runs it may be the only sign of it here. It is
        // the call: `toolUseId` its id, `name` its tool, both ahead of `input` on every record
        // measured, so the first of each is the record's own. Its `input` is the call's, nested
        // unescaped, so nothing else on the line is read: a tool whose input quotes a call or a
        // result is neither. Its result closes it as it closes the call's own record.
        if line.starts_with("{\"type\":\"call-started\"") {
            if let Some(id) = field_values(line, "toolUseId")
                .next()
                .filter(|id| !id.is_empty())
            {
                let name = field_values(line, "name").next().unwrap_or("");
                note_use(&mut uses, id.to_string(), name);
                started.insert(id.to_string());
            }
            continue;
        }
        // #s1101 review: a turn END after a started call ends it. The turn cannot have ended with
        // the call running, so a call-started with no result before an end is a call whose result
        // was lost (the process killed and resumed into the same file, a call retried under a new
        // id), and read as running it would hold the session busy at an idle prompt until the
        // window passed it by. The end is an answer whose own `stop_reason` says so, parsed, never
        // a quoted one; the call's own record, written after its `call-started`, stops for
        // `tool_use` and ends nothing. #s1222: it ends a Yield too, which waits for the session's
        // own background work and has no `call-started`: the wait cannot outlast the turn it was
        // made in. Claude's adapter names that call, as the end is read in Claude's format. Any
        // other call record with no `call-started` is left as it was.
        if claude_turn_end(line) {
            let claude = crate::adapter(crate::Agent::CLAUDE);
            results.extend(
                uses.iter()
                    .filter(|(id, name)| {
                        started.contains(id) || claude.tool_waits_on_background(name)
                    })
                    .map(|(id, _)| id.clone()),
            );
        }
        if line.contains("\"type\":\"tool_use\"") {
            // The tool's name rides the same record as its id; take the line's first
            // `name` field as the best-effort label for every use on the line.
            let name = field_values(line, "name").next().unwrap_or("").to_string();
            let mut anthropic = field_values(line, "id")
                .filter(|v| v.starts_with("toolu"))
                .peekable();
            if any_id && anthropic.peek().is_none() {
                for (id, name) in calls_of_another_form(line) {
                    note_use(&mut uses, id, &name);
                }
            }
            for id in anthropic {
                note_use(&mut uses, id.to_string(), &name);
            }
        }
        if line.contains("\"tool_use_id\"") {
            results.extend(field_values(line, "tool_use_id").map(str::to_string));
        }
        let Some(kind) = codex_payload_type(line) else {
            continue;
        };
        for pat in CODEX_TOOL_PATTERNS {
            if kind == pat.call {
                if let Some(id) = call_identity(line, pat.id_keys) {
                    // Codex names function calls; the specialized shapes fall back to
                    // their call type, which is the honest label they have.
                    let name = field_values(line, "name").next().unwrap_or(pat.call);
                    note_use(&mut uses, id, name);
                }
            } else if kind == pat.result {
                results.extend(call_identity(line, pat.id_keys));
            }
        }
    }
    uses.retain(|(id, _)| !results.contains(id));
    uses.into_iter()
        .map(|(id, name)| InflightTool {
            started: started.contains(&id),
            id,
            name,
        })
        .collect()
}

/// The calls of an answer in Claude's format whose ids are not Anthropic's `toolu_…` (#s1282), for an
/// agent whose adapter says so: the id is the model provider's, and Qoder's store holds `call_…` and
/// `fc_…` for all but 44 of 17,370 calls (one machine, 2026-12-26), so by the prefix a Qoder session
/// had no open call, question or plan. Parsed, so the message's own `id`, and a record that only
/// quotes a call, are none.
fn calls_of_another_form(line: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return Vec::new();
    };
    if v.get("type").and_then(serde_json::Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    let text = |block: &serde_json::Value, key: &str| {
        block
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    v.pointer("/message/content")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|block| text(block, "type") == "tool_use")
        .map(|block| (text(block, "id"), text(block, "name")))
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

/// Whether a raw line is a Claude answer that ENDED its turn: an `assistant` record whose own
/// `message.stop_reason` is `end_turn` or `stop_sequence`, as the adapter's `turn_ended` reads it.
/// Parsed, so text that only quotes such a record is none; only a line that names one of the two
/// words is parsed.
fn claude_turn_end(line: &str) -> bool {
    if !(line.contains("\"stop_reason\":\"end_turn\"")
        || line.contains("\"stop_reason\":\"stop_sequence\""))
    {
        return false;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return false;
    };
    v.get("type").and_then(serde_json::Value::as_str) == Some("assistant")
        && matches!(
            v.pointer("/message/stop_reason")
                .and_then(serde_json::Value::as_str),
            Some("end_turn" | "stop_sequence")
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Agent;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cr-liveness-{}-{}", name, std::process::id()))
    }

    fn write_tail(path: &std::path::Path, lines: &str) {
        std::fs::write(path, lines).unwrap();
    }

    /// The scan of a transcript in a format that has nothing to do with whose it is.
    fn inflight_tools_in_tail(transcript: &Path) -> Vec<InflightTool> {
        super::inflight_tools_in_tail(Agent::CLAUDE, transcript)
    }

    fn inflight_tool_in_tail(transcript: &Path) -> bool {
        super::inflight_tool_in_tail(Agent::CLAUDE, transcript)
    }

    /// aries#s8007: a session stands at its prompt beside a helper only on positive evidence.
    #[test]
    fn a_turn_ended_beside_a_helper_is_read_from_the_tail() {
        use serde_json::json;
        let path = fixture("beside-helpers");
        let read = |lines: &[serde_json::Value]| {
            let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
            write_tail(&path, &text);
            turn_ended_beside_helpers(&path)
        };
        let of = |kind: &str| json!({"type": kind});
        let system = |subtype: &str| json!({"type": "system", "subtype": subtype});
        let ended = |pending: u64| json!({"type": "system", "subtype": "turn_duration", "pendingBackgroundAgentCount": pending});
        let queue = |op: &str| json!({"type": "queue-operation", "operation": op});
        let turn = || vec![of("user"), of("assistant"), ended(1)];
        let after = |more: &[serde_json::Value]| {
            let mut lines = turn();
            lines.extend_from_slice(more);
            read(&lines)
        };
        assert!(after(&[]), "the turn's end counting a helper");
        assert!(read(&[ended(3)]), "three helpers");

        // Each line the client writes with no turn running, alone and all together.
        let mut standing: Vec<serde_json::Value> =
            WRITTEN_AT_THE_PROMPT.iter().map(|k| of(k)).collect();
        standing.push(system("informational"));
        standing.push(system("bridge_status"));
        for line in &standing {
            assert!(after(std::slice::from_ref(line)), "{line}");
        }
        assert!(after(&standing));
        assert!(after(&[queue("enqueue"), queue("remove")]));
        assert!(
            after(&[queue("remove"), queue("remove")]),
            "never below zero"
        );
        assert!(!after(&[queue("enqueue")]), "a message stands queued");
        assert!(!after(&[queue("remove"), queue("enqueue")]));
        assert!(!after(&[
            queue("enqueue"),
            queue("enqueue"),
            queue("remove")
        ]));
        assert!(
            !after(&[queue("enqueue"), queue("dequeue")]),
            "a turn starts"
        );
        assert!(!after(&[queue("popAll")]), "an operation not known");
        assert!(!after(&[of("queue-operation")]));

        // Anything else says a turn may run.
        for line in [
            of("user"),
            of("assistant"),
            of("attachment"),
            system("compact_boundary"),
            system("local_command"),
            system("stop_hook_summary"),
            system("api_error"),
            of("system"),
            of("api-request"),
            of("api-request-blob"),
            of("api-request-shape"),
            of("call-started"),
            of("declined-call"),
            of("a-type-of-tomorrow"),
            of("mode-of-tomorrow"),
            json!({"no": "type"}),
            json!([1]),
        ] {
            assert!(!after(std::slice::from_ref(&line)), "{line}");
            assert!(
                !after(&[line.clone(), of("last-prompt")]),
                "{line}, then more"
            );
        }
        // A later turn's end counts afresh.
        assert!(after(&[of("user"), ended(2)]));
        assert!(
            !after(&[of("user"), system("turn_duration")]),
            "no helper left"
        );
        assert!(!after(&[ended(0)]));
        assert!(!read(&[
            json!({"type": "system", "subtype": "turn_duration", "pendingBackgroundAgentCount": "1"})
        ]));
        assert!(!read(&[of("user"), of("assistant")]), "no turn's end");
        assert!(!read(&[]), "an empty transcript");

        // A sidechain's lines are the helper's: they neither start a turn nor end one.
        let side = |mut line: serde_json::Value| {
            line["isSidechain"] = true.into();
            line
        };
        assert!(after(&[side(of("user")), side(of("assistant"))]));
        assert!(!read(&[of("user"), side(ended(1))]));
        assert!(!after(&[json!({"type": "user", "isSidechain": false})]));

        // A line the writer has not finished, and a line that doesn't parse.
        let whole = format!("{}\n", ended(1));
        for tail in [r#"{"type":"user","mess"#, r#"{"type":"last-prompt"}"#] {
            write_tail(&path, &format!("{whole}{tail}"));
            assert!(!turn_ended_beside_helpers(&path), "cut: {tail}");
        }
        write_tail(&path, whole.trim_end());
        assert!(!turn_ended_beside_helpers(&path), "no newline yet");
        for bad in ["not json", ""] {
            write_tail(&path, &format!("{whole}{bad}\n"));
            assert!(!turn_ended_beside_helpers(&path), "unparsed: {bad:?}");
        }

        // The window: a long transcript is read from its tail, and a turn's end before the
        // window is none.
        let filler = format!(
            "{}\n",
            json!({"type": "last-prompt", "text": "x".repeat(1000)})
        );
        let long = filler.repeat(INFLIGHT_TAIL_BYTES as usize / 1000 + 5);
        write_tail(&path, &format!("{long}{whole}{filler}"));
        assert!(turn_ended_beside_helpers(&path));
        write_tail(&path, &format!("{whole}{long}"));
        assert!(!turn_ended_beside_helpers(&path));

        std::fs::remove_file(&path).unwrap();
        assert!(!turn_ended_beside_helpers(&path), "no file");
    }

    /// #s1282: a Qoder call is read whatever form its id has, by the answer that made it: a call quoted in
    /// any other record is none. An agent whose adapter doesn't say so keeps the prefix, and its calls
    /// under other ids stay unread.
    #[test]
    fn a_call_is_read_whatever_form_its_id_has() {
        let path = fixture("other-ids");
        let call = |id: &str, name: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"msg_7","role":"assistant","content":[{{"type":"tool_use","id":"{id}","callId":"c9","name":"{name}","input":{{"name":"inner"}}}}],"stop_reason":"tool_use"}}}}"#
            ) + "\n"
        };
        let result = |id: &str| {
            format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}}}}"#
            ) + "\n"
        };
        // Records that aren't an answer, with a call quoted in them: as a value, and as a block.
        let quoted = concat!(
            r#"{"type":"attachment","attachment":{"type":"tool_use","id":"call_quoted","name":"Bash"}}"#,
            "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_use","id":"call_pasted","name":"Bash"}]}}"#,
        );
        let open_of = |agent: Agent, lines: &str| {
            write_tail(&path, lines);
            super::inflight_tools_in_tail(agent, &path)
                .into_iter()
                .map(|t| (t.id, t.name))
                .collect::<Vec<_>>()
        };
        let open = |lines: String| open_of(Agent::QODER, &lines);
        let (bash, asks) = (
            call("call_1_terns", "Bash"),
            call("fc_2", "AskUserQuestion"),
        );
        let is = |id: &str, name: &str| (id.to_string(), name.to_string());
        assert_eq!(
            open(format!("{bash}{quoted}\n{asks}")),
            [is("call_1_terns", "Bash"), is("fc_2", "AskUserQuestion")]
        );
        assert_eq!(
            open(format!("{bash}{}{asks}", result("call_1_terns"))),
            [is("fc_2", "AskUserQuestion")]
        );
        assert_eq!(open(format!("{asks}{}", result("fc_2"))), []);
        for agent in [Agent::QODERWORK, Agent::QWENWORK, Agent::CLAUDE] {
            for id in ["msg_3", "fc_4", "call_5"] {
                assert_eq!(open_of(agent, &call(id, "Bash")), [], "{agent:?} {id}");
            }
            assert_eq!(
                open_of(agent, &call("toolu_6", "Bash")),
                [is("toolu_6", "Bash")],
                "{agent:?}"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    /// #194: the upgraded scan names what is pending — the S2 carrier the state
    /// derivation joins against `tool_is_interactive`.
    #[test]
    fn inflight_tools_carry_names_in_call_order() {
        let p = fixture("names");
        write_tail(
            &p,
            concat!(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_a","name":"Bash","input":{}}]}}"#,
                "
",
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_b","name":"AskUserQuestion","input":{}}]}}"#,
                "
",
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_a","content":"ok"}]}}"#,
                "
",
            ),
        );
        let pending = inflight_tools_in_tail(&p);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, "toolu_b");
        assert_eq!(pending[0].name, "AskUserQuestion");
    }

    #[test]
    fn claude_tool_use_without_result_is_inflight() {
        let p = fixture("claude-inflight");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"tool_use","id":"toolu_01","name":"bash","input":{}}}
"#,
        );
        assert!(inflight_tool_in_tail(&p));
    }

    #[test]
    fn claude_tool_use_with_result_is_not_inflight() {
        let p = fixture("claude-done");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"tool_use","id":"toolu_02","name":"bash","input":{}}}
{"type":"response_item","payload":{"type":"tool_result","tool_use_id":"toolu_02","content":"ok"}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    /// #s329: the client's copy of a call in its API-call log is not the call. Here the window's
    /// edge has cut away the call's own record and its result, leaving the blob written after
    /// them; a call made after it, with no result, is still in flight.
    #[test]
    fn a_request_log_copy_of_a_call_is_not_inflight() {
        let p = fixture("claude-blob");
        write_tail(
            &p,
            concat!(
                r#"{"type":"api-request-blob","sessionId":"s","hash":"h1","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_old","name":"Bash","input":{}}]}}"#,
                "\n",
                r#"{"type":"api-request","sessionId":"s","id":"q1","keep":2,"tail":["h1"]}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_new","name":"Read","input":{}}]}}"#,
                "\n",
            ),
        );
        let pending = inflight_tools_in_tail(&p);
        assert_eq!(
            pending,
            vec![InflightTool {
                id: "toolu_new".into(),
                name: "Read".into(),
                started: false,
            }]
        );
    }

    /// #s652: a data-flow ledger entry naming a call is not the call's result. Here the entry is
    /// written while the call runs, as 2 of 17,124 were (and 331 more before the call's own
    /// record): the call has no result, so it is still in flight. The ledger line is the tail's
    /// last, as it often is in a live session. Without the pass-by the scan reads it answered.
    #[test]
    fn a_data_flow_entry_naming_a_call_is_not_its_result() {
        let p = fixture("claude-data-flow");
        write_tail(
            &p,
            concat!(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_run","name":"Bash","input":{}}]},"dataFlowOn":true}"#,
                "\n",
                r#"{"type":"data-flow-records","v":1,"sessionId":"s","records":[{"response_id":"msg_1","mark_sent_by":"s"},{"tool_name":"Bash","tool_use_id":"toolu_run"}]}"#,
                "\n",
            ),
        );
        assert_eq!(
            inflight_tools_in_tail(&p),
            vec![InflightTool {
                id: "toolu_run".into(),
                name: "Bash".into(),
                started: false,
            }]
        );
    }

    /// The id and name of each call the scan reads as running.
    fn running(p: &std::path::Path) -> Vec<(String, String)> {
        inflight_tools_in_tail(p)
            .into_iter()
            .map(|t| (t.id, t.name))
            .collect()
    }

    /// #s1101: client 2.1.349 writes `call-started` when a call really starts, past the permission
    /// gate, and BEFORE the assistant record that carries the call (1,395 of 1,414 measured), so
    /// while the call runs it can be the only sign of it in the tail. A started call with no result
    /// is running, and named by its tool; its result closes it; with its own record it is one call.
    #[test]
    fn a_started_call_is_inflight_until_its_result() {
        let started = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:02.057Z","toolUseId":"toolu_cs","name":"Bash","input":{"command":"cargo build","description":"Build"},"promptUuid":"u1","lastRowUuid":"u0"}"#;
        let call = r#"{"type":"assistant","sessionId":"s","timestamp":"2026-12-17T01:00:02.000Z","message":{"content":[{"type":"tool_use","id":"toolu_cs","name":"Bash","input":{"command":"cargo build","description":"Build"}}]}}"#;
        let result = r#"{"type":"user","sessionId":"s","timestamp":"2026-12-17T01:00:09.000Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_cs","content":"ok"}]}}"#;
        let prompt = r#"{"type":"user","sessionId":"s","uuid":"u1","timestamp":"2026-12-17T01:00:00.000Z","message":{"role":"user","content":"build it"}}"#;
        let p = fixture("call-started");
        let bash = vec![("toolu_cs".to_string(), "Bash".to_string())];
        write_tail(&p, &format!("{prompt}\n{started}\n"));
        assert_eq!(running(&p), bash, "the started call alone");
        write_tail(&p, &format!("{prompt}\n{started}\n{call}\n"));
        assert_eq!(running(&p), bash, "with its own record, one call");
        write_tail(&p, &format!("{prompt}\n{started}\n{call}\n{result}\n"));
        assert_eq!(running(&p), vec![], "its result closes it");
    }

    /// #s1101 review: a started call with no result is not in flight once a TURN END follows it
    /// (the process killed and resumed into the same file, the call retried under another id): an
    /// answer whose `stop_reason` is `end_turn` or `stop_sequence`. The call's own record, written
    /// after the `call-started` with `stop_reason` `tool_use`, is no end, and nor is an end
    /// written before the call started, nor a line that only quotes one.
    #[test]
    fn a_turn_end_after_a_started_call_ends_it() {
        let started = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:02.057Z","toolUseId":"toolu_e1","name":"Bash","input":{"command":"cargo build"},"promptUuid":"u1","lastRowUuid":"u0"}"#;
        let call = r#"{"parentUuid":"u1","type":"assistant","sessionId":"s","timestamp":"2026-12-17T01:00:02.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_e1","name":"Bash","input":{"command":"cargo build"}}],"stop_reason":"tool_use"}}"#;
        let earlier_end = r#"{"parentUuid":"u0","type":"assistant","sessionId":"s","timestamp":"2026-12-17T00:59:00.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Done before."}],"stop_reason":"end_turn"}}"#;
        let quoting = r#"{"parentUuid":"a1","type":"user","sessionId":"s","timestamp":"2026-12-17T01:00:03.000Z","message":{"role":"user","content":"see {\"type\":\"assistant\",\"stop_reason\":\"end_turn\"} and \"stop_reason\":\"end_turn\""}}"#;
        let prompt = r#"{"parentUuid":"a1","type":"user","sessionId":"s","timestamp":"2026-12-17T01:05:00.000Z","message":{"role":"user","content":"go on"}}"#;
        let end = r#"{"parentUuid":"u2","type":"assistant","sessionId":"s","timestamp":"2026-12-17T01:05:04.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Done."}],"stop_reason":"end_turn"}}"#;
        let p = fixture("call-started-turn-end");
        let bash = vec![("toolu_e1".to_string(), "Bash".to_string())];
        write_tail(
            &p,
            &format!("{earlier_end}\n{started}\n{call}\n{quoting}\n"),
        );
        assert_eq!(
            running(&p),
            bash,
            "its own record, an earlier end and a quoted one end nothing"
        );
        write_tail(
            &p,
            &format!("{earlier_end}\n{started}\n{call}\n{prompt}\n{end}\n"),
        );
        assert_eq!(running(&p), vec![], "a turn end after it ends it");
        write_tail(&p, &format!("{started}\n{prompt}\n{end}\n"));
        assert_eq!(running(&p), vec![], "with or without the call's own record");
    }

    /// #s1101: a call the client wrote as started is marked so, whether or not its own record is
    /// in the tail yet; a call with no `call-started` (a Read, or a client before 2.1.349) is not.
    #[test]
    fn a_started_call_is_marked_started() {
        let started = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:02.057Z","toolUseId":"toolu_m1","name":"Bash","input":{"command":"cargo build"},"promptUuid":"u1","lastRowUuid":"u0"}"#;
        let call = r#"{"type":"assistant","sessionId":"s","timestamp":"2026-12-17T01:00:02.000Z","message":{"content":[{"type":"tool_use","id":"toolu_m1","name":"Bash","input":{"command":"cargo build"}}]}}"#;
        let read = r#"{"type":"assistant","sessionId":"s","timestamp":"2026-12-17T01:00:02.000Z","message":{"content":[{"type":"tool_use","id":"toolu_m2","name":"Read","input":{"file_path":"/x"}}]}}"#;
        let p = fixture("call-started-mark");
        write_tail(&p, &format!("{started}\n{call}\n{read}\n"));
        assert_eq!(
            inflight_tools_in_tail(&p),
            vec![
                InflightTool {
                    id: "toolu_m1".into(),
                    name: "Bash".into(),
                    started: true,
                },
                InflightTool {
                    id: "toolu_m2".into(),
                    name: "Read".into(),
                    started: false,
                },
            ],
            "the started Bash, and a Read the client writes no start for"
        );
    }

    /// #s1101: a started call's `input` is the call's input, a JSON object nested unescaped; a tool
    /// whose input quotes a call or a result (an MCP tool's may; the measured ones take strings)
    /// is neither. Only the record's own id and tool are read.
    #[test]
    fn a_started_call_s_input_is_never_a_call_or_a_result() {
        let started = r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:02.057Z","toolUseId":"toolu_cs2","name":"mcp__notes__post","input":{"quoted":[{"type":"tool_use","id":"toolu_quoted","name":"Quoted"},{"type":"tool_result","tool_use_id":"toolu_cs2"}]},"promptUuid":"u1","lastRowUuid":"u0"}"#;
        let p = fixture("call-started-input");
        write_tail(&p, &format!("{started}\n"));
        assert_eq!(
            running(&p),
            vec![("toolu_cs2".to_string(), "mcp__notes__post".to_string())]
        );
    }

    /// #s1222: a turn end closes a Yield with no result as it closes a started call, since a wait
    /// cannot outlast the turn it was made in. A Yield made after the end is open, and so is a
    /// Bash with no `call-started` made before it, which the end leaves as it was.
    #[test]
    fn a_turn_end_after_a_yield_ends_it() {
        let call = |id: &str, name: &str| {
            format!(
                r#"{{"type":"assistant","sessionId":"s","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{{}}}}]}}}}"#
            )
        };
        let end = r#"{"type":"assistant","sessionId":"s","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Forty terns."}]}}"#;
        let lost = call("toolu_lost", "Yield");
        let named = |p: &Path| -> Vec<String> {
            inflight_tools_in_tail(p)
                .into_iter()
                .map(|t| t.id)
                .collect()
        };
        let p = fixture("yield-ended");
        write_tail(&p, &format!("{lost}\n"));
        assert_eq!(named(&p), ["toolu_lost"], "its turn is still open");
        write_tail(&p, &format!("{lost}\n{end}\n"));
        assert_eq!(named(&p), Vec::<String>::new(), "the end closes it");
        let live = call("toolu_live", "Yield");
        write_tail(&p, &format!("{lost}\n{end}\n{live}\n"));
        assert_eq!(named(&p), ["toolu_live"], "a wait of the next turn");
        let bash = call("toolu_bash", "Bash");
        write_tail(&p, &format!("{bash}\n{lost}\n{end}\n"));
        assert_eq!(named(&p), ["toolu_bash"], "a call not started is left");
    }

    /// #s1106: client 2.1.352 writes `declined-call` when the person answers No to a permission
    /// prompt, right before the call's error result. Its `call.input` nests the declined call's
    /// input unescaped, so a tool whose input quotes a call or a result is neither: alone in the
    /// tail, the line names nothing running. The scan passes it by, and so the call it names
    /// stays as its own record left it, waiting, until the error result closes it (2 of 2
    /// measured followed at once).
    #[test]
    fn a_declined_call_is_neither_a_call_nor_a_result() {
        let quoting = r#"{"type":"declined-call","sessionId":"s","call":{"id":"toolu_dc2","name":"mcp__notes__post","fromHost":false,"madeElsewhere":false,"at":"2026-12-17T01:00:07.000Z","input":{"quoted":[{"type":"tool_use","id":"toolu_quoted","name":"Quoted"},{"type":"tool_result","tool_use_id":"toolu_dc2"}]},"message":"The person declined this call.","markers":[]}}"#;
        let p = fixture("declined-call-input");
        write_tail(&p, &format!("{quoting}\n"));
        assert_eq!(running(&p), Vec::new(), "the quoted call is no call");
        let call = r#"{"type":"assistant","sessionId":"s","timestamp":"2026-12-17T01:00:02.000Z","message":{"content":[{"type":"tool_use","id":"toolu_dc","name":"Bash","input":{"command":"rm -r build","description":"Remove the build"}}],"stop_reason":"tool_use"}}"#;
        let declined = r#"{"type":"declined-call","sessionId":"s","call":{"id":"toolu_dc","name":"Bash","fromHost":false,"madeElsewhere":false,"at":"2026-12-17T01:00:07.000Z","input":{"command":"rm -r build","description":"Remove the build"},"message":"The person declined this call.","markers":[]}}"#;
        let result = r#"{"type":"user","sessionId":"s","timestamp":"2026-12-17T01:00:07.010Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_dc","content":"The person declined this call.","is_error":true}]}}"#;
        let p = fixture("declined-call");
        write_tail(&p, &format!("{call}\n{declined}\n"));
        assert_eq!(
            inflight_tools_in_tail(&p),
            vec![InflightTool {
                id: "toolu_dc".into(),
                name: "Bash".into(),
                started: false,
            }],
            "the call as its own record left it"
        );
        write_tail(&p, &format!("{call}\n{declined}\n{result}\n"));
        assert_eq!(running(&p), Vec::new(), "its error result closes it");
    }

    #[test]
    fn codex_function_call_without_output_is_inflight() {
        let p = fixture("codex-func");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"function_call","call_id":"fc-1","name":"bash","arguments":{}}}
"#,
        );
        assert!(inflight_tool_in_tail(&p));
    }

    #[test]
    fn codex_function_call_with_output_is_not_inflight() {
        let p = fixture("codex-func-done");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"function_call","call_id":"fc-2","name":"bash","arguments":{}}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"fc-2","output":"ok"}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    #[test]
    fn codex_custom_tool_call_is_tracked() {
        let p = fixture("codex-custom");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","call_id":"ct-1","name":"Read","arguments":{}}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"ct-1","output":"hi"}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    #[test]
    fn codex_tool_search_call_is_closed_by_its_call_id_not_its_own_id() {
        // Shape taken verbatim from a real rollout: the call carries BOTH `id` ("tsc_…") and
        // `call_id`, the output repeats only the `call_id` and has its own `id` ("tso_…").
        // Pairing on every id key would leave "tsc_…" dangling for the rest of the session.
        let p = fixture("codex-search");
        write_tail(
            &p,
            r#"{"timestamp":"2026-07-30T07:59:07.943Z","type":"response_item","payload":{"type":"tool_search_call","id":"tsc_057945","call_id":"call_Pfd96J","status":"completed","execution":"client","arguments":{"query":"board api"}}}
{"timestamp":"2026-07-30T07:59:08.001Z","type":"response_item","payload":{"type":"tool_search_output","id":"tso_019fb208","call_id":"call_Pfd96J","status":"completed","execution":"client","tools":[]}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    #[test]
    fn codex_tool_search_call_dangling_is_inflight() {
        let p = fixture("codex-search-open");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"tool_search_call","id":"tsc_open","call_id":"call_open","status":"completed","arguments":{}}}
"#,
        );
        assert!(inflight_tool_in_tail(&p));
    }

    #[test]
    fn codex_self_contained_records_are_never_inflight() {
        // `web_search_call` and `image_generation_call` carry their own results and have no
        // output record to wait for, so they must not enter the dangling set at all —
        // otherwise every session that ever searched the web would read as busy forever.
        let p = fixture("codex-self-contained");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"web_search_call","id":"ws_1","status":"completed","action":{"type":"search","query":"rust"}}}
{"type":"response_item","payload":{"type":"image_generation_call","id":"ig_1","revised_prompt":"crab","result":null}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    #[test]
    fn a_tool_output_quoting_a_call_record_still_closes_it() {
        // Transcripts of work ON this repo embed transcript text in tool output. The record's
        // kind therefore has to come from its own `payload` envelope, not from a substring
        // search that the quoted text can satisfy.
        let p = fixture("codex-quoted");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"function_call","call_id":"fc-3","name":"bash","arguments":{}}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"fc-3","output":"grep hit: {\"type\":\"function_call\",\"call_id\":\"fc-9\"}"}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    #[test]
    fn only_unmatched_calls_count_as_inflight() {
        let p = fixture("codex-mixed");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"function_call","call_id":"done-1","name":"a"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"done-1","output":"ok"}}
{"type":"response_item","payload":{"type":"function_call","call_id":"open-1","name":"b"}}
"#,
        );
        assert!(inflight_tool_in_tail(&p));
    }

    #[test]
    fn empty_call_ids_are_ignored() {
        let p = fixture("codex-empty-id");
        write_tail(
            &p,
            r#"{"type":"response_item","payload":{"type":"function_call","call_id":"","name":"a"}}
"#,
        );
        assert!(!inflight_tool_in_tail(&p));
    }

    #[test]
    fn missing_file_is_not_inflight() {
        let p = fixture("missing");
        assert!(!inflight_tool_in_tail(&p));
    }

    /// The window opens at a FIXED byte offset, so on any non-ASCII transcript it can open in
    /// the middle of a character — the first bytes are then an invalid UTF-8 fragment. Decoding
    /// strictly used to throw the whole tail away and report "idle", hiding a live tool call;
    /// measured on 7 of 558 real rollouts. The split character must cost nothing but itself.
    #[test]
    fn a_window_opening_mid_character_still_sees_the_dangling_call() {
        let p = fixture("split-char");
        let call = br#"{"type":"response_item","payload":{"type":"custom_tool_call","call_id":"ct-split","name":"Read"}}
"#;
        let mut bytes = br#"{"text":""#.to_vec();
        bytes.extend_from_slice("语".as_bytes());
        // Sized so the window opens on the character's last byte.
        let rest = br#"","cwd":"/x"}
"#;
        let keep = INFLIGHT_TAIL_BYTES as usize - rest.len() - call.len();
        bytes.extend_from_slice(&vec![b'x'; keep - 1]);
        bytes.extend_from_slice(rest);
        bytes.extend_from_slice(call);
        std::fs::write(&p, &bytes).unwrap();
        let edge = bytes.len() - INFLIGHT_TAIL_BYTES as usize;
        assert_eq!(
            bytes[edge] & 0xC0,
            0x80,
            "the edge must open inside the character"
        );
        assert_eq!(
            inflight_tools_in_tail(&p),
            vec![InflightTool {
                id: "ct-split".into(),
                name: "Read".into(),
                started: false,
            }]
        );
    }

    /// A blob padded so its head lies before the window and its ids inside it, then `after`, then
    /// filler text to bring the window's edge inside the blob's padding.
    fn cut_blob(after: &str) -> String {
        let head = format!(
            r#"{{"type":"api-request-blob","sessionId":"s","hash":"h1","message":{{"role":"user","content":[{{"type":"text","text":"{}"}},"#,
            "x".repeat(1_000)
        );
        let ids = r#"{"type":"tool_use","id":"toolu_cut","name":"Bash","input":{}}]}}"#;
        let filler = r#"{"type":"user","message":{"content":"FILL"}}"#;
        let room = INFLIGHT_TAIL_BYTES as usize - 500 - ids.len() - after.len() - filler.len();
        let filler = filler.replace("FILL", &"y".repeat(room));
        let text = format!("{head}{ids}\n{filler}\n{after}");
        let edge = text.len() - INFLIGHT_TAIL_BYTES as usize;
        assert!(
            edge > 0 && edge < head.len(),
            "the edge must fall in the blob"
        );
        assert!(
            text.find("toolu_cut").unwrap() > edge,
            "the ids must lie inside"
        );
        text
    }

    /// #s365: where the window's edge cuts a blob, its head is out of sight, so the blob filter
    /// cannot know it. The cut piece's ids are no calls; a real one after it still is.
    #[test]
    fn a_call_on_the_line_the_window_cuts_is_not_inflight() {
        let p = fixture("cut-blob");
        write_tail(&p, &cut_blob(""));
        assert_eq!(inflight_tools_in_tail(&p), vec![]);
        write_tail(
            &p,
            &cut_blob(concat!(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_live","name":"Read","input":{}}]}}"#,
                "\n",
            )),
        );
        assert_eq!(
            inflight_tools_in_tail(&p),
            vec![InflightTool {
                id: "toolu_live".into(),
                name: "Read".into(),
                started: false,
            }]
        );
    }

    /// The first line goes only when it is cut: a window opening exactly on a line's start keeps
    /// the line, and one byte further on it does not.
    #[test]
    fn a_window_opening_on_a_line_s_start_keeps_that_line() {
        let call = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_edge","name":"Bash","input":{}}]}}"#,
            "\n",
        );
        let filler = format!(
            "{}\n",
            "z".repeat(INFLIGHT_TAIL_BYTES as usize - call.len() - 1)
        );
        let p = fixture("line-start");
        write_tail(&p, &format!("before\n{call}{filler}"));
        assert!(inflight_tool_in_tail(&p), "a whole first line is read");
        write_tail(&p, &format!("before\n{call}{filler}z"));
        assert!(!inflight_tool_in_tail(&p), "a cut one is not");
    }

    /// One record longer than the window leaves no whole line to read.
    #[test]
    fn a_window_inside_one_line_reads_nothing() {
        let p = fixture("one-line");
        let tail = r#"{"type":"tool_use","id":"toolu_tail","name":"Bash","input":{}}"#;
        write_tail(
            &p,
            &format!("{}{tail}", "x".repeat(INFLIGHT_TAIL_BYTES as usize)),
        );
        assert_eq!(inflight_tools_in_tail(&p), vec![]);
    }
}
