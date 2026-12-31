//! Shared viewer TEXT formatters — the plain-string summaries the TUI renderer and the
//! HTML exporter both need (spawn chips, activity/turn summaries, tool display names, edit
//! summaries, …). Pure text over `crate::model::{Block, SubAgent}`; no ratatui/theme.

use crate::model::{
    Block, CompactCause, CompactTrigger, KeptMessages, SubAgent, ToolDuration, ToolExecution,
    ToolStatus,
};

/// The line that ends an opened compaction divider (#s1469): `Kept beside the summary: 5
/// messages, 2 replies, 5 tool calls`, a count of 0 left out; `None` when all are 0. Shared by the
/// TUI and the HTML emitter, so `--dump` and both pages say the same thing.
pub fn kept_line(kept: KeptMessages) -> Option<String> {
    let count = |n: u32, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let parts: Vec<String> = [
        count(kept.messages, "message", "messages"),
        count(kept.replies, "reply", "replies"),
        count(kept.calls, "tool call", "tool calls"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| format!("Kept beside the summary: {}", parts.join(", ")))
}

/// The compaction divider's one-line text — `context compacted · auto · 725k → 7.0k` (#108),
/// and with its cause where the client named one, `context compacted · auto · while away ·
/// 725k → 7.0k` (#s828). Shared so the TUI rule, the HTML divider, and `--dump` say the same
/// thing; each surface adds its own decoration (the TUI's `──` rule, the HTML's hairline).
pub fn compaction_summary(
    trigger: CompactTrigger,
    cause: Option<CompactCause>,
    pre_tokens: u64,
    post_tokens: u64,
) -> String {
    let why = cause
        .map(|c| format!(" · {}", c.phrase()))
        .unwrap_or_default();
    // Sizes only when the transcript recorded them — a boundary with no token figures still
    // deserves its divider, and `0 → 0` would be a claim the record never made.
    if pre_tokens == 0 && post_tokens == 0 {
        return format!("context compacted · {trigger}{why}");
    }
    format!(
        "context compacted · {trigger}{why} · {} → {}",
        crate::metrics::human_tokens(pre_tokens),
        crate::metrics::human_tokens(post_tokens),
    )
}

/// Direct tool calls in a sub-agent's child transcript (activity tools absorbed into a
/// `Thinking` turn are counted too, since grouping folds Bash/Read/… into it).
pub fn tool_count(sa: &SubAgent) -> usize {
    sa.blocks
        .iter()
        .map(|b| match b {
            Block::ToolUse { .. } | Block::SubAgent(_) => 1,
            Block::Thinking { tools, .. } => crate::model::run_calls(tools),
            _ => 0,
        })
        .sum()
}

/// The collapsed spawn's chip: `<N> tools · launched` (or just `launched`). An ASYNC
/// spawn is the *launch* event and always reads "launched" — its terminal status shows
/// on the separate `AgentDone` completion event. A SYNCHRONOUS spawn (the inline
/// `result` is right here, and no completion event will ever follow — QoderWork's
/// `agent-result` shape, #95) shows its terminal verb instead: `<N> tools · done`. A call that
/// failed reads `failed`, with an error to show or with a blank one (#s1412): a spawn is Failed by its
/// own result line alone, never by the end of an agent that began, which stands on its `AgentDone`.
pub fn spawn_chip(sa: &SubAgent) -> String {
    use crate::model::AgentStatus;
    let state = match sa.status {
        AgentStatus::Failed => "failed",
        _ if sa.result.is_none() => "launched",
        AgentStatus::Completed => "done",
        AgentStatus::Killed => "killed",
        AgentStatus::Stopped => "stopped",
        _ => "launched",
    };
    let tools = tool_count(sa);
    if tools > 0 {
        format!(
            "{tools} tool{} · {state}",
            if tools == 1 { "" } else { "s" }
        )
    } else {
        state.to_string()
    }
}

/// Claude Code shows only the first `WRITE_PREVIEW` lines of a file write, then a
/// `… +N lines` marker (the full content isn't dumped into the transcript view).
pub const WRITE_PREVIEW: usize = 10;

/// Why an edit may not have changed what its diff shows (#s22): the call FAILED, the reader
/// REJECTED it, or the person STOPPED it while it ran (#s954), when it may have run in part. A
/// not-applied edit used to read exactly like an applied one — its diff and
/// `Added 1 line, removed 1 line` — with only a chip on its head to say otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotApplied {
    /// `Error: <the client's reason>` — drawn INSTEAD of the diff, as Claude Code draws it: the
    /// change never happened, and what it would have been is not what the reader needs.
    Failed(String),
    /// `User rejected update to <file>` — drawn ABOVE the proposed diff, as Claude Code draws it:
    /// the reader saw it and said no, and what they said no to is the point.
    Rejected(String),
    /// [`STOPPED_WHILE_IT_RAN`] — drawn ABOVE the diff, as a rejection is (#s954): the person
    /// stopped the call while it ran (Cancelled, #s949), so it may have run in part, and what it
    /// was changing is what the reader needs to see.
    Stopped(String),
}

