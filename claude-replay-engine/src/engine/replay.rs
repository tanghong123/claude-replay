//! **Layer 2 — the shared fold.** The stateful [`Replayer`] folds a stream of canonical
//! [`Message`]s (produced by any agent's Layer-1 decoder)
//! into render [`Block`]s, via the per-agent [`Shaping`] seam. It is driven incrementally by
//! [`SessionAccumulator`](crate::engine::builder::SessionAccumulator) (batch and live alike).
//! Agent-agnostic: everything that differs by agent enters
//! through `Shaping` (a `&'static` const per adapter) plus the `decode` closure. The data
//! model it produces and block classification live in [`crate::model`]; this module is the
//! machinery that builds it. Byte-identical to the retired `parse_main`/`parse_lines` oracles
//! (see the equivalence gates in `claude_model`/`codex_model`).

use crate::engine::message::{Message, QueueOpKind};
use crate::model::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Streaming whole-file parse for `agent`: blocks + one wall-clock timestamp per user turn +
/// folded metrics, all in a single pass (M9/M10). Derived from the incremental fold — feeds a
/// [`SessionAccumulator`](crate::engine::builder::SessionAccumulator) line-by-line (one line resident,
/// no whole-file `Vec`), the same driver the live [`FollowParser`](crate::FollowParser) uses.
/// Flat (sub-agent trees are loaded separately by
/// [`enrich`](crate::adapter::TranscriptAdapter::enrich)).
///
/// Test-only now: production goes straight through `SessionAccumulator`
/// ([`parse_session_as`](crate::parse_session_as) drives it directly). This wrapper is retained
/// as the whole-file reference the equivalence gates compare the builder-driven output against
/// (`#[doc(hidden)]`-pub via the seam so the adapter crates' gates can drive it, #87).
#[doc(hidden)]
pub fn parse_path_timed_for(
    adapter: &'static dyn crate::adapter::TranscriptAdapter,
    path: &std::path::Path,
) -> std::io::Result<(
    Vec<Block>,
    Vec<Option<EpochSeconds>>,
    crate::metrics::Metrics,
)> {
    let mut b = crate::engine::builder::SessionAccumulator::new(adapter);
    let mut reader = std::io::BufReader::new(crate::source::stream(path)?);
    b.advance_reader(&mut reader)?; // one line resident
    Ok(b.fold())
}

/// The agent-specific seam of the otherwise-shared L2 fold — one of the
/// [`TranscriptAdapter`](crate::adapter) hooks, returned by its `shaping()`. Each agent
/// supplies a `&'static` const (`CLAUDE_SHAPING` / `CODEX_SHAPING`); the `Replayer` fold takes
/// it by reference on every parse (batch and live). Everything else
/// in this module is agent-agnostic; these **six** fn-pointer hooks (each documented on its
/// field below) are the only points Claude and Codex differ: `build_tool` (shape a `tool_use`
/// into a block), `join_result` (attach its result), `keep_orphan` (keep a resultless
/// result?), `finish_turns` (final turn shaping), the optional `time_call` (record a call's
/// time from its record's and its result's timestamps, #s993), and the optional `file_call`
/// (the file a call names, and whether it creates it whole, #s1138).
pub struct Shaping {
    /// Build the block for a `tool_use` from its raw fields (`id`, `name`, `input`, `cwd`).
    /// This is the block-model lift's L2 hook (M14): the tokenizer emits raw
    /// `Message::ToolUse` fields and the fold shapes the block here, so agent-specific
    /// block construction (Claude's `Agent`/`Task`→`SubAgent`, Codex's name normalization)
    /// lives in Layer 2, not the tokenizer.
    pub build_tool: fn(&str, &str, &Value, &str) -> Block,
    /// Join a tool result onto its `ToolUse` block (Claude reads `toolUseResult` for
    /// diffs/read-count; Codex just sets the output text). The last parameter is the
    /// decoder's `is_error` tri-state (#36): `Some(true)` = the source recorded a failure,
    /// `Some(false)` = an explicit success, `None` = the format says nothing either way —
    /// the shaping decides whether it becomes a [`crate::model::ToolExecution`] fact. Named to avoid colliding with [`Replayer::apply`], which folds a whole
    /// message batch.
    pub join_result: fn(&mut Block, &str, &Value, Option<bool>),
    /// Keep a resultless orphan result (already non-empty)? Claude drops boilerplate; Codex
    /// keeps every non-empty output.
    pub keep_orphan: fn(&str) -> bool,
    /// Final turn shaping — Claude groups thinking + coalesces activity runs; Codex is identity.
    pub finish_turns: fn(Vec<Block>) -> Vec<Block>,
    /// Record a call's time, read from the timestamps of its record and its result's (#s993):
    /// given, the fold hands each joined call the interval [`call_duration`] reads between the
    /// two lines' times, and the hook records it. `None` for a format whose calls carry a time of
    /// their own (Codex) or whose timestamps were not chosen to be read so (#s994 chose Claude's).
    pub time_call: Option<fn(&mut Block, ToolDuration)>,
    /// The file a call names, absolute, and whether the call may CREATE it whole (#s1138), read
    /// from its raw fields (`name`, `input`, `cwd`): Claude's `Write` may, and did when its result
    /// says `create` (an `update` overwrote a file already there, which the session did not
    /// create); its `Edit`, `MultiEdit`, `NotebookEdit` and `Read` name a file without creating
    /// it. The fold keeps the files the session created and marks every call naming one
    /// ([`Block::ToolUse`]`::own_file`). `None` for a format whose calls are not read so yet.
    pub file_call: Option<FileCall>,
}

/// [`Shaping::file_call`]'s hook: from a call's `name`, `input` and `cwd`, the file it names
/// (absolute) and, for a call that may create it whole, the test its result (the source's
/// result record, as `join_result` gets it) passes when it did.
pub type FileCall = fn(&str, &Value, &str) -> Option<(String, Option<CreatedBy>)>;

/// The test a creating call's result passes when the call created its file (#s1138).
pub type CreatedBy = fn(&Value) -> bool;

/// A call's time from its record's timestamp to its result record's (#s993), in whole
/// milliseconds (two epoch times near 1.8e9 differ in their last float bits). `None` when either
/// is missing or the interval is not positive: a result stamped before its call, or one written
/// in its call's own record (a server-side consult), says nothing of how long the call took.
/// Shared with the full parse, so the two paths cannot disagree.
#[doc(hidden)]
pub fn call_duration(
    called: Option<EpochSeconds>,
    answered: Option<EpochSeconds>,
) -> Option<ToolDuration> {
    let ms = ((answered? - called?) * 1000.0).round();
    (ms.is_finite() && ms >= 1.0).then(|| {
        let ms = ms as u64;
        ToolDuration {
            secs: ms / 1000,
            nanos: (ms % 1000) as u32 * 1_000_000,
        }
    })
}

/// #s1107 (Hong's choice on #s1102): record how long a call waited before it ran, from its
/// record's time (`called`) to its `call-started` record's (`started`), as [`call_duration`]
/// reads an interval. Only on a call whose time was recorded (`ToolExecution::duration`), by a
/// shaping that times calls, so a wait always sits beside a time; the first kept. Shared with the
/// full parse, so the two paths cannot disagree.
#[doc(hidden)]
pub fn record_wait(block: &mut Block, called: Option<EpochSeconds>, started: Option<EpochSeconds>) {
    let Some(wait) = call_duration(called, started) else {
        return;
    };
    if let Block::ToolUse {
        execution: Some(e), ..
    } = block
    {
        if e.duration.is_some() && e.wait.is_none() {
            e.wait = Some(wait);
        }
    }
}

/// #s1398 (Hong's choice on #s1400): mark a call that a hook, not the person, allowed at its
/// permission prompt; whether it changed anything. Shared with the full parse, so the two paths
/// cannot disagree.
#[doc(hidden)]
pub fn mark_allowed_by_hook(block: &mut Block) -> bool {
    let Block::ToolUse { execution, .. } = block else {
        return false;
    };
    let e = execution.get_or_insert(ToolExecution::NONE);
    !std::mem::replace(&mut e.allowed_by_hook, true)
}

/// The most `call-started` times the fold holds for calls it has not yet joined a result to
/// (#s1107). Each is taken when its call's result joins; one whose call never gets a result (a
/// session killed mid-call) would otherwise stay for the rest of the fold.
const STARTED_HELD: usize = 256;

/// A notice that joined a turn, until the duration of its own work arrives (#s754).
#[derive(Debug, Clone, Copy)]
struct NoticeMark {
    /// The turn it joined, by its place in `user_times`.
    turn: usize,
    /// When it came.
    at: Option<EpochSeconds>,
}

/// How far ahead of a notice's record its own work may begin and still be its own (#s754).
const NOTICE_SLACK: f64 = 0.5;