impl NotApplied {
    /// The words drawn above the change (its diff, or a fresh write's preview) when the change is
    /// still shown: a rejected call's and a stopped one's. `None` for a failed or blocked call,
    /// whose reason is drawn in place of the change.
    pub fn above_the_change(&self) -> Option<&str> {
        match self {
            NotApplied::Rejected(said) | NotApplied::Stopped(said) => Some(said),
            NotApplied::Failed(_) => None,
        }
    }
}

/// What an edit the person stopped while it ran says above its diff (#s954). It may have run in
/// part, so it claims neither the change nor its absence.
pub const STOPPED_WHILE_IT_RAN: &str = "Stopped while it ran; may be partly applied";

/// What a stopped edit says when its record does not say whether it was stopped before it ran or
/// while it ran (`ToolExecution::stop_timing_unknown`, #s956: Antigravity's CANCELED step; #s1114:
/// a Claude Code call whose session ended before its result was recorded). It may have run in
/// part, and it claims no more than that.
pub const STOPPED_MAYBE_PARTLY: &str = "Stopped; may be partly applied";

/// What a file-changing call says in place of its summary when it changed nothing, or may not
/// have changed all it meant to (stopped while it ran) — `None` when it was applied, or recorded
/// no outcome. `reason` is the result text the adapter kept for a failed edit (Claude's
/// `<tool_use_error>`, a patch Codex rejected).
pub fn not_applied(
    name: &str,
    target: &str,
    overwrite: bool,
    execution: Option<&ToolExecution>,
    reason: Option<&str>,
) -> Option<NotApplied> {
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    match execution.and_then(|e| e.status)? {
        ToolStatus::Declined => {
            let verb = if matches!(name, "Write" | "NotebookEdit") && !overwrite {
                "write"
            } else {
                "update"
            };
            Some(NotApplied::Rejected(format!(
                "User rejected {verb} to {target}"
            )))
        }
        // #s954: stopped while it ran (Claude's `toolCallEnded` "stopped_during_run"): it may have
        // run in part, so it keeps its diff under words saying so. An Antigravity step CANCELED
        // does not say whether before or during (#s956), so it says only that it was stopped. Any
        // result text kept is not added: a Claude edit whose result is the refusal sentence keeps
        // none (its words say the change was NOT written, the claim this replaces), and what one
        // may keep (another error text, Antigravity's "Step was canceled") would only repeat or
        // contradict these words.
        ToolStatus::Cancelled => Some(NotApplied::Stopped(
            if execution.is_some_and(|e| e.stop_timing_unknown) {
                STOPPED_MAYBE_PARTLY
            } else {
                STOPPED_WHILE_IT_RAN
            }
            .to_string(),
        )),
        ToolStatus::Failed => Some(NotApplied::Failed(match reason {
            Some(r) if r.starts_with("Error") => r.to_string(),
            Some(r) => format!("Error: {r}"),
            None => "Error: not applied".to_string(),
        })),
        // #s600: a hook or a rule stopped it, so its reason is no error of the call's: the
        // client's own words, which name the hook or the rule, drawn as they are.
        ToolStatus::Blocked => Some(NotApplied::Failed(
            reason.map_or_else(|| "Blocked: not applied".to_string(), str::to_string),
        )),
        ToolStatus::Completed | ToolStatus::Unknown => None,
    }
}

/// `Added N lines[, removed M lines]` (singular/plural; "removed" omitted at 0) —
/// the Edit/MultiEdit result summary, matching Claude Code.
pub fn edit_summary(adds: usize, dels: usize) -> String {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let a = format!("Added {adds} line{}", plural(adds));
    if dels == 0 {
        a
    } else {
        format!("{a}, removed {dels} line{}", plural(dels))
    }
}

/// The same, for ONE FILE of a Bash command's edit diff (#263). A Bash call's header names the
/// COMMAND, so the file has to name itself: `CHANGELOG.md · Added 3 lines, removed 2 lines`. A
/// file the transcript named but recorded no hunks for — a tarball, or one past the five-file
/// cap `bashEditDiff` applies — says only that it changed, because that is all that is known.
pub fn file_edit_summary(file: &str, adds: usize, dels: usize) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    if adds == 0 && dels == 0 {
        format!("{name} · changed")
    } else {
        format!("{name} · {}", edit_summary(adds, dels))
    }
}

/// How many names [`removed_files_note`] spells out before it counts the rest.
pub const REMOVED_FILES_SHOWN: usize = 10;

/// #s155: the chip an Artifact publish wears when it removed files from the artifact, in a
/// change's own words: `−4 files`, `−1 file`.
pub fn removed_files_chip(n: usize) -> String {
    format!("−{n} file{}", if n == 1 { "" } else { "s" })
}