/// **Layer 2 — the stateful replayer** (design §3.3). `apply` folds a batch of messages
/// into the running block buffer (the `id → block index` back-patch, the thinking clock,
/// the queue lifecycle, user-turn stamping); `into_blocks` finalizes (the final user-turn
/// flush, completions, then the agent-specific `finish`). Fed all messages at once it
/// reproduces the old one-shot `replay` exactly; fed in pieces it folds **incrementally** —
/// the keystone for the streaming production path (M9) and the live `ingest` (M11).
/// Agent-agnostic: it folds the shared [`Message`]
/// vocabulary and parses **no** raw agent formats — each agent's L1 decoder maps its own
/// transcript shapes onto these structured messages (completions, commands, skill bodies,
/// injected notes, the queue lifecycle), so the fold is the same code for every agent. The
/// one agent-specific seam is `shaping` (tool-block build, result back-patch, orphan policy,
/// turn `finish`). Variants an agent doesn't produce (e.g. Codex emits no `QueueOp` or
/// `SkillBody`) simply never reach their arms.
///
/// Single pass: a `tool_result` whose `tool_use` hasn't been seen yet is emitted inline as an
/// orphan (forward-references — a result physically before its own tool_use — do not occur in
/// real transcripts: 0/209 scanned).
pub struct Replayer<'a> {
    shaping: &'a Shaping,
    /// The **resident window** of raw (pre-`finish_turns`) blocks: logical indices `base..`. Blocks
    /// before `base` are complete turns that have been finalized (grouped) into `durable` and dropped
    /// from `out` — so content is O(turn), not O(N). Every stored index below (`tool_slot`,
    /// `suppress`, `last_skill`, `stamped`, `queue[].marker_idx`) is **logical**; subtract `base` to
    /// index `out`.
    out: Vec<Block>,
    /// Finalized (grouped) blocks of the completed turns, in order — the durable prefix. Appended to
    /// as turns close; concatenated ahead of `finish_turns(out)` to reproduce the whole session
    /// (per-turn finalize distributes over user-turn boundaries, so this equals a global finalize).
    durable: Vec<Block>,
    /// Count of raw blocks already finalized-and-dropped from the front of `out` — the logical index
    /// of `out[0]`. Always sits **at a turn boundary** (a `UserText`/`Command`), so the durable /
    /// open split never cuts a turn.
    base: usize,
    user_times: Vec<Option<EpochSeconds>>,
    /// #257: how long each turn took, parallel to `user_times` and kept the same length. A
    /// separate slice rather than a richer `user_times` element because that element is
    /// PERSISTED (`meta_stream::MetaRecord`): changing its shape from a scalar to an object
    /// would stop every cache written before this from loading, while a companion field with
    /// `serde(default)` reads an old record as "no durations recorded".
    turn_durations: Vec<Option<u64>>,
    pending_ts: Option<EpochSeconds>,
    stamped: usize,
    tool_slot: HashMap<String, BlockIndex>,
    /// #s993: the time of the line each call in `tool_slot` was made on, by its id, for a shaping
    /// that times calls (`Shaping::time_call`). Retired with its slot.
    call_ts: HashMap<String, EpochSeconds>,
    /// #s1107: the time each call really started (`Message::CallStarted`), by its id, until its
    /// result joins and gives the call its wait. Kept apart from `call_ts`, which `drain_committed`
    /// retires by slot: a `call-started` usually comes before its call's record, so before it has
    /// a slot. At most [`STARTED_HELD`]. It crosses a resume through the meta stream, as
    /// `refused` does: a resume point can fall between a call-started and its call's record (a
    /// queued prompt picked up there).
    started: BTreeMap<String, EpochSeconds>,
    /// Timestamp of the previous event line of ANY kind — CC's thinking clock (#57):
    /// a thinking's duration is `its ts − this` (so a burst right after the turn's own
    /// text measures from that text, not from the last tool result).
    prev_ts: Option<EpochSeconds>,
    queue: Vec<QueueItem>,
    suppress: Vec<BlockIndex>,
    /// Adjacency tracker for the queued-prompt pickup dedup (#88): the text of the
    /// immediately-preceding content message iff it was a `UserText`. Bookkeeping
    /// messages (`LineStart`/`TaskOp`) don't break adjacency.
    /// Contents of popped queue items that were `rendered` — a pickup stamp arriving
    /// after its dequeue op consumes its note here instead of emitting a second turn.
    /// Cleared at the next real user turn (staleness bound).
    last_skill: Option<BlockIndex>,
    // Running spawn identity map (tool_use_id **and** agent_id → (agent_id, agent_type)), fed as
    // each `SubAgent` spawn is emitted and refreshed when its result fills `agent_id`. It lets an
    // `AgentDone` resolve its spawn's id/type at emit-time from O(#agents) state instead of a
    // finalize-time scan over all blocks — so resolution survives emit-and-drop of the spawn.
    agent_ids: HashMap<String, (String, String)>,
    /// The ids of the relayed messages already taken as the person's (#s272): a later message
    /// with one of them is a copy, and folds as text. Persisted through the meta stream
    /// (`MetaRecord::inbox_ids`) so a resumed fold knows the committed ones.
    inbox_ids: std::collections::HashSet<String>,
    /// The agent-accounts notices met so far, by id (#s754): only the first is the notice, as the
    /// first copy of a relayed message is the person's. Persisted through the meta stream
    /// (`MetaRecord::notice_ids`) so a resumed fold knows the committed ones.
    notice_ids: std::collections::HashSet<String>,
    /// The notices that joined the current turn, oldest first, each until the duration of its own
    /// work arrives (#s754): a notice typed between turns starts a client turn of its own, which
    /// is ours too, so that duration is added to the turn's rather than put in its place. Two can
    /// be waiting at once, when the second is queued while the first's own work runs. A notice
    /// picked up mid-turn sets none, having no work of its own. Never persisted: a resume starts
    /// at a turn's head, and a new turn drops what is left.
    notice_turns: Vec<NoticeMark>,
    /// The sessions that wrote to this one, by address (#s355): each peer message's `addr` ->
    /// the name it arrived under, the latest winning. A message this session sends to one of
    /// those addresses names its recipient from here. Persisted through the meta stream
    /// (`MetaRecord::peer_names`) so a resumed fold still knows the senders in its committed part.
    peer_names: HashMap<String, String>,
    /// The files this session created whole (#s1138), absolute, as [`Shaping::file_call`] names
    /// them: a creating call's path joins once its result does without an error, and every later
    /// call naming one carries it (`ToolUse::own_file`). Persisted through the meta stream
    /// (`MetaRecord::created_files`) so a resumed fold knows the committed ones.
    created: std::collections::BTreeSet<String>,
    /// The creating calls whose results have not joined yet, by tool id -> the path they create
    /// and the test their result passes when they did. Never persisted: a resume starts at a
    /// turn's head, and a call's result joins in its turn.
    creating: HashMap<String, (String, CreatedBy)>,
    /// The replies the safety classifier stopped in this fold (#s378) and nothing has named yet:
    /// message id -> the category the client recorded. A note naming one of them folds to its
    /// `SafetyStop` mark, and so does the client's API-error record naming one (#s470). Carried
    /// through the meta stream (a gauge, like `sandbox_on`): the note or the record follows its
    /// reply within the turn, but a resume can begin at a line inside a turn (a queued prompt
    /// picked up, another session's message), and one between a stopped reply and the record
    /// naming it would otherwise fold that record as a plain result line.
    refused: BTreeMap<String, Option<String>>,
    /// Where each assistant record of the resident window began (#s500): its id and the logical
    /// index of the first block its content made, in order. A note withdrawing records
    /// ([`Message::RetryNote`]) finds what they drew here. Retired with the turns that commit, and
    /// never carried through the meta stream: a resume begins at a line that opens a turn, and a
    /// note naming a record above such a line has that turn's opening block in the run between,
    /// which no rule withdraws, so a cold fold leaves it the result line a resumed one does.
    replies: Vec<(String, BlockIndex)>,
    /// Whether this transcript ran with the agent's Bash sandbox on (#s381): set by its
    /// `SandboxOn` head or any run inside it, never unset. Carried through the meta stream (a
    /// gauge, like the cwd), since the head sits far above most calls and below many resume points.
    sandbox_on: bool,
    /// The person's prompt the attachments now coming may belong to (#s836, #s838): its block's
    /// logical index and the names it gave after an `@` ([`Message::Mentions`]). A `File`
    /// attachment is given only while every block after that one is an attachment. Never carried
    /// through the meta stream: a resume begins at a line that opens a turn, so the prompt's own
    /// line is folded again, its names with it.
    named: Option<(BlockIndex, Vec<String>)>,
    /// When each sub-agent last reported in the current turn, by agent id (#s912): a call that
    /// resumed it ([`Block::ToolUse`]'s `resumes`) and whose receipt is stamped before that
    /// report belongs to the round the report ended, though the client wrote the report
    /// first (measured: 6 of 645 receipts on denali came after their round's report in the file,
    /// stamped 1.7 to 27.8 s before it; the rule takes back those 6 and no other). Cleared at
    /// every block that opens a turn, so it never
    /// reaches across a resume point and a resumed fold reads as a cold one; never carried
    /// through the meta stream.
    reported: HashMap<String, EpochSeconds>,
}

/// #s1138: whether a creating call whose result just joined created its file: the source marked
/// no error, and the shaping read no failure, refusal, block or cancellation onto the call. A
/// declined `Write` wrote nothing, and a failed one may have written nothing either.
fn created_whole(block: &Block, is_error: Option<bool>) -> bool {
    use crate::model::ToolStatus;
    let Block::ToolUse { execution, .. } = block else {
        return false;
    };
    is_error != Some(true)
        && !matches!(
            execution.as_ref().and_then(|e| e.status),
            Some(
                ToolStatus::Failed
                    | ToolStatus::Declined
                    | ToolStatus::Blocked
                    | ToolStatus::Cancelled
            )
        )
}

/// #s912: take back the resume a call's receipt read onto it when the agent has already reported
/// after the receipt's time, so that report is the end of the round the call began (a report
/// stamped at the receipt's very time is the round before it: no round ends in 0 ms). `now` is
/// the receipt's line; with no time on either side nothing is taken back. `block` is the call the
/// result just joined (a result joins its own `ToolUse`, never a run that holds it).
fn drop_ended_resumes(
    block: &mut Block,
    reported: &HashMap<String, EpochSeconds>,
    now: Option<EpochSeconds>,
) {
    if let Block::ToolUse { resumes, .. } = block {
        let ended = resumes
            .as_deref()
            .and_then(|id| reported.get(id))
            .zip(now)
            .is_some_and(|(&said, now)| said > now);
        if ended {
            *resumes = None;
        }
    }
}

/// #s355: a sub-agent a message went to, as the reader should read it: `sub-agent a29193b9`, with
/// its type when it has one beyond the generic (`sub-agent a29193b9 (Explore)`).
fn sub_agent_label(id: &str, ty: &str) -> String {
    let short: String = id.chars().take(8).collect();
    match ty.trim() {
        "" | "agent" => format!("sub-agent {short}"),
        ty => format!("sub-agent {short} ({ty})"),
    }
}

/// Upsert a `SubAgent` spawn's identity into the running resolution map (keyed by both its
/// `tool_use_id` and, once known, its `agent_id`). No-op for non-`SubAgent` blocks.
fn record_agent(map: &mut HashMap<String, (String, String)>, b: &Block) {
    // The rows come from `meta_stream::agent_pairs` — the ONE definition, shared with the meta
    // stream's `MetaDelta::push`, so the live map and the persisted stream cannot drift.
    for (key, agent_id, agent_type) in crate::engine::meta_stream::agent_pairs(b) {
        map.insert(key, (agent_id, agent_type));
    }
}

/// #s500: where the records a retry note names begin, when they are exactly the last of
/// `replies` (each named once, none missing, none between): the start recorded for the first.
/// Shared with the full parse, so the two paths cannot disagree on which note withdraws a reply.
#[doc(hidden)]
pub fn withdrawn_run(replies: &[(String, BlockIndex)], ids: &[String]) -> Option<BlockIndex> {
    let named: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let n = named.len();
    if n == 0 || replies.len() < n {
        return None;
    }
    let tail = &replies[replies.len() - n..];
    let seen: HashSet<&str> = tail.iter().map(|(u, _)| u.as_str()).collect();
    (seen == named).then(|| tail[0].1)
}

/// #s500: what a withdrawn reply may hold and still fold under its mark: thinking with no call
/// grouped into it, and prose. A call, a result, a turn's opening or anything else in the run
/// leaves the note where it is.
#[doc(hidden)]
pub fn withdrawable(b: &Block) -> bool {
    match b {
        Block::Thinking { tools, .. } => tools.is_empty(),
        Block::AssistantText(_) | Block::AssistantCutOff(_) | Block::AssistantMessage { .. } => {
            true
        }
        _ => false,
    }
}

/// #s594: mark a call the client refused before it ran ([`Message::ToolDeclined`]): Declined in
/// place of the Failed its error made it, its output the person's own reason or none, and the
/// `warning` its permission prompt showed (#s1397) in a field of its own. A question (`asked`) is
/// left to its own reading (#281). Whether it changed the block. Shared with the full parse, so the
/// two paths cannot disagree on what a refused call shows.
#[doc(hidden)]
pub fn decline(block: &mut Block, words: Option<&str>, warning: Option<&str>) -> bool {
    let Block::ToolUse {
        output,
        execution,
        asked,
        prompt_warning,
        ..
    } = block
    else {
        return false;
    };
    if asked.is_some() {
        return false;
    }
    execution
        .get_or_insert(crate::model::ToolExecution {
            status: None,
            exit_code: None,
            duration: None,
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        })
        .status = Some(crate::model::ToolStatus::Declined);
    *output = words.map(str::to_string);
    *prompt_warning = warning.map(str::to_string);
    true
}

/// #s600: mark a call a hook, a permission rule or auto mode stopped before it ran
/// ([`Message::ToolBlocked`]): Blocked in place of the Failed its error made it, its output
/// `reason` when there is one (the client's text, which names what stopped it and why; an edit's
/// result joined as the client's `Error: …` string, or as nothing when that text matched a
/// refusal's words), else as the result left it. A question (`asked`) is left to its own reading
/// (#281). Whether it changed the block. Shared with the full parse.
#[doc(hidden)]
pub fn mark_blocked(block: &mut Block, reason: Option<&str>) -> bool {
    let Block::ToolUse {
        execution,
        asked,
        output,
        ..
    } = block
    else {
        return false;
    };
    if asked.is_some() {
        return false;
    }
    execution
        .get_or_insert(crate::model::ToolExecution {
            status: None,
            exit_code: None,
            duration: None,
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        })
        .status = Some(crate::model::ToolStatus::Blocked);
    if let Some(reason) = reason {
        *output = Some(reason.to_string());
    }
    true
}

/// #s949: mark a call the person stopped while it ran ([`Message::ToolStopped`]): Cancelled in
/// place of the Failed its error made it, or the Declined an edit's refusal text made it, as a
/// killed command already reads. Its output stays as the result left it. A question (`asked`) is
/// left to its own reading (#281). `timing_unknown` (#s1114: a call whose session ended before its
/// result was recorded) also marks it `stop_timing_unknown`: its record does not say whether it ran.
/// Whether it changed the block. Shared with the full parse.
#[doc(hidden)]
pub fn mark_stopped(block: &mut Block, timing_unknown: bool) -> bool {
    let Block::ToolUse {
        execution, asked, ..
    } = block
    else {
        return false;
    };
    if asked.is_some() {
        return false;
    }
    let e = execution.get_or_insert(crate::model::ToolExecution {
        status: None,
        exit_code: None,
        duration: None,
        outside_sandbox: false,
        hidden_failure: None,
        stop_timing_unknown: false,
        wait: None,
        allowed_by_hook: false,
    });
    e.status = Some(crate::model::ToolStatus::Cancelled);
    if timing_unknown {
        e.stop_timing_unknown = true;
    }
    true
}

/// Record an in-place patch of the block at raw-logical index `logical`: fold it into `floor` (the
/// running minimum) **iff** it sits below `frontier` — the count of blocks already emitted *before*
/// this fold batch. A patch at/above `frontier` touched a block appended within this same batch,
/// which no client has seen yet (it arrives as a plain append), so it is not a back-patch and is not
/// recorded. `floor` is thus the lowest already-emitted index this batch mutated: `None` ⇒ append-
/// only. See [`Replayer::apply`] for how the streaming layer turns it into a provisional-generation
/// bump (and, later, the `provisional_gen_prefix`).
fn note_patch(floor: &mut Option<usize>, logical: usize, frontier: usize) {
    if logical < frontier {
        *floor = Some(floor.map_or(logical, |p| p.min(logical)));
    }
}

impl<'a> Replayer<'a> {
    #[doc(hidden)]
    pub fn new(shaping: &'a Shaping) -> Self {
        Replayer {
            shaping,
            out: Vec::new(),
            durable: Vec::new(),
            base: 0,
            user_times: Vec::new(),
            turn_durations: Vec::new(),
            pending_ts: None,
            stamped: 0,
            tool_slot: HashMap::new(),
            call_ts: HashMap::new(),
            started: BTreeMap::new(),
            prev_ts: None,
            queue: Vec::new(),
            suppress: Vec::new(),
            last_skill: None,
            agent_ids: HashMap::new(),
            inbox_ids: std::collections::HashSet::new(),
            notice_ids: std::collections::HashSet::new(),
            notice_turns: Vec::new(),
            peer_names: HashMap::new(),
            created: std::collections::BTreeSet::new(),
            creating: HashMap::new(),
            refused: BTreeMap::new(),
            replies: Vec::new(),
            sandbox_on: false,
            named: None,
            reported: HashMap::new(),
        }
    }