/// #s155: the files an Artifact publish removed, for the terminal and the pages alike —
/// `Removed from the artifact: data/a.json, data/b.json`. Each path as the result recorded it,
/// relative to the artifact, since two removed files may share a name; past
/// [`REMOVED_FILES_SHOWN`] the rest are counted (`… and 3 more`).
pub fn removed_files_note(files: &[String]) -> String {
    let shown = files
        .iter()
        .take(REMOVED_FILES_SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match files.len().saturating_sub(REMOVED_FILES_SHOWN) {
        0 => format!("Removed from the artifact: {shown}"),
        rest => format!("Removed from the artifact: {shown} and {rest} more"),
    }
}

/// What stands over the warning a refused call's permission prompt showed (#s1397,
/// `ToolUse::prompt_warning`), on every surface that draws one: whose words they are, so they never
/// read as the person's or as the call's output.
pub const PROMPT_WARNING_LABEL: &str = "The permission prompt showed this warning:";

/// The warning a refused call's permission prompt showed, whole, under [`PROMPT_WARNING_LABEL`]
/// (#s1397): one text of several lines, for the terminal and the pages alike.
pub fn prompt_warning_note(warning: &str) -> String {
    format!("{PROMPT_WARNING_LABEL}\n{warning}")
}

/// #s182: what an Artifact edit's card says when its result applied FEWER edits than the call
/// sent — `Applied 1 of 3 edits` — for the terminal and the pages alike. `None` when they agree,
/// when nothing was sent, or when the result gave no count: the card then says nothing extra, and
/// it never claims an edit the result does not count.
pub fn edits_applied_note(applied: Option<usize>, sent: usize) -> Option<String> {
    let applied = applied?;
    (applied < sent).then(|| {
        format!(
            "Applied {applied} of {sent} edit{}",
            if sent == 1 { "" } else { "s" }
        )
    })
}

/// #s83: a SendMessage receipt as the reader should see it, for the terminal and the pages alike.
/// The client writes it as the JSON of its result (`{"success":true,"message":"…","msg_id":"…"}`),
/// whose `message` is the sentence that says where the message went ("… in that session's inbox,
/// not yet read", or "No agent named 'x' is reachable"); a receipt that is not that JSON is kept
/// as it is.
///
/// #s456: a SendMessage that resumed a sub-agent and waited for its report has the receipt as its
/// first line and the report after it ([`send_reply`]). The receipt is then only its first
/// sentence ("Resumed agent."): the rest tells the agent where to find the report ("follows this
/// JSON, framed by the harness"), and the card draws the report itself. Only a receipt that says
/// so is read that way: any other receipt with lines after it is kept whole, as before.
pub fn send_receipt(out: &str) -> String {
    if let Some(m) = reply_receipt(out) {
        return match m.split_once(". ") {
            Some((first, _)) => format!("{first}."),
            None => m,
        };
    }
    receipt_message(out.trim()).unwrap_or_else(|| out.trim().to_string())
}

/// #s456: the reply a SendMessage brought back — the resumed sub-agent's report, which the adapter
/// puts after the receipt's line in place of the frame the model was sent — or `None` for a
/// receipt alone.
pub fn send_reply(out: &str) -> Option<&str> {
    reply_receipt(out)?;
    let (_, rest) = out.trim_start().split_once('\n')?;
    Some(rest.trim_start_matches('\n'))
}

/// The receipt sentence of a result whose first line is the receipt's JSON, saying the report
/// follows it, and that goes on after it (#s456). A receipt read by its shape alone would cut any
/// receipt with a hint line under it to its first sentence (the #s456 review).
fn reply_receipt(out: &str) -> Option<String> {
    const FOLLOWS: &str = "follows this JSON";
    let (first, rest) = out.trim_start().split_once('\n')?;
    if rest.trim().is_empty() {
        return None;
    }
    receipt_message(first.trim()).filter(|m| m.contains(FOLLOWS))
}

/// The `message` of a receipt's JSON, when the text is that JSON and the message says something.
fn receipt_message(json: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| {
            v.get("message")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .filter(|m| !m.trim().is_empty())
}

/// #s355: a SendMessage head as the reader should see it, for the terminal and the pages alike: who
/// it went to, then its summary — `→ hd-agentdev · where the write-up lives`. The fold has already
/// put the sender's name in place of an address a peer message came from; an address it could not
/// name is shortened to what it is. With no summary the call's target IS its `to`, so the head is
/// the recipient alone.
pub fn send_head(target: &str, sent_to: &str) -> String {
    let who = recipient_label(sent_to);
    let rest = target.trim();
    if rest.is_empty() || rest == sent_to.trim() {
        format!("→ {who}")
    } else {
        format!("→ {who} · {rest}")
    }
}

/// #s355: an address no peer message named, shortened to what it is: a session on this machine by
/// its process id (`uds:/tmp/cc-socks/16988.sock` → `local session 16988`), a bridged one by the
/// start of its id (`bridge:session_011PWPuN…` → `remote session 011PWPuN`). A name stays a name.
pub fn recipient_label(to: &str) -> String {
    let to = to.trim();
    if let Some(path) = to.strip_prefix("uds:") {
        let file = path.rsplit('/').next().unwrap_or(path);
        let stem = file.strip_suffix(".sock").unwrap_or(file);
        if !stem.is_empty() && stem.chars().all(|c| c.is_ascii_digit()) {
            return format!("local session {stem}");
        }
        return format!("local session {file}");
    }
    if let Some(id) = to.strip_prefix("bridge:") {
        let id = id.strip_prefix("session_").unwrap_or(id);
        let short: String = id.chars().take(8).collect();
        return format!("remote session {short}");
    }
    to.to_string()
}

/// The display name Claude Code shows for a tool — it labels Edit/MultiEdit as
/// `Update`; everything else keeps its tool name.
pub fn display_name(name: &str) -> &str {
    match name {
        "Edit" | "MultiEdit" => "Update",
        other => other,
    }
}

/// Compact status/duration text shared by the terminal and HTML tool headers.
pub fn tool_execution_summary(execution: &ToolExecution) -> String {
    let mut parts = Vec::new();
    if let Some(exit_code) = execution.exit_code {
        parts.push(format!("exit {exit_code}"));
    } else if let Some(status) = execution.status {
        parts.push(
            match status {
                // A bare success badge on every Claude tool is noise; exit code or duration
                // still renders when present. Failures remain meaningful without either.
                ToolStatus::Completed => "",
                ToolStatus::Failed => "failed",
                ToolStatus::Declined => "declined",
                ToolStatus::Blocked => "blocked",
                ToolStatus::Cancelled => "cancelled",
                ToolStatus::Unknown => "finished",
            }
            .to_string(),
        );
        parts.retain(|part| !part.is_empty());
    }
    if let Some(duration) = execution.duration {
        parts.push(format_tool_duration(duration));
    }
    parts.join(" · ")
}

/// The note beside a call's time saying how long it waited before it ran (#s1107, Hong's choice
/// on #s1102), "waited 1.60s" in the time's own words, for a wait of a second or more; `None`
/// under a second or with no wait. Shared by the pages and the TUI, so the threshold is one.
pub fn tool_wait_note(execution: &ToolExecution) -> Option<String> {
    execution
        .wait
        .filter(|w| w.secs >= 1)
        .map(|w| format!("waited {}", format_tool_duration(w)))
}

/// Said beside the time of a call that a hook allowed at its permission prompt, in place of the
/// person (#s1398, Hong's choice on #s1400).
pub const ALLOWED_BY_HOOK: &str = "allowed by a hook";

/// The muted notes beside a call's time, in the order a narrow head keeps them: that a hook allowed
/// it (#s1398), the rarer, then how long it waited ([`tool_wait_note`]). Shared by the pages and
/// the TUI, so the words and their order are one.
pub fn tool_notes(execution: &ToolExecution) -> Vec<String> {
    let hook = execution
        .allowed_by_hook
        .then(|| ALLOWED_BY_HOOK.to_string());
    hook.into_iter().chain(tool_wait_note(execution)).collect()
}

/// Whether the structural outcome should use failure presentation.
///
/// A recorded Completed wins over a non-zero exit (#s126): Qwenwork marks an exit it does not call
/// a failure (a grep's exit 1, "No matches found") and the adapter records it Completed, so the
/// head reads `exit 1` without failure presentation. Codex records an exit code beside its own
/// status, and on 2026-10-16 every Codex command on aries-black agreed with the exit (943
/// completed, all exit 0; 70 failed, all non-zero), so no Codex head changes.
pub fn tool_execution_failed(execution: &ToolExecution) -> bool {
    match execution.status {
        Some(
            ToolStatus::Failed | ToolStatus::Declined | ToolStatus::Blocked | ToolStatus::Cancelled,
        ) => true,
        Some(ToolStatus::Completed) => false,
        _ => execution.exit_code.is_some_and(|code| code != 0),
    }
}

fn format_tool_duration(duration: ToolDuration) -> String {
    if duration.secs >= 60 {
        return format!("{}m {}s", duration.secs / 60, duration.secs % 60);
    }
    if duration.secs > 0 {
        let centis = duration.nanos / 10_000_000;
        return if centis == 0 {
            format!("{}s", duration.secs)
        } else {
            format!("{}.{centis:02}s", duration.secs)
        };
    }
    let millis = duration.nanos / 1_000_000;
    if millis > 0 {
        return format!("{millis}ms");
    }
    let micros = duration.nanos / 1_000;
    if micros > 0 {
        return format!("{micros}µs");
    }
    format!("{}ns", duration.nanos)
}

// The span-summarization vocabulary lives in the CORE since #68 (see the #58 study:
// `design/fold-coalesce-summarize-extensibility.md`) — re-exported here so both
// frontends keep importing one place.
pub use crate::summary::{thinking_summary, turn_summary};

/// A Write/NotebookEdit's body: the first non-empty *new-side* text across its diffs (the
/// transcript records a Write as a diff whose new side is the whole file). Shared so the TUI
/// and HTML agree on which diff supplies the content.
pub fn write_content(diffs: &[(String, String)]) -> &str {
    diffs
        .iter()
        .map(|(_, n)| n.as_str())
        .find(|n| !n.is_empty())
        .unwrap_or("")
}

/// The lines a call ADDED and REMOVED, when it changed a file — `None` for every other call, and
/// for an edit that changed nothing (failed, rejected, interrupted: #s22). A fresh-file write
/// adds its whole content; an Edit, an overwrite and a shell command that recorded a diff count
/// their diff rows, as the diff part draws them. One count for the TUI's run line and the
/// html stream's chips (#s23).
pub fn change_counts(b: &Block) -> Option<(usize, usize)> {
    let Block::ToolUse {
        name,
        diffs,
        patch,
        execution,
        ..
    } = b
    else {
        return None;
    };
    if execution.as_ref().and_then(|e| e.status).is_some_and(|s| {
        matches!(
            s,
            ToolStatus::Failed | ToolStatus::Declined | ToolStatus::Blocked | ToolStatus::Cancelled
        )
    }) {
        return None;
    }
    let hunks = patch.as_deref().filter(|h| !h.is_empty());
    let edit = crate::model::is_edit_tool(name);
    if !edit && hunks.is_none() {
        return None;
    }
    if matches!(name.as_str(), "Write" | "NotebookEdit") && hunks.is_none() {
        return Some((write_content(diffs).lines().count(), 0));
    }
    let (mut adds, mut dels) = (0, 0);
    for row in crate::diff::diff_row_groups(diffs, hunks)
        .into_iter()
        .flat_map(|g| g.rows)
    {
        match row.kind {
            crate::diff::DiffKind::Add => adds += 1,
            crate::diff::DiffKind::Del => dels += 1,
            crate::diff::DiffKind::Ctx => {}
        }
    }
    Some((adds, dels))
}

/// Whether a run holds a call that ran outside the sandbox its session ran with (#s381), so its
/// line wears the mark while it is closed, as it wears the change counts.
pub fn run_outside_sandbox(tools: &[Block]) -> bool {
    tools
        .iter()
        .any(|t| matches!(t, Block::ToolUse { execution: Some(e), .. } if e.outside_sandbox))
}

/// What the calls of a run reported that their exit codes hid (#s827), so its line wears the mark
/// while it is closed: failed tests where any call reported them, else another failure where any
/// call reported one, else `None`.
pub fn run_hidden_failure(tools: &[Block]) -> Option<crate::model::HiddenFailure> {
    use crate::model::HiddenFailure;
    let hidden = tools.iter().filter_map(|t| match t {
        Block::ToolUse {
            execution: Some(e), ..
        } => e.hidden_failure,
        _ => None,
    });
    hidden.fold(None, |seen, h| match (seen, h) {
        (Some(HiddenFailure::Tests), _) | (_, HiddenFailure::Tests) => Some(HiddenFailure::Tests),
        _ => Some(HiddenFailure::Other),
    })
}

/// What a RUN changed (#s23): the sum of its calls' [`change_counts`], `None` when none of them
/// changed a file.
pub fn run_changes(tools: &[Block]) -> Option<(usize, usize)> {
    tools
        .iter()
        .filter_map(change_counts)
        .reduce(|(a, d), (x, y)| (a + x, d + y))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #s1412: a spawn's head says "failed" of a call that failed, with a blank error too. Any other
    /// end waits for a result to stand on: with none the spawn is the launch, and its agent's end
    /// stands on the `AgentDone`.
    #[test]
    fn a_spawn_that_failed_says_so_with_no_text_too() {
        use crate::model::AgentStatus;
        let chip = |status, result: Option<&str>| {
            spawn_chip(&SubAgent {
                agent_id: String::new(),
                tool_use_id: "t1".into(),
                agent_type: "tern-counter".into(),
                phase: None,
                description: "count the terns".into(),
                prompt: "Count every tern.".into(),
                status,
                result: result.map(str::to_string),
                output_file: None,
                blocks: vec![],
                subtree_cost: None,
            })
        };
        for (status, with, without) in [
            (AgentStatus::Failed, "failed", "failed"),
            (AgentStatus::Completed, "done", "launched"),
            (AgentStatus::Killed, "killed", "launched"),
            (AgentStatus::Stopped, "stopped", "launched"),
            (AgentStatus::AsyncLaunched, "launched", "launched"),
            (AgentStatus::Running, "launched", "launched"),
        ] {
            assert_eq!(
                chip(status, Some("text")),
                with,
                "{status:?}, with a result"
            );
            assert_eq!(chip(status, None), without, "{status:?}, with none");
        }
    }

    /// #s828: the cause goes after the trigger, with or without sizes, and none says nothing new.
    #[test]
    fn a_compaction_summary_names_its_cause_after_the_trigger() {
        let away = Some(CompactCause::WhileAway);
        assert_eq!(
            compaction_summary(CompactTrigger::Auto, away, 725_000, 7_000),
            "context compacted · auto · while away · 725.0k → 7.0k"
        );
        assert_eq!(
            compaction_summary(CompactTrigger::Auto, Some(CompactCause::CacheExpired), 0, 0),
            "context compacted · auto · after the prompt cache expired"
        );
        assert_eq!(
            compaction_summary(CompactTrigger::Auto, None, 725_000, 7_000),
            "context compacted · auto · 725.0k → 7.0k"
        );
    }

    /// #s83 and #s456: a receipt alone is its sentence and brings no reply; a receipt line saying
    /// the report follows, with a report after it (a resumed sub-agent's, framed hand-back
    /// unframed), is the receipt's first sentence and the report; a receipt that says nothing of
    /// a report, with a line after it, is kept whole; anything that is not a receipt's JSON is
    /// kept as it is.
    #[test]
    fn a_send_receipt_and_the_reply_it_brought_back() {
        let alone = r#"{"success":true,"message":"“x” → uds:/tmp/cc-socks/1.sock; in that session's inbox, not yet read","msg_id":"m"}"#;
        assert_eq!(
            send_receipt(alone),
            "“x” → uds:/tmp/cc-socks/1.sock; in that session's inbox, not yet read"
        );
        assert_eq!(send_reply(alone), None);
        let back = "{\"success\":true,\"message\":\"Resumed agent. Its final report follows this \
                    JSON, framed by the harness.\"}\n## Findings\n\nThe parser lives in src/a.rs.";
        assert_eq!(send_receipt(back), "Resumed agent.");
        assert_eq!(
            send_reply(back),
            Some("## Findings\n\nThe parser lives in src/a.rs.")
        );
        let plain = "Message sent.\nAnd a second line.";
        assert_eq!(send_receipt(plain), plain);
        assert_eq!(send_reply(plain), None);
        let one_sentence =
            "{\"success\":true,\"message\":\"Resumed agent; its report follows this JSON\"}\nthe report";
        assert_eq!(
            send_receipt(one_sentence),
            "Resumed agent; its report follows this JSON"
        );
        assert_eq!(send_reply(one_sentence), Some("the report"));
        let hinted = "{\"success\":false,\"message\":\"No agent named 'x' is reachable. Did you \
                      mean 'y'?\"}\n(a hint line)";
        assert_eq!(send_receipt(hinted), hinted, "not a hand-back: kept whole");
        assert_eq!(send_reply(hinted), None);
    }

    /// #s355: who a message went to, as its head names it.
    #[test]
    fn a_message_head_names_its_recipient() {
        assert_eq!(
            send_head("where the write-up lives", "skua-HD"),
            "→ skua-HD · where the write-up lives"
        );
        assert_eq!(
            send_head("petrel-HD", "petrel-HD"),
            "→ petrel-HD",
            "no summary"
        );
        assert_eq!(
            recipient_label("uds:/tmp/cc-socks/16988.sock"),
            "local session 16988"
        );
        assert_eq!(
            recipient_label("bridge:session_011PWPuNfsYpysxxMhhL2HkG"),
            "remote session 011PWPuN"
        );
        assert_eq!(recipient_label("uds:/tmp/x/odd"), "local session odd");
        assert_eq!(recipient_label("aries"), "aries");
    }

    /// #s182: an Artifact edit's card speaks only when the result applied fewer edits than sent.
    #[test]
    fn edits_applied_note_only_when_short() {
        assert_eq!(
            edits_applied_note(Some(1), 3).as_deref(),
            Some("Applied 1 of 3 edits")
        );
        assert_eq!(
            edits_applied_note(Some(0), 1).as_deref(),
            Some("Applied 0 of 1 edit")
        );
        assert_eq!(
            edits_applied_note(Some(2), 2),
            None,
            "all applied: nothing extra"
        );
        assert_eq!(edits_applied_note(None, 2), None, "no count: no claim");
        assert_eq!(edits_applied_note(Some(1), 0), None, "nothing sent");
    }

    /// #s155: a publish's removed files in a change's words — one, several, and past the names
    /// it spells out, where the rest are counted.
    #[test]
    fn removed_files_chip_and_note() {
        assert_eq!(removed_files_chip(1), "−1 file");
        assert_eq!(removed_files_chip(4), "−4 files");
        let files = |n: usize| (1..=n).map(|i| format!("old/{i}.json")).collect::<Vec<_>>();
        assert_eq!(
            removed_files_note(&files(1)),
            "Removed from the artifact: old/1.json"
        );
        assert_eq!(
            removed_files_note(&files(2)),
            "Removed from the artifact: old/1.json, old/2.json"
        );
        let many = removed_files_note(&files(REMOVED_FILES_SHOWN + 3));
        assert!(
            many.ends_with(&format!("old/{REMOVED_FILES_SHOWN}.json and 3 more")),
            "{many}"
        );
        assert!(!many.contains(&format!("old/{}.json", REMOVED_FILES_SHOWN + 1)));
    }

    /// #s23: what a call changed, and a run: a fresh Write adds its lines, an Edit counts its
    /// diff, a shell command counts the diff it recorded, a failed edit and any other call count
    /// nothing, and a run sums its calls.
    #[test]
    fn change_counts_and_a_runs_sum() {
        let call = |name: &str,
                    diffs: Vec<(&str, &str)>,
                    patch: Option<Vec<crate::model::Hunk>>| Block::ToolUse {
            name: name.into(),
            target: "x".into(),
            diffs: diffs
                .into_iter()
                .map(|(o, n)| (o.into(), n.into()))
                .collect(),
            output: None,
            patch,
            read_lines: None,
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
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let fresh = call("Write", vec![("", "a\nb\nc\n")], None);
        let edit = call("Edit", vec![("one\ntwo", "one\nTWO\nthree")], None);
        let bash = call(
            "Bash",
            vec![],
            Some(vec![crate::model::Hunk {
                old_start: 1,
                new_start: 1,
                lines: vec!["-x".into(), "+y".into(), "+z".into()],
                file: Some("f.py".into()),
            }]),
        );
        let read = call("Bash", vec![], None);
        assert_eq!(change_counts(&fresh), Some((3, 0)));
        assert_eq!(change_counts(&edit), Some((2, 1)));
        assert_eq!(change_counts(&bash), Some((2, 1)));
        assert_eq!(change_counts(&read), None);
        let mut failed = edit.clone();
        if let Block::ToolUse { execution, .. } = &mut failed {
            *execution = Some(ToolExecution {
                status: Some(ToolStatus::Failed),
                exit_code: None,
                duration: None,
                outside_sandbox: false,
                hidden_failure: None,
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            });
        }
        assert_eq!(change_counts(&failed), None, "an edit that changed nothing");
        assert_eq!(
            run_changes(&[fresh, read.clone(), edit, bash, failed]),
            Some((7, 2))
        );
        assert_eq!(run_changes(&[read]), None);
    }

    /// #s22: what a file-changing call says when it changed nothing.
    #[test]
    fn a_not_applied_edit_names_why() {
        let ran = |status| ToolExecution {
            status: Some(status),
            exit_code: None,
            duration: None,
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        };
        let failed = ran(ToolStatus::Failed);
        assert_eq!(
            not_applied(
                "Edit",
                "x.rs",
                false,
                Some(&failed),
                Some("Error: not found")
            ),
            Some(NotApplied::Failed("Error: not found".into()))
        );
        assert_eq!(
            not_applied(
                "Edit",
                "x.rs",
                false,
                Some(&failed),
                Some("File has not been read yet.")
            ),
            Some(NotApplied::Failed(
                "Error: File has not been read yet.".into()
            ))
        );
        assert_eq!(
            not_applied("Write", "x.md", false, Some(&failed), None),
            Some(NotApplied::Failed("Error: not applied".into()))
        );
        // #s954: stopped while it ran, it may have run in part: its words go above the change,
        // whatever result text it kept.
        for reason in [None, Some("Step was canceled")] {
            for name in ["Edit", "Write", "MultiEdit", "NotebookEdit"] {
                let said = not_applied(
                    name,
                    "x.md",
                    false,
                    Some(&ran(ToolStatus::Cancelled)),
                    reason,
                );
                assert_eq!(
                    said,
                    Some(NotApplied::Stopped(
                        "Stopped while it ran; may be partly applied".into()
                    )),
                    "{name} {reason:?}"
                );
                assert_eq!(
                    said.as_ref().and_then(NotApplied::above_the_change),
                    Some("Stopped while it ran; may be partly applied")
                );
                // #s956: a stop whose record does not say before or during (Antigravity's
                // CANCELED) claims only that it was stopped.
                let unknown = ToolExecution {
                    stop_timing_unknown: true,
                    wait: None,
                    allowed_by_hook: false,
                    ..ran(ToolStatus::Cancelled)
                };
                assert_eq!(
                    not_applied(name, "x.md", false, Some(&unknown), reason),
                    Some(NotApplied::Stopped("Stopped; may be partly applied".into())),
                    "{name} {reason:?}: timing unknown"
                );
            }
        }
        let declined = ran(ToolStatus::Declined);
        assert_eq!(
            not_applied("Edit", "x.rs", false, Some(&declined), None),
            Some(NotApplied::Rejected("User rejected update to x.rs".into()))
        );
        assert_eq!(
            not_applied("Write", "x.md", false, Some(&declined), None),
            Some(NotApplied::Rejected("User rejected write to x.md".into()))
        );
        assert_eq!(
            not_applied("Write", "x.md", true, Some(&declined), None),
            Some(NotApplied::Rejected("User rejected update to x.md".into()))
        );
        assert_eq!(not_applied("Edit", "x.rs", false, None, None), None);
        assert_eq!(
            not_applied(
                "Edit",
                "x.rs",
                false,
                Some(&ran(ToolStatus::Completed)),
                None
            ),
            None
        );
        // #s600: a hook or a rule stopped it, so its reason is drawn as the client wrote it,
        // never as the call's error.
        let blocked = ran(ToolStatus::Blocked);
        assert_eq!(
            not_applied(
                "Edit",
                "x.rs",
                false,
                Some(&blocked),
                Some("PreToolUse:Edit hook error: [guard] generated file")
            ),
            Some(NotApplied::Failed(
                "PreToolUse:Edit hook error: [guard] generated file".into()
            ))
        );
        assert_eq!(
            not_applied("Write", "x.md", false, Some(&blocked), None),
            Some(NotApplied::Failed("Blocked: not applied".into()))
        );
    }

    /// #s600: a call a hook or a rule stopped reads "blocked", with failure presentation, as a
    /// declined one does.
    #[test]
    fn a_blocked_call_says_blocked_and_reads_as_a_failure() {
        let blocked = ToolExecution {
            status: Some(ToolStatus::Blocked),
            exit_code: None,
            duration: None,
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        };
        assert_eq!(tool_execution_summary(&blocked), "blocked");
        assert!(tool_execution_failed(&blocked));
    }

    #[test]
    fn execution_summary_preserves_exit_status_and_subsecond_duration() {
        let execution = ToolExecution {
            status: Some(ToolStatus::Failed),
            exit_code: Some(7),
            duration: Some(ToolDuration {
                secs: 1,
                nanos: 230_000_000,
            }),
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        };
        assert_eq!(tool_execution_summary(&execution), "exit 7 · 1.23s");
        assert!(tool_execution_failed(&execution));
    }

    /// #s126: an exit the client calls no failure is recorded Completed beside its exit code, and
    /// keeps the code on its head without failure presentation; a Failed exit 1 is still a failure,
    /// and so is a bare non-zero exit with no status.
    #[test]
    fn tool_execution_failed_yields_to_an_explicit_completed() {
        let ran = |status, exit_code| ToolExecution {
            status,
            exit_code,
            duration: None,
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        };
        let interpreted = ran(Some(ToolStatus::Completed), Some(1));
        assert!(!tool_execution_failed(&interpreted));
        assert_eq!(tool_execution_summary(&interpreted), "exit 1");
        assert!(tool_execution_failed(&ran(
            Some(ToolStatus::Failed),
            Some(1)
        )));
        assert!(tool_execution_failed(&ran(None, Some(1))));
        assert!(!tool_execution_failed(&ran(None, Some(0))));
        assert!(tool_execution_failed(&ran(
            Some(ToolStatus::Cancelled),
            None
        )));
    }

    /// `tool_count` for a spawn is **node-scoped**: it tallies the child's own tools (here 2
    /// Reads, coalesced into an activity list), not the parent's Bash. Exercises the
    /// present-side counter over a `model`-parsed sub-agent tree — an integration point that
    /// lived in `model`'s tests until the parser core was split into `claude-replay-core`.
    #[test]
    fn child_scoped_tool_count() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-present-subagent-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("proj").join("sid.jsonl");
        let sadir = base.join("proj").join("sid").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();
        // Parent: one Agent spawn; its own transcript has a Bash the child must NOT be
        // credited with.
        let parent = concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_P\",\"name\":\"Bash\",\"input\":{\"command\":\"ls\"}}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_A\",\"name\":\"Agent\",\"input\":{\"subagent_type\":\"general-purpose\",\"description\":\"child\",\"prompt\":\"go\"}}]}}\n",
            "{\"type\":\"user\",\"toolUseResult\":{\"agentId\":\"achild01\",\"status\":\"completed\"},\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_A\",\"content\":\"done\"}]}}\n"
        );
        std::fs::File::create(&sess)
            .unwrap()
            .write_all(parent.as_bytes())
            .unwrap();
        // Child transcript: two Read tools.
        let child = concat!(
            "{\"type\":\"user\",\"message\":{\"content\":\"go\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"c1\",\"name\":\"Read\",\"input\":{\"file_path\":\"/a\"}}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"c2\",\"name\":\"Read\",\"input\":{\"file_path\":\"/b\"}}]}}\n"
        );
        std::fs::File::create(sadir.join("agent-achild01.jsonl"))
            .unwrap()
            .write_all(child.as_bytes())
            .unwrap();

        // Parse through the public entry point (enriched = loads the sub-agent tree), the
        // same way a library consumer would — no reach into the core's per-agent internals.
        let blocks = claude_replay_core::parse_session_enriched_as(crate::Agent::CLAUDE, &sess)
            .unwrap()
            .blocks();
        let Some(crate::model::Block::SubAgent(sa)) = blocks
            .iter()
            .find(|b| matches!(b, crate::model::Block::SubAgent(_)))
        else {
            panic!("no SubAgent: {blocks:?}")
        };
        assert_eq!(
            tool_count(sa),
            2,
            "node-scoped tool count (child's 2 Reads, not the parent's Bash)"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