    /// Fold a batch of messages into the running state (append, back-patch, stamp).
    ///
    /// Returns the **min raw-logical index of any already-emitted block this batch back-patched**
    /// (`None` if it only appended) — the streaming layer's provisional-generation signal (§9a).
    /// `emitted_frontier` is captured at entry (blocks emitted *before* this batch); a mutation
    /// below it changed a block a prior poll may have served ⇒ a gen bump, whereas a mutation to a
    /// block appended *within* this batch is invisible to clients and doesn't count. The fold's
    /// effect on `out` is unchanged — this is a pure observation (keeps `--dump` byte-identical).
    #[doc(hidden)]
    pub fn apply(&mut self, messages: &[Message]) -> Option<usize> {
        let (join_result, keep_orphan) = (self.shaping.join_result, self.shaping.keep_orphan);
        let emitted_frontier = self.base + self.out.len();
        let mut patch_floor: Option<usize> = None;
        for m in messages {
            let before = self.out.len();
            match m {
                Message::LineStart(ts) => {
                    // Stamp over the resident window; `stamped` is logical, so translate by `base`.
                    let mut ws = self.window_stamped();
                    stamp_user_turns(&self.out, &mut ws, self.pending_ts, &mut self.user_times);
                    self.turn_durations.resize(self.user_times.len(), None);
                    self.stamped = self.base + ws;
                    // The outgoing `pending_ts` is the previous line's — the thinking clock's zero.
                    if self.pending_ts.is_some() {
                        self.prev_ts = self.pending_ts;
                    }
                    self.pending_ts = *ts;
                }
                // Task ops (#15) are session state, folded by the ACCUMULATOR — the
                // block fold ignores them (they produce no block; the parse_main
                // oracle never sees them either, so equivalence is untouched).
                Message::TaskOp(_) => {}
                Message::AssistantText(t) => {
                    self.out.push(Block::AssistantText(t.clone()));
                }
                Message::AssistantCutOff(t) => {
                    self.out.push(Block::AssistantCutOff(t.clone()));
                }
                Message::AssistantMessage {
                    text,
                    phase,
                    inferred,
                } => {
                    self.out.push(Block::AssistantMessage {
                        text: text.clone(),
                        phase: *phase,
                        inferred: *inferred,
                    });
                }
                Message::Thinking { text, ts } => {
                    let duration_secs = match (ts, self.prev_ts) {
                        (Some(end), Some(start)) if *end >= start => Some((end - start) as u64),
                        _ => None,
                    };
                    self.out.push(Block::Thinking {
                        text: text.clone(),
                        duration_secs,
                        tools: Vec::new(),
                    });
                }
                Message::ToolUse {
                    id,
                    name,
                    input,
                    cwd,
                } => {
                    let mut block = (self.shaping.build_tool)(id, name, input, cwd);
                    // #s1138: a call naming a file this session created carries it; a creating
                    // call waits for its result.
                    if let Some((path, creates)) =
                        self.shaping.file_call.and_then(|f| f(name, input, cwd))
                    {
                        if self.created.contains(&path) {
                            if let Block::ToolUse { own_file, .. } = &mut block {
                                *own_file = Some(path.clone());
                            }
                        }
                        if let Some(test) = creates.filter(|_| !id.is_empty()) {
                            self.creating.insert(id.clone(), (path, test));
                        }
                    }
                    // #s355: a message to another session names its recipient by the name that
                    // session wrote here under, where its `to` is only an address.
                    if let Block::ToolUse {
                        sent_to: Some(to), ..
                    } = &mut block
                    {
                        if let Some(who) = self.peer_names.get(to.as_str()) {
                            *to = who.clone();
                        } else if let Some((id, ty)) = self.agent_ids.get(to.as_str()) {
                            // A sub-agent this session spawned, written to by its id.
                            *to = sub_agent_label(id, ty);
                        }
                    }
                    self.out.push(block);
                    let rel = self.out.len() - 1;
                    let logical = self.base + rel;
                    if let Block::ToolUse { name, .. } = &self.out[rel] {
                        if name == "Skill" {
                            self.last_skill = Some(logical);
                        }
                    }
                    record_agent(&mut self.agent_ids, &self.out[rel]);
                    if !id.is_empty() {
                        self.tool_slot.insert(id.clone(), logical);
                        match self.pending_ts {
                            Some(at) => self.call_ts.insert(id.clone(), at),
                            None => self.call_ts.remove(id),
                        };
                    }
                }
                // #s1107: when a call really started, for its wait once its result joins. The
                // first for an id is kept; it draws nothing of its own.
                Message::CallStarted { id, at } => {
                    if self.started.len() >= STARTED_HELD && !self.started.contains_key(id) {
                        self.started.clear();
                    }
                    self.started.entry(id.clone()).or_insert(*at);
                }
                Message::ToolResult {
                    tool_use_id,
                    text,
                    tur,
                    is_error,
                } => {
                    // What a program printed to a TERMINAL, without the terminal (#130): a build
                    // tool that forces colour writes SGR codes into its output, and no consumer
                    // here renders them — the browser drops the ESC byte and shows the rest.
                    let text = &crate::engine::ansi::strip_ansi(text).into_owned();
                    if let Some(rel) = self.tool_slot.get(tool_use_id).map(|&i| i - self.base) {
                        join_result(&mut self.out[rel], text, tur, *is_error);
                        // #s1138: a creating call whose result is no error, and says it created
                        // the file, created it.
                        if let Some((path, test)) = self.creating.remove(tool_use_id) {
                            if created_whole(&self.out[rel], *is_error) && test(tur) {
                                self.created.insert(path.clone());
                                if let Block::ToolUse { own_file, .. } = &mut self.out[rel] {
                                    *own_file = Some(path);
                                }
                            }
                        }
                        // #s993: the call's time, from its line's to this result's.
                        if let Some(time_call) = self.shaping.time_call {
                            let called = self.call_ts.get(tool_use_id).copied();
                            if let Some(d) = call_duration(called, self.pending_ts) {
                                time_call(&mut self.out[rel], d);
                            }
                            // #s1107: and how long it waited before it ran.
                            let started = self.started.get(tool_use_id).copied();
                            record_wait(&mut self.out[rel], called, started);
                        }
                        self.started.remove(tool_use_id);
                        drop_ended_resumes(&mut self.out[rel], &self.reported, self.pending_ts);
                        note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                        // The result may have filled the spawn's `agent_id`; refresh the map so a
                        // later `AgentDone` resolves the real id (not just the `tool_use_id`).
                        record_agent(&mut self.agent_ids, &self.out[rel]);
                    } else if !text.trim().is_empty() && keep_orphan(text) {
                        self.out.push(Block::ToolResult(text.clone()));
                    }
                }
                Message::UserText { text } | Message::UserReply { text, .. } => {
                    // Content-matched delivery (#52): a user message whose text equals a PENDING
                    // queued prompt IS that prompt arriving — pop it and suppress its marker,
                    // whether or not a dequeue op was recorded. (A jdi restart re-delivers queued
                    // prompts in a fresh process without ever writing the dequeue; those stale
                    // items used to sit in the queue forever, breaking FIFO for every later pop
                    // AND pinning the durability frontier for the rest of the session.) A prompt of
                    // pictures alone (#s617) has empty words, which name no queued prompt: matched,
                    // it would take the slot a content-less enqueue holds (#s608).
                    let named = Some(text.trim()).filter(|t| !t.is_empty());
                    if let Some(pos) =
                        named.and_then(|t| self.queue.iter().position(|q| q.content == t))
                    {
                        let item = self.queue.remove(pos);
                        if let Some(mi) = item.marker_idx {
                            self.suppress.push(mi);
                        }
                    }
                    self.out.push(match m {
                        Message::UserReply { context, .. } => Block::UserReply {
                            text: text.clone(),
                            context: context.clone(),
                        },
                        _ => Block::UserText(text.clone()),
                    });
                }
                Message::UserInbox {
                    text,
                    words,
                    inbox,
                    images,
                    peer,
                } => {
                    // Delivered like any prompt: a queued copy is popped by the text it was
                    // queued under (#52), whether this arrived as the user record or the pickup.
                    // An empty text names no queued prompt (#s608), as in the `UserText` arm.
                    let named = Some(text.trim()).filter(|t| !t.is_empty());
                    if let Some(pos) =
                        named.and_then(|t| self.queue.iter().position(|q| q.content == t))
                    {
                        let item = self.queue.remove(pos);
                        if let Some(mi) = item.marker_idx {
                            self.suppress.push(mi);
                        }
                    }
                    // Only the first message with an id is the person's (#s272), its pictures
                    // offered after it; a later copy reads as the text it is, and offers none: a
                    // session's message as that session's (#s655).
                    if self.inbox_ids.insert(inbox.id.clone()) {
                        self.out.push(Block::UserInbox {
                            text: words.clone(),
                            inbox: (**inbox).clone(),
                        });
                        self.out
                            .extend(images.iter().cloned().map(Block::Attachment));
                    } else if let Some(p) = peer.as_deref() {
                        // The copy is the `PeerText` the drain saves the name from, so the live
                        // fold learns it here too, and a resumed fold names a reply alike.
                        if let Some(a) = &p.addr {
                            self.peer_names.insert(a.clone(), p.from.clone());
                        }
                        self.out.push(Block::PeerText {
                            from: p.from.clone(),
                            mode: p.mode.clone(),
                            text: p.text.clone(),
                            addr: p.addr.clone(),
                            relay: None,
                        });
                    } else {
                        self.out.push(Block::UserText(text.clone()));
                    }
                }
                Message::AccountNotice {
                    text,
                    notice,
                    mid_turn,
                } => {
                    // Delivered like any prompt: a queued copy is popped by the text it was
                    // queued under (#52), whether this arrived as the user record or the pickup.
                    let named = Some(text.trim()).filter(|t| !t.is_empty());
                    if let Some(pos) =
                        named.and_then(|t| self.queue.iter().position(|q| q.content == t))
                    {
                        let item = self.queue.remove(pos);
                        if let Some(mi) = item.marker_idx {
                            self.suppress.push(mi);
                        }
                    }
                    // Only the first notice with an id is the tool's (#s754); a later copy reads
                    // as the text it is, a prompt like any other.
                    if self.notice_ids.insert(notice.id.clone()) {
                        if !*mid_turn {
                            let turn = self.user_times.len();
                            self.notice_turns.retain(|mark| mark.turn == turn);
                            self.notice_turns.push(NoticeMark {
                                turn,
                                at: self.pending_ts,
                            });
                        }
                        self.out.push(Block::AccountNotice {
                            text: text.clone(),
                            notice: (**notice).clone(),
                        });
                    } else {
                        self.out.push(Block::UserText(text.clone()));
                    }
                }
                Message::PeerText {
                    from,
                    mode,
                    text,
                    queued,
                    addr,
                    relay,
                } => {
                    if let Some(a) = addr {
                        self.peer_names.insert(a.clone(), from.clone());
                    }
                    // Picked up from the queue mid-turn: pop its item by the raw text it was
                    // queued under (#52's content match). A peer enqueue draws no marker, so
                    // there is nothing to suppress; the pop keeps FIFO and the durability
                    // frontier right for the prompts behind it.
                    if let Some(raw) = queued {
                        if let Some(pos) = self.queue.iter().position(|q| q.content == raw.trim()) {
                            let item = self.queue.remove(pos);
                            if let Some(mi) = item.marker_idx {
                                self.suppress.push(mi);
                            }
                        }
                    }
                    self.out.push(Block::PeerText {
                        from: from.clone(),
                        mode: mode.clone(),
                        text: text.clone(),
                        addr: addr.clone(),
                        relay: relay.clone(),
                    });
                }
                Message::SystemNote {
                    text,
                    kind: crate::engine::message::NoteKind::TaskNotice,
                } => {
                    self.out.push(Block::TaskNotice(text.clone()));
                }
                Message::SystemNote { text, .. } => {
                    self.out.push(Block::ToolResult(text.clone()));
                }
                Message::TaskDelivery(row) => self.out.push(Block::TaskDelivery(row.clone())),
                Message::Refused { id, category } => {
                    self.refused.insert(id.clone(), category.clone());
                }
                // #s378: the note under the reply it names; a note naming a reply this fold never
                // met is the result line it always was.
                Message::SandboxOn => self.sandbox_on = true,
                // #s381: an inside run says the sandbox was on; an outside run, once the fold knows
                // it was, marks the call it belongs to.
                Message::SandboxRun {
                    tool_use_id,
                    inside,
                } => {
                    if *inside {
                        self.sandbox_on = true;
                    } else if self.sandbox_on {
                        if let Some(rel) = self.tool_slot.get(tool_use_id).map(|&i| i - self.base) {
                            if let Block::ToolUse { execution, .. } = &mut self.out[rel] {
                                execution
                                    .get_or_insert(crate::model::ToolExecution {
                                        status: None,
                                        exit_code: None,
                                        duration: None,
                                        outside_sandbox: false,
                                        hidden_failure: None,
                                        stop_timing_unknown: false,
                                        wait: None,
                                        allowed_by_hook: false,
                                    })
                                    .outside_sandbox = true;
                                note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                            }
                        }
                    }
                }
                // #s1398: a hook said yes to the prompt this call raised.
                Message::AllowedByHook { tool_use_id } => {
                    if let Some(rel) = self.tool_slot.get(tool_use_id).map(|&i| i - self.base) {
                        if mark_allowed_by_hook(&mut self.out[rel]) {
                            note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                        }
                    }
                }
                // #s594: a call refused before it ran reads Declined, not Failed.
                Message::ToolDeclined {
                    tool_use_id,
                    words,
                    warning,
                } => {
                    if let Some(rel) = self.tool_slot.get(tool_use_id).map(|&i| i - self.base) {
                        if decline(&mut self.out[rel], words.as_deref(), warning.as_deref()) {
                            note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                        }
                    }
                }
                // #s600: a call a hook or a rule stopped before it ran reads Blocked, not Failed.
                Message::ToolBlocked {
                    tool_use_id,
                    reason,
                } => {
                    if let Some(rel) = self.tool_slot.get(tool_use_id).map(|&i| i - self.base) {
                        if mark_blocked(&mut self.out[rel], reason.as_deref()) {
                            note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                        }
                    }
                }
                // #s949: a call the person stopped while it ran reads Cancelled, not Failed; so
                // does one whose session ended under it (#s1114), its timing unknown.
                Message::ToolStopped {
                    tool_use_id,
                    timing_unknown,
                } => {
                    if let Some(rel) = self.tool_slot.get(tool_use_id).map(|&i| i - self.base) {
                        if mark_stopped(&mut self.out[rel], *timing_unknown) {
                            note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                        }
                    }
                }
                // #s843: a note saying the client kept nothing of the reply is the mark with no
                // reply met, and no category to read.
                Message::RefusedNote {
                    id,
                    text,
                    kept_nothing,
                } => {
                    let stop = self.refused.remove(id).or(kept_nothing.then_some(None));
                    self.out.push(match stop {
                        Some(category) => Block::SafetyStop {
                            category,
                            note: text.clone(),
                        },
                        None => Block::ToolResult(text.clone()),
                    });
                }
                // #s470: the API-error form of the same stop folds the same way.
                Message::RefusedError { id, text } => match self.refused.remove(id) {
                    Some(category) => self.out.push(Block::SafetyStop {
                        category,
                        note: text.clone(),
                    }),
                    None => self.out.push(Block::ToolResult(text.clone())),
                },
                Message::ReplyRecord { uuid } => {
                    self.replies
                        .push((uuid.clone(), self.base + self.out.len()));
                }
                // #s500: the reply the client withdrew, folded under the note's mark, where the
                // note names exactly what it drew; otherwise the note is the result line it was.
                Message::RetryNote { ids, text } => match self.withdrawn_from(ids) {
                    Some(lo) => {
                        // #s1221: a row that came among them is not the reply's: it stays.
                        let mut reply = Vec::new();
                        for (rel, b) in self.out.iter().enumerate().skip(lo - self.base) {
                            if !b.is_unstated_row() {
                                self.suppress.push(self.base + rel);
                                reply.push(b.clone());
                            }
                        }
                        self.out.push(Block::Withdrawn {
                            note: text.clone(),
                            reply,
                        });
                    }
                    None => self.out.push(Block::ToolResult(text.clone())),
                },
                Message::CompactBoundary {
                    trigger,
                    pre_tokens,
                    post_tokens,
                } => {
                    self.out.push(Block::Compaction {
                        trigger: *trigger,
                        pre_tokens: *pre_tokens,
                        post_tokens: *post_tokens,
                        summary: String::new(),
                        cause: None,
                        kept: None,
                    });
                }
                Message::CompactUsage {
                    pre_tokens,
                    post_tokens,
                } => {
                    // Codex writes the post-compaction occupancy in the next usage snapshot,
                    // after non-rendering world/turn context records. In block order this is
                    // still adjacent to its boundary, so update exactly that last divider and
                    // never risk attaching the figures to an unrelated older compaction.
                    let last_logical = (self.base + self.out.len()).checked_sub(1);
                    if let Some(Block::Compaction {
                        pre_tokens: before,
                        post_tokens: after,
                        ..
                    }) = self.out.last_mut()
                    {
                        *before = *pre_tokens;
                        *after = *post_tokens;
                        if let Some(logical) = last_logical {
                            note_patch(&mut patch_floor, logical, emitted_frontier);
                        }
                    }
                }
                Message::CompactSummary { text, kept } => {
                    // The prose half joins the divider it follows (#108, #s1469). The client
                    // writes the files a compaction puts back between the boundary and the
                    // summary, so the back-reference reaches over attachments and task rows and
                    // nothing else. Measured on maunakea, 2026-12-31, client 2.1.358: of 1,071
                    // summaries none was the record right after its boundary, and 804 had up to
                    // 10 `compact_file_reference` records before them, the only ones between
                    // that draw a block; never a loose note, so this does not reach over one.
                    // Any other block (work, a prompt), a divider that has its summary, or a later
                    // boundary's own divider stops it: it can neither pin the frontier nor fill an
                    // unrelated older divider (#108's two properties). Nothing is remembered for
                    // an empty divider, and the walk stops at any block that opens a turn, so it
                    // reaches only into the open one, which is never made durable before this.
                    // A summary with no divider stands alone as a result block, ending with the
                    // line that says what was kept.
                    let divider = self
                        .out
                        .iter()
                        .rposition(|b| !b.is_task_row() && !matches!(b, Block::Attachment(_)))
                        .filter(|&rel| {
                            matches!(&self.out[rel],
                                Block::Compaction { summary, .. } if summary.is_empty())
                        });
                    match divider {
                        Some(rel) => {
                            if let Block::Compaction {
                                summary,
                                kept: listed,
                                ..
                            } = &mut self.out[rel]
                            {
                                *summary = text.clone();
                                *listed = *kept;
                                // A block already handed to a reader just changed: without this
                                // the divider would expand to nothing until some later edit
                                // forced a re-render (the #54/#61 failure class).
                                note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                            }
                        }
                        None => self.out.push(Block::ToolResult(
                            match kept.and_then(crate::model::KeptMessages::line) {
                                Some(line) => format!("{text}\n\n{line}"),
                                None => text.clone(),
                            },
                        )),
                    }
                }
                Message::CompactCause { cause: why } => {
                    // #s828: the notice comes a few records after its boundary, and between them
                    // the client writes back what the compaction kept: the files (attachments)
                    // and the session's context, of which the model in use folds to a loose note
                    // (measured: 12 notices in 6 transcripts, each 14 to 16 lines on, nothing
                    // else folded between). So the back-reference reaches over attachments and
                    // loose notes and nothing else: any other block (work, a prompt) means this
                    // notice follows no divider, and a later compaction's own boundary stops it
                    // before an older one. Accepted, never measured: a notice with no boundary
                    // of its own, after an automatic divider no notice followed with only notes
                    // between (an API error, a hook's), would be given to that divider. Only an
                    // automatic compaction takes one; one asked for by hand was not the client's
                    // doing. The divider is in the open window, since nothing between them opens
                    // a turn.
                    let at = self.out.iter().rposition(|b| {
                        !b.is_task_row()
                            && !matches!(b, Block::Attachment(_) | Block::ToolResult(_))
                    });
                    if let Some(rel) = at {
                        if let Block::Compaction {
                            cause,
                            trigger: CompactTrigger::Auto,
                            ..
                        } = &mut self.out[rel]
                        {
                            if cause.is_none() {
                                *cause = Some(*why);
                                // A divider a reader already holds just changed (#54/#61).
                                note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                            }
                        }
                    }
                }
                Message::SkillBody { text, fallback } => {
                    // L1 detected the skill body; the fold nests it into the most recent `Skill`
                    // block **in the open turn**, falling back to a loose result block.
                    //
                    // The turn bound is what makes the back-reference honest. A skill's body
                    // arrives with its call — 27 of 32 across real transcripts are two lines
                    // later — so reaching back past a user turn never finds the right block, only
                    // an unrelated older one. The reaching cases are all the same shape: jdi
                    // injects a `jdi-handoff` body with no `Skill` call at all, and unbounded it
                    // nested thousands of lines back into whatever skill happened to come last.
                    let turn_start = self.out.iter().rposition(|b| b.opens_turn()).unwrap_or(0);
                    let target = self
                        .last_skill
                        .map(|i| i - self.base)
                        .filter(|&rel| rel >= turn_start);
                    if attach_skill_body(&mut self.out, target, text) {
                        // Nested into the existing `Skill` block — a back-patch of that block.
                        if let Some(ls) = self.last_skill {
                            note_patch(&mut patch_floor, ls, emitted_frontier);
                        }
                    } else if !fallback.is_empty() {
                        self.out.push(Block::ToolResult(fallback.clone()));
                    }
                }
                Message::Command { name, args, output } => {
                    self.out.push(Block::Command {
                        name: name.clone(),
                        args: args.clone(),
                        output: output
                            .iter()
                            .map(|o| crate::engine::ansi::strip_ansi(o).into_owned())
                            .collect(),
                    });
                }
                Message::CommandStdout { text } => {
                    // A slash command's own stdout is written with its terminal styling — the
                    // dim pair around "Compacted (ctrl+o to see full summary)" is what the owner
                    // saw rendered as `[2m…[22m` (#130).
                    let text = &crate::engine::ansi::strip_ansi(text).into_owned();
                    // Attach to the command it follows, else show it command-less.
                    let last_logical = (self.base + self.out.len()).checked_sub(1);
                    if let Some(Block::Command { output, .. }) = self.out.last_mut() {
                        output.push(text.clone());
                        if let Some(logical) = last_logical {
                            note_patch(&mut patch_floor, logical, emitted_frontier);
                        }
                    } else {
                        self.out.push(Block::Command {
                            name: String::new(),
                            args: String::new(),
                            output: vec![text.clone()],
                        });
                    }
                }
                Message::AttachmentPrompt { text } => {
                    // The pickup stamp of a queued prompt — usually the ONLY record of a
                    // mid-turn typed prompt, rendered as the user turn right here (its
                    // chronological pickup point). But when the prompt already rendered as
                    // a real user turn (see `QueueItem::rendered`), this stamp is redundant
                    // — emitting it would show the turn twice (#88). Consume the pending
                    // item (suppressing its marker) or the popped item's note; emit only
                    // if the prompt is new.
                    let t = text.trim();
                    // #s617: a pickup of pictures alone (empty words) takes no queued prompt.
                    // A pending prompt's `⧗ queued:` marker is consumed by its pickup; the
                    // pickup itself ALWAYS renders its turn. A prompt that also arrived as a
                    // real `user` event earlier was submitted twice by the human (measured:
                    // 3 of 1859 enqueues, 3s-6m30s apart — a person retyping, not one
                    // submission logged twice), so both submissions are shown.
                    if let Some(pos) = (!t.is_empty())
                        .then(|| self.queue.iter().position(|q| q.content == t))
                        .flatten()
                    {
                        let item = self.queue.remove(pos);
                        if let Some(mi) = item.marker_idx {
                            self.suppress.push(mi);
                        }
                    }
                    self.out.push(Block::UserText(text.clone()));
                }
                Message::Attachment(att) => {
                    let mut att = att.clone();
                    let mut listed = None;
                    if att.kind == AttachmentKind::File && self.gives(&att) {
                        att.given = true;
                        listed = self.listed(&att);
                    }
                    match listed {
                        // The Qoder app lists such a file in the prompt too: one card for it, the
                        // one that holds its text as it was sent.
                        Some(rel) => {
                            self.out[rel] = Block::Attachment(att);
                            note_patch(&mut patch_floor, self.base + rel, emitted_frontier);
                        }
                        None => self.out.push(Block::Attachment(att)),
                    }
                }
                // #s836, #s838: the prompt is the last block that is not one of its attachments,
                // and only the person's own prompt block can be given to.
                Message::Mentions(names) => {
                    self.named = self
                        .out
                        .iter()
                        .rposition(|b| !matches!(b, Block::Attachment(_)) && !b.is_unstated_row())
                        .filter(|&i| {
                            matches!(
                                self.out[i],
                                Block::UserText(_)
                                    | Block::UserReply { .. }
                                    | Block::UserInbox { .. }
                            )
                        })
                        .map(|i| (self.base + i, names.clone()));
                }
                Message::ImagePaths { paths } => self.patch_image_paths(paths),
                Message::Completion {
                    tool_use_id,
                    task_id,
                    status,
                    description,
                    result,
                } => {
                    // L1 already parsed the notification; the fold only places the `AgentDone`
                    // block. No status back-patch onto the spawn — the terminal status is
                    // derived by the `sub_agents` index from this finish event (two durable
                    // events), so the spawn/finish blocks stay immutable. The spawn's real
                    // id/type are resolved here from the running `agent_ids` map (populated as the
                    // spawn was emitted), so no finalize-time scan over the — possibly dropped —
                    // spawn block is needed.
                    let key = if !task_id.is_empty() {
                        task_id.clone()
                    } else {
                        tool_use_id.clone()
                    };
                    let (agent_id, agent_type) = match self.agent_ids.get(&key) {
                        Some((real_id, ty)) => (real_id.clone(), ty.clone()),
                        None => (key, String::new()),
                    };
                    if let Some(at) = self.pending_ts {
                        self.reported.insert(agent_id.clone(), at);
                    }
                    self.out.push(Block::AgentDone {
                        agent_id,
                        agent_type,
                        description: description.clone(),
                        // #26 class: a completion whose `<status>` word we don't recognize is
                        // NOT a success — read it as the honest terminal `Unknown`, never a
                        // false `Completed`.
                        status: status.unwrap_or(AgentStatus::Unknown),
                        result: result.clone(),
                    });
                }
                Message::TurnDuration { ms, at } => {
                    let secs = *ms / 1000;
                    // It CLOSES the turn it describes, so it lands on the head already stamped.
                    // `user_times` is whole-session and never truncated by the window, so the
                    // last entry is that head however much has already been committed.
                    //
                    // Unless the head was written a moment ago: 6 records in 3,444 arrive within
                    // a millisecond or two of a turn head, in the burst the client writes when a
                    // queued prompt is picked up, and they carry the OUTGOING turn's duration
                    // (measured: 19s to 149s against a head 2-16ms old). A turn cannot have
                    // taken a minute if it opened 10 ms ago, so those are dropped rather than
                    // shown against the wrong turn — a missing chip is honest, a wrong one lies.
                    let fresh = match (at, self.user_times.last().copied().flatten()) {
                        (Some(at), Some(head)) => at - head < 1.0 && secs > 1,
                        _ => false,
                    };
                    if !fresh {
                        // After a notice (#s754), the duration of its own work is added to the
                        // turn it joins. Which one that is goes by when the work BEGAN, the
                        // duration's time less its milliseconds: work that began before the notice
                        // is the work it followed, folded as ever (Claude Code writes that work's
                        // duration just before or just after a notice it delivers as the work
                        // ends), and the first that began with the notice or later is the
                        // notice's, however short. A turn's clock starts a few ms ahead of its
                        // prompt's record (measured over one Mac's transcripts: typed prompts
                        // 55 ms ahead at the first percentile, queued ones 10 to 38 ms), so half
                        // a second is slack enough. A duration or a notice with no time is the
                        // notice's. With two notices waiting, the older is asked: its own work
                        // ends first.
                        let turn = self.user_times.len();
                        let joins = match self.notice_turns.first() {
                            Some(mark) if mark.turn == turn => !matches!(
                                (at, mark.at),
                                (Some(at), Some(since)) if at - *ms as f64 / 1000.0 < since - NOTICE_SLACK
                            ),
                            _ => false,
                        };
                        if joins {
                            self.notice_turns.remove(0);
                        }
                        if let Some(slot) = self.turn_durations.last_mut() {
                            *slot = Some(match *slot {
                                Some(had) if joins => had + secs,
                                _ => secs,
                            });
                        }
                    }
                }
                Message::QueueOp {
                    op, content, prose, ..
                } => match op {
                    QueueOpKind::Enqueue => {
                        if let Some(c) = content {
                            let marker_idx = if *prose {
                                self.out.push(Block::QueueEvent {
                                    text: c.trim().to_string(),
                                });
                                Some(self.base + self.out.len() - 1)
                            } else {
                                None
                            };
                            self.queue.push(QueueItem {
                                content: c.trim().to_string(),
                                marker_idx,
                            });
                        } else {
                            // An enqueue with no content holds its place (#s608): Claude Code
                            // writes one for an image-only message, then a content-less pop for
                            // it. Without its slot that pop took the prompt queued behind it (69
                            // pops on one machine), whose marker then went early.
                            self.queue.push(QueueItem {
                                content: String::new(),
                                marker_idx: None,
                            });
                        }
                    }
                    QueueOpKind::Remove | QueueOpKind::Dequeue => {
                        let popped = match content.as_deref().map(str::trim) {
                            Some(c) => self
                                .queue
                                .iter()
                                .position(|q| q.content == c)
                                .map(|i| self.queue.remove(i)),
                            None if !self.queue.is_empty() => Some(self.queue.remove(0)),
                            None => None,
                        };
                        // A popped prompt's marker ALWAYS collapses (#52): dequeue means the
                        // prompt is delivered as a real user message (Claude Code shows only that
                        // one message — even for type-ahead with agent work in between); remove
                        // means the user withdrew it (Claude Code drops the bubble). Either way
                        // the pending marker has nothing left to mark.
                        if let Some(item) = popped {
                            if let Some(mi) = item.marker_idx {
                                self.suppress.push(mi);
                            }
                        }
                    }
                    QueueOpKind::PopAll => {
                        // The queue was EMPTIED, not popped (#242): drop EVERY outstanding marker,
                        // not just the one `content` names. The record names a single item — the
                        // one being edited — while removing all of them, so folding it as a
                        // `Remove` would leave the others marked pending for the rest of the
                        // session. Suppression stays safe for N markers at once because
                        // `poll_delta` derives `changed_from` from a common-prefix diff over the
                        // provisional region, not from a single patch index, and a turn holding a
                        // live marker is kept resident until its marker is resolved.
                        for item in std::mem::take(&mut self.queue) {
                            if let Some(mi) = item.marker_idx {
                                self.suppress.push(mi);
                            }
                        }
                    }
                },
            }
            // #s912: the reports a receipt is weighed against are the current turn's.
            if self
                .out
                .get(before..)
                .is_some_and(|new| new.iter().any(Block::opens_turn))
            {
                self.reported.clear();
            }
        }
        self.finalize_completed();
        // Stamp the remaining records once per batch, including a turn opened on its last line.
        // This keeps the turn count available in O(1) without cloning/finalizing the open window.
        let mut ws = self.window_stamped();
        stamp_user_turns(&self.out, &mut ws, self.pending_ts, &mut self.user_times);
        self.turn_durations.resize(self.user_times.len(), None);
        self.stamped = self.base + ws;
        patch_floor
    }

    /// Drop the completed turns behind the open window: finalize (group + suppress) every turn
    /// before the **last** user-turn boundary and move the result into `durable`, then discard those
    /// raw blocks from `out` and advance `base`. Content stays O(turn); the durable prefix grows.
    /// A no-op until at least one full turn has closed.
    ///
    /// **The frontier cannot freeze.** Every back-reference that holds blocks resident is bounded:
    /// the skill body's by the open turn (see the `SkillBody` arm), the queue marker's by
    /// [`MAX_PINNED_TURNS`] below. That is a property, not a hope — an unbounded one froze the
    /// frontier at 65% of a 107 MB transcript for the remaining 219 turns.
    fn finalize_completed(&mut self) {
        // The open turn starts at the last user-turn boundary in the window; everything before it is
        // complete. Nothing to drop if there's no boundary, or the only turn is the open one.
        let Some(mut k) = self.out.iter().rposition(|b| b.opens_turn()) else {
            return;
        };
        // No `last_skill` pin here. It used to cap the drop at the turn holding the last `Skill`,
        // because a body could still nest into it from any later turn — and since the pin also
        // stopped `base` from ever passing that index, nothing could clear it: ONE skill call
        // froze the frontier for the rest of the session. Bounding the nest to the open turn (see
        // the `SkillBody` arm) removes the reason: a `Skill` in a COMPLETED turn can no longer
        // receive a body, and the open turn is never drained anyway.
        if let Some(pin) = self.queue_pin(k) {
            k = pin;
        }
        if k == 0 {
            return;
        }
        // Stamp any not-yet-stamped user turns BEFORE the frontier advances past them. Normally a
        // turn is stamped by its own line's `LineStart` long before it commits (the commit needs
        // the NEXT user line, whose LineStart stamps first) — but ONE line can carry several user
        // text items, so the second turn closes the first *within the same batch*, ahead of any
        // later LineStart. Without this, that turn would drain unstamped: its timestamp lost and
        // `stamped` left BEHIND `base`, wrapping the `stamped - base` window math (the QoderWork
        // panic, #56). Uses `pending_ts` — exactly the value the next LineStart would stamp with.
        let mut ws = self.window_stamped();
        stamp_user_turns(&self.out, &mut ws, self.pending_ts, &mut self.user_times);
        self.turn_durations.resize(self.user_times.len(), None);
        self.stamped = self.base + ws;
        // Drain the completed raw blocks [0..k) from the window front.
        let drained: Vec<Block> = self.out.drain(0..k).collect();
        // Apply the suppression flagged for this range (logical indices in [base, base+k)), then
        // finalize (group) and append to the durable prefix.
        let lo = self.base;
        let hi = self.base + k;
        let drop: HashSet<usize> = self
            .suppress
            .iter()
            .copied()
            .filter(|&i| (lo..hi).contains(&i))
            .collect();
        let raw: Vec<Block> = drained
            .into_iter()
            .enumerate()
            .filter(|(off, _)| !drop.contains(&(lo + off)))
            .map(|(_, b)| b)
            .collect();
        let finalized = (self.shaping.finish_turns)(raw);
        self.durable.extend(finalized);
        // Advance the frontier and retire indices that pointed into the dropped turns.
        self.base = hi;
        self.suppress.retain(|&i| i >= self.base);
        self.tool_slot.retain(|_, &mut v| v >= self.base);
        let slots = &self.tool_slot;
        self.call_ts.retain(|id, _| slots.contains_key(id));
        self.replies.retain(|&(_, i)| i >= self.base);
        if matches!(self.last_skill, Some(i) if i < self.base) {
            self.last_skill = None;
        }
    }

    /// Where a pending queued prompt caps the drop, or `None` for no constraint.
    ///
    /// A pending `⧗ queued:` marker may still be **suppressed** when its prompt is picked up, and
    /// suppression can only remove a block that is still resident — so the turn holding the
    /// oldest live marker is kept. Only that turn: this used to be a blanket "commit nothing
    /// while anything is pending", which threw away every completed turn before the marker too.
    /// An item with no marker (`prose == false` — nothing visible was emitted) constrains
    /// nothing.
    ///
    /// **Bounded by [`MAX_PINNED_TURNS`].** A prompt whose pickup is never recorded — a jdi
    /// restart re-delivers it in a fresh process, and the content-match fallback can miss —
    /// would otherwise pin its turn for the rest of the session. Past the bound the pin is
    /// dropped and the marker commits; a pickup after that cannot un-draw it, so a stale
    /// `⧗ queued:` line stays visible. That is a local, one-line artifact in a rare case, against
    /// a frontier that never advances again in a case that is not rare at all.
    /// #324: the saved originals of the latest prompt's images, onto those images. The prompt is
    /// the last user-text block still in the open window (the turn it opened has not committed:
    /// the paths arrive a record or two after it), and its images are the image attachments
    /// written with it — the run directly before and after its text, in order. A path goes onto
    /// an image only when the counts agree and the image has none; otherwise nothing is patched,
    /// since a path on the wrong image would offer the wrong file.
    fn patch_image_paths(&mut self, paths: &[String]) {
        let is_image =
            |b: &Block| matches!(b, Block::Attachment(a) if a.kind == AttachmentKind::Image);
        let Some(prompt) = self.out.iter().rposition(|b| {
            matches!(
                b,
                Block::UserText(_) | Block::UserReply { .. } | Block::UserInbox { .. }
            )
        }) else {
            return;
        };
        let mut first = prompt;
        while first > 0 && is_image(&self.out[first - 1]) {
            first -= 1;
        }
        let mut last = prompt;
        while last + 1 < self.out.len() && is_image(&self.out[last + 1]) {
            last += 1;
        }
        let images: Vec<usize> = (first..=last).filter(|&i| is_image(&self.out[i])).collect();
        if images.len() != paths.len() {
            return;
        }
        for (i, path) in images.into_iter().zip(paths) {
            if let Block::Attachment(a) = &mut self.out[i] {
                if a.path.is_none() {
                    a.path = Some(path.clone());
                }
            }
        }
    }

    /// Where the reply a retry note withdraws begins (#s500), as a logical index: only when the
    /// records it names are exactly the last ones this window met, and everything they and
    /// anything after them drew up to the note is thinking or prose ([`withdrawable`]). Any other
    /// note (a record never met, one further back, a run holding a call, a turn's opening or a
    /// result) leaves `None`, and the note is the result line it was.
    fn withdrawn_from(&self, ids: &[String]) -> Option<BlockIndex> {
        let at = withdrawn_run(&self.replies, ids)?;
        let rel = at.checked_sub(self.base)?;
        self.out[rel..]
            .iter()
            .all(|b| withdrawable(b) || b.is_unstated_row())
            .then_some(at)
    }

    fn queue_pin(&self, k: usize) -> Option<usize> {
        let oldest = self
            .queue
            .iter()
            .filter_map(|q| q.marker_idx)
            .min()
            .and_then(|i| i.checked_sub(self.base))?; // below `base` ⇒ already committed
        if oldest >= k {
            return None; // the marker is in the open turn, which is never drained
        }
        let pinned = self.out[..=oldest]
            .iter()
            .rposition(|b| b.opens_turn())
            .unwrap_or(0);
        let lag = self.out[pinned..k]
            .iter()
            .filter(|b| b.opens_turn())
            .count();
        (lag <= MAX_PINNED_TURNS).then_some(pinned)
    }

    /// Assemble the full presentable block list: the finalized `durable` prefix followed by the
    /// finalized open window (suppression applied window-relative). Because `base` always sits at a
    /// user-turn boundary and `finish_turns` distributes over such boundaries, this equals a single
    /// global finalize of the whole raw stream.
    /// The whole finalized stream (`durable ++ finalize_open(open)`) — the pre-C2 combined view.
    /// Reference-only now: production splits this into `drain_committed` + `open_snapshot` so
    /// the replayer never holds the durable prefix. Kept for the equivalence oracles.
    fn assemble(&self, open: Vec<Block>) -> Vec<Block> {
        let mut all = self.durable.clone();
        all.extend(self.finalize_open(open));
        all
    }

    /// Finalize just the open window: apply the remaining (window-relative) suppression, then
    /// `finish_turns` — **without** the `durable` prefix. This is the committed/open split point:
    /// `assemble` = `durable ++ finalize_open(open)`, and the accumulator combines its own drained
    /// committed blocks with this.
    fn finalize_open(&self, mut open: Vec<Block>) -> Vec<Block> {
        let drop: HashSet<usize> = self
            .suppress
            .iter()
            .filter(|&&i| i >= self.base)
            .map(|&i| i - self.base)
            .collect();
        if !drop.is_empty() {
            let mut i = 0usize;
            open.retain(|_| {
                let keep = !drop.contains(&i);
                i += 1;
                keep
            });
        }
        (self.shaping.finish_turns)(open)
    }

    /// `stamped` translated into the resident window — with the invariant `stamped >= base`
    /// asserted in debug and SATURATED in release: even if a future fold path lets a turn commit
    /// unstamped again (#56), the window math degrades (re-stamps from the window start) instead
    /// of wrapping to `usize::MAX` and panicking the viewer on a foreign transcript.
    fn window_stamped(&self) -> usize {
        debug_assert!(
            self.stamped >= self.base,
            "stamped ({}) fell behind base ({}) — a turn committed unstamped",
            self.stamped,
            self.base
        );
        self.stamped.saturating_sub(self.base)
    }

    /// Take the finalized **committed** blocks accumulated since the last drain (the turns that
    /// crossed the durability frontier), removing them from the replayer — so its resident content
    /// stays O(turn). The `SessionAccumulator` drains after each `apply` and `put`s each block once.
    pub(crate) fn drain_committed(&mut self) -> Vec<Block> {
        std::mem::take(&mut self.durable)
    }

    /// The finalized **open** window (the still-provisional tail) + the full per-turn timestamps
    /// (pending stamps flushed) — the non-consuming complement to `drain_committed`. The
    /// accumulator's snapshot is `committed ++ open_snapshot().0`.
    /// The per-turn timestamps stamped so far (committed turns final). Borrowed by the
    /// accumulator's drain so a projection store can index times at `put` time (#74).
    /// Seed a resumed fold (#96 §6.3). `base`/`stamped` start at **0**, not `committed_len`:
    /// `stamped` is raw-logical (like `base`) while `committed_len` counts *finalized* blocks,
    /// and `coalesce_spans` collapses runs — so the two differ, and setting `stamped` to the
    /// finalized count makes `window_stamped()` exceed `out.len()` and the first `LineStart`
    /// slice out of range. `base`'s absolute value never escapes the replayer, so rebasing is
    /// sound.
    ///
    /// The fold state comes from the restored meta `mm` (its spawns, the relayed messages taken,
    /// the senders by address, the turn times and durations); the clocks from the resume point.
    pub(crate) fn reseed(
        &mut self,
        mm: &crate::engine::meta_stream::MaterializedMeta,
        prev_ts: Option<EpochSeconds>,
        pending_ts: Option<EpochSeconds>,
    ) {
        self.agent_ids = mm.agent_ids.clone();
        // #s838: a resume folds the prompt's line again, with its names.
        self.named = None;
        self.inbox_ids = mm.inbox_ids.iter().cloned().collect();
        self.notice_ids = mm.notice_ids.iter().cloned().collect();
        self.peer_names = mm
            .peer_names
            .iter()
            .map(|(a, n)| (a.clone(), n.clone()))
            .collect();
        self.created = mm.created_files.clone();
        self.creating.clear();
        self.refused = mm.refused.clone();
        self.sandbox_on = mm.sandbox_on;
        self.turn_durations = mm.turn_durations.clone();
        self.turn_durations.resize(mm.user_times.len(), None);
        self.user_times = mm.user_times.clone();
        self.prev_ts = prev_ts;
        self.pending_ts = pending_ts;
        self.base = 0;
        self.stamped = 0;
        self.out.clear();
        self.durable.clear();
        // #s1107: the call-starts held as of the resume point, which can fall between one and its
        // call's record (a queued prompt picked up there).
        self.started = mm.started.clone();
    }

    /// Whether the fold knows the transcript ran with the Bash sandbox on (#s381) — the gauge
    /// the builder captures at each resume point.
    pub(crate) fn sandbox_on(&self) -> bool {
        self.sandbox_on
    }

    /// The call-starts held for calls whose results have not joined (#s1107) — the state the
    /// builder captures at each resume point.
    pub(crate) fn started(&self) -> &BTreeMap<String, EpochSeconds> {
        &self.started
    }

    /// Whether the person gave this file with their prompt (#s836, #s838): it comes right after
    /// the prompt [`Message::Mentions`] named, with nothing between but attachments, and one of
    /// those names names it.
    fn gives(&self, att: &Attachment) -> bool {
        let Some((at, names)) = &self.named else {
            return false;
        };
        let Some(after) = at.checked_sub(self.base).map(|i| i + 1) else {
            return false;
        };
        self.out.get(after..).is_some_and(|run| {
            run.iter()
                .all(|b| matches!(b, Block::Attachment(_)) || b.is_unstated_row())
        }) && names.iter().any(|n| att.named_by(n))
    }

    /// Where the prompt's own list already put the file `att` holds: a card the person gave with a
    /// path and no text, among those right after the prompt [`Replayer::gives`] just matched.
    fn listed(&self, att: &Attachment) -> Option<usize> {
        let after = self.named.as_ref()?.0.checked_sub(self.base)? + 1;
        let run = self.out.get(after..)?;
        let at = run.iter().position(|b| {
            matches!(b, Block::Attachment(a) if a.given
                && a.path == att.path
                && matches!(a.content, AttachmentContent::None))
        })?;
        Some(after + at)
    }

    /// The stopped replies nothing has named yet (#s378, #s470) — the gauge the builder captures
    /// at each resume point.
    pub(crate) fn refused(&self) -> &BTreeMap<String, Option<String>> {
        &self.refused
    }

    /// Raw-logical index one past the last emitted block — `base + out.len()`. The builder
    /// captures this at a line's start to learn whether that line went on to author anything
    /// (#96 §6.1); a flagged line that authors nothing must not enter the boundary deque.
    pub(crate) fn raw_len(&self) -> usize {
        self.base + self.out.len()
    }
    /// The durability frontier in raw-logical space — the index of `out[0]`.
    pub(crate) fn base(&self) -> usize {
        self.base
    }
    /// The thinking clock's zero (#96): a `Thinking`'s duration measures from the previous
    /// event line, so a resume must restore it or the first re-read line renders `None`.
    pub(crate) fn prev_ts(&self) -> Option<EpochSeconds> {
        self.prev_ts
    }
    /// The current line's timestamp — what stamps the turns that line authors.
    pub(crate) fn pending_ts(&self) -> Option<EpochSeconds> {
        self.pending_ts
    }

    pub(crate) fn user_times(&self) -> &[Option<EpochSeconds>] {
        &self.user_times
    }

    /// Number of turns seen, including open turns; `apply` stamps each batch before returning.
    pub(crate) fn turn_count(&self) -> usize {
        self.user_times.len()
    }

    /// Whether a notice from agent-accounts was the tool's anywhere so far (#s754). Before the
    /// first turn, it is what makes the answers to it the session's.
    pub(crate) fn notice_seen(&self) -> bool {
        !self.notice_ids.is_empty()
    }

    pub(crate) fn turn_durations(&self) -> &[Option<u64>] {
        &self.turn_durations
    }

    pub(crate) fn open_snapshot(&self) -> (Vec<Block>, Vec<Option<EpochSeconds>>) {
        let open = self.out.clone();
        let mut user_times = self.user_times.clone();
        let mut ws = self.window_stamped();
        stamp_user_turns(&open, &mut ws, self.pending_ts, &mut user_times);
        (self.finalize_open(open), user_times)
    }

    /// Finalize (consuming): final user-turn flush + completions + the agent `finish`.
    /// Returns the grouped blocks and the per-turn timestamps. Test-only now — production
    /// finalizes non-consumingly via [`snapshot`](Self::snapshot) (the `SessionAccumulator` folds
    /// incrementally and re-snapshots), so this consuming path is exercised only by the
    /// equivalence oracles (cross-crate via the seam, #87).
    #[doc(hidden)]
    pub fn into_blocks(mut self) -> (Vec<Block>, Vec<Option<EpochSeconds>>) {
        let mut ws = self.window_stamped();
        stamp_user_turns(&self.out, &mut ws, self.pending_ts, &mut self.user_times);
        self.turn_durations.resize(self.user_times.len(), None);
        self.stamped = self.base + ws;
        let open = std::mem::take(&mut self.out);
        let blocks = self.assemble(open);
        (blocks, self.user_times)
    }

    /// Non-consuming finalize: the whole presentable stream + per-turn times over cloned state.
    /// Reference-only — production drives `drain_committed` + `open_snapshot` via the
    /// `SessionAccumulator` (the replayer never materializes the durable prefix). Kept for the
    /// direct-replayer incremental tests (cross-crate via the seam, #87).
    #[doc(hidden)]
    pub fn snapshot(&self) -> (Vec<Block>, Vec<Option<EpochSeconds>>) {
        let open = self.out.clone();
        let mut user_times = self.user_times.clone();
        let mut ws = self.window_stamped();
        stamp_user_turns(&open, &mut ws, self.pending_ts, &mut user_times);
        let blocks = self.assemble(open);
        (blocks, user_times)
    }
}

/// Batch L2 fold — `Replayer::new(); apply(all); into_blocks()`. For Claude,
/// `replay(tokenize(x), &CLAUDE_SHAPING)` is asserted bit-identical to `parse_main(x)`; for
/// Codex, to `parse_lines(x)`. `user_times` is filled with one entry per emitted user turn.
#[doc(hidden)]
pub fn replay(
    messages: &[Message],
    user_times: &mut Vec<Option<f64>>,
    shaping: &Shaping,
) -> Vec<Block> {
    let mut r = Replayer::new(shaping);
    r.apply(messages);
    let (blocks, ut) = r.into_blocks();
    user_times.extend(ut);
    blocks
}

/// How many completed turns a pending queue marker may hold resident before the fold stops
/// waiting for a pickup that may never come. Generous — a queued prompt is normally picked up
/// within a turn or two — but finite, which is the whole point: past it the marker commits and a
/// later pickup can no longer un-draw it, which beats a frontier that never advances again.
pub const MAX_PINNED_TURNS: usize = 64;

/// One entry in the reconstructed prompt queue. `marker_idx` is the index of this
/// prompt's `⧗ queued:` marker in the block list (prose only). A marker lives only while its
/// prompt is PENDING: any pop — a dequeue/remove op, or a user message whose text matches the
/// pending content (an op-less delivery, e.g. a jdi restart) — suppresses it, so the delivered
/// message renders exactly once, matching Claude Code (#52).
pub struct QueueItem {
    pub content: String,
    pub marker_idx: Option<BlockIndex>,
}

// (queue-operation handling is inlined in `parse_main`'s `Some("queue-operation")`
// arm — it needs the block list, the pending queue, and `suppress`.)

/// Record `ts` for every user turn in `out[*stamped..]`, advancing `stamped`.
pub fn stamp_user_turns(
    out: &[Block],
    stamped: &mut usize,
    ts: Option<EpochSeconds>,
    user_times: &mut Vec<Option<EpochSeconds>>,
) {
    for b in &out[*stamped..] {
        if b.opens_turn() {
            user_times.push(ts);
        }
    }
    *stamped = out.len();
}
