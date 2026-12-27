//! **Agent-state derivation** (#194): the pure half of busy / wait / idle.
//!
//! The contract (design/agent-states.md §1): **busy** — more progress is coming without
//! user attention; **wait** — blocked by a simple user action (a modal: permission, a
//! question dialog, plan approval); **idle** — the turn (or the process) is over and
//! whatever happens next starts with the human, including "ended with a question" and
//! "died mid-work".
//!
//! Everything here is DERIVED, never carried: [`derive_state`] is a pure function of one
//! tick's [`StateSignals`], so the failure mode of the hook-based predecessor — state
//! asserted once and stuck forever — cannot exist. The signals are gathered by the
//! consumer (claude-monitor: growth clocks, process attribution, the `ps` children
//! probe); the transcript-side facts come from [`tail_pulse`], which runs the ADAPTER'S
//! OWN decoder over a bounded tail — the parser the old `tail | jq` observer never had.

use crate::adapter::{PreprocessedLine, TranscriptAdapter};
use crate::engine::message::{Message, QueueOpKind};
use std::path::Path;

/// The three states of the contract. Serialized lowercase into [`StateEvent`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Busy,
    Wait,
    Idle,
}

/// Why the state is what it is — the context half of the contract, machine-readable.
/// `detail` on the verdict carries the human line (tool name, question text, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StateReason {
    /// idle — no live agent process, nothing pending.
    Exited,
    /// idle — no live agent process, but tools were still in flight: needs attention.
    ExitedMidWork,
    /// wait — a pending interactive tool is asking (AskUserQuestion class).
    Question,
    /// wait — a pending plan approval (ExitPlanMode class).
    PlanApproval,
    /// busy — the user already queued a prompt; progress resumes without them.
    QueuedPrompt,
    /// busy — a tool is running (named in `detail`), or its result is being folded.
    Tool,
    /// busy — the session waits for its own background commands or helpers to report (#s1226:
    /// Claude Code's `Yield`). Nobody has to act; the `detail` is empty.
    BackgroundWork,
    /// busy — the model is thinking/streaming (no pending tool, output growing).
    Thinking,
    /// wait (INFERRED) — a pending non-interactive tool, no live tool child, quiet:
    /// the shape of a permission dialog, which writes nothing to the transcript.
    Permission,
    /// idle — the turn ended and the final text reads as a question to the user.
    EndedQuestion,
    /// idle — the turn ended right after a failed tool result.
    Error,
    /// idle — the TURN ITSELF failed and stopped there: the API errored, or the agent reported
    /// the turn failed (#249). Distinct from [`Error`](Self::Error), which is a turn that ran a
    /// tool that failed and then ended anyway. This one did not finish; it died, and it needs
    /// a person, so it buckets as blocked rather than idle.
    Failed,
    /// idle — the turn ended cleanly.
    Done,
    /// busy — a user prompt is in, nothing observable yet (API call in flight).
    Starting,
    /// busy — a workflow fleet this session launched still has members running (#252). The
    /// session's own transcript is quiet because the `Workflow` call already returned and the
    /// members write to their own files; the work is real and nobody is waiting on a person.
    Fleet,
    /// idle — rule 7/fallback aged out: a prompt or mid-turn state with no progress
    /// for `STALL_AFTER_SECS` and no running tool child. Needs attention to unblock.
    Stalled,
    /// idle — the turn isn't finished, nothing was written for `STALL_AFTER_SECS`, and no process can
    /// be matched to the session though its desktop app runs (#s1286). It may be working, stopped or
    /// stuck, and nobody can tell, so it says only that it is quiet and asks for no one.
    Quiet,
}

impl StateReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exited => "exited",
            Self::ExitedMidWork => "exited-mid-work",
            Self::Question => "question",
            Self::PlanApproval => "plan-approval",
            Self::QueuedPrompt => "queued-prompt",
            Self::Tool => "tool",
            Self::BackgroundWork => "background-work",
            Self::Thinking => "thinking",
            Self::Permission => "permission",
            Self::EndedQuestion => "ended-question",
            Self::Error => "error",
            Self::Failed => "failed",
            Self::Done => "done",
            Self::Starting => "starting",
            Self::Fleet => "fleet",
            Self::Stalled => "stalled",
            Self::Quiet => "quiet",
        }
    }
}

/// Observed fact vs inference — carried on the verdict so consumers can render the
/// rule-5 permission guess (design §6: the dialog writes nothing to the transcript,
/// and by owner decision no CPU-delta hardening backs it up) softer than knowledge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Observed,
    Inferred,
}

/// One tick's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub state: AgentState,
    pub reason: StateReason,
    /// The human line: tool name + target, the question's first line, the final prose
    /// snippet. Empty when there is nothing to add.
    pub detail: String,
    pub confidence: Confidence,
}

impl Verdict {
    fn observed(state: AgentState, reason: StateReason, detail: impl Into<String>) -> Self {
        Self {
            state,
            reason,
            detail: detail.into(),
            confidence: Confidence::Observed,
        }
    }
}

/// A tool call with no result yet, as the liveness scan reports it (name best-effort)
/// and the consumer classifies it (`interactive` via `tool_is_interactive`, #21, and
/// `waits_on_background` via `tool_waits_on_background`, #s1222).
#[derive(Debug, Clone, PartialEq)]
pub struct PendingTool {
    pub id: String,
    pub name: String,
    pub interactive: bool,
    /// The call only waits for the session's own background work to report (#s1222: Claude
    /// Code's `Yield`), as the adapter's `tool_waits_on_background` says.
    pub waits_on_background: bool,
    /// The client wrote that the call started (#s1101), which it does only past the permission
    /// gate: the call runs, it does not wait on a person.
    pub started: bool,
}

/// What the CLIENT itself says a live session is waiting on (#s76), when it says so outside the
/// transcript. Claude Code 2.1.296 holds a pending call (a question, a command awaiting permission,
/// a plan awaiting approval) out of the transcript until it resolves, so the pending-tool rules
/// below never see one; it records the wait in its own per-process status file instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientWait {
    /// The reader is asked a question (`AskUserQuestion`).
    Question,
    /// A tool call waits for the reader's permission.
    Permission,
    /// A plan waits for the reader's approval (a permission prompt while in plan mode).
    PlanApproval,
}

/// What the bounded tail said about the conversation's last word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TailLast {
    /// The last conversational record is a REAL user turn (prompt or slash command).
    User,
    /// The last conversational record is assistant output and the turn ENDED
    /// (the adapter's `turn_ended` said so).
    AssistantEnded,
    /// Assistant output, turn not known to have ended (streaming / mid-turn).
    AssistantMid,
    /// The person stopped the turn and has said nothing since (the adapter's `turn_stopped` said
    /// so, #s1282).
    Stopped,
    /// Nothing conversational in the window.
    #[default]
    Unknown,
}

/// What is known of the process that runs a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionProcess {
    /// None runs: a live one would have been found.
    #[default]
    Gone,
    /// A live agent process is attributed to the session.
    Alive,
    /// It can't be known (#s1282): the desktop app that wrote the session runs, and its processes
    /// serve all its sessions, so none names this one
    /// ([`TranscriptAdapter::written_by`]); or (#s1296) its folder holds a process that names no
    /// session and may run this one. The session's files alone say what it does.
    ///
    /// [`TranscriptAdapter::written_by`]: crate::seam::TranscriptAdapter::written_by
    Unknown,
}

/// Everything [`derive_state`] looks at — one tick's observation, all plain data.
#[derive(Debug, Clone, Default)]
pub struct StateSignals {
    /// What is known of the session's process.
    pub process: SessionProcess,
    /// Does that process have a RECENT child (a tool executing)? `None` = not probed.
    pub tool_children: Option<bool>,
    /// The transcript tree grew within the consumer's hold window (S1).
    pub grew_recently: bool,
    /// Seconds since the last observed content activity.
    pub quiet_secs: u64,
    /// Unresolved tool calls in the tail (S2), interactivity already classified.
    pub pending: Vec<PendingTool>,
    /// A queued user prompt is waiting in the tail (S4).
    pub queued_prompt: bool,
    /// The tail's last conversational word (S4).
    pub last: TailLast,
    /// The adapter's `ends_with_question` on the final assistant text.
    pub ends_with_question: bool,
    /// The final assistant text's first line (detail for idle verdicts).
    pub final_line: Option<String>,
    /// The first line of the question each open call puts to the reader, by the call's id (#s1231),
    /// as [`tail_pulse`] reads them. The rules take only that of a call `pending` holds too.
    pub asked: Vec<(String, String)>,
    /// The last tool result in the tail reported failure (#23).
    pub last_tool_error: bool,
    /// A workflow fleet this session launched still has members RUNNING (#252). A `Workflow`
    /// call returns immediately, so it leaves no pending tool, and the members write to their
    /// own files — so nothing else in this struct can see that the session is doing work. The
    /// largest run measured holds 92 agents.
    ///
    /// Gathered CONDITIONALLY by the caller, like `tool_children`: it only changes the verdict
    /// for a session that would otherwise read idle.
    pub fleet_running: bool,
    /// The turn's last word was a FAILURE — the API failed, or the agent said the turn did
    /// (#249). A turn that ends this way DIED; without this signal it reads as `Done`, because
    /// an API error is not a tool result and nothing else in this struct can see it. Measured:
    /// 21 of 50 real sessions contain one and 2 END on one.
    pub last_failure: bool,
    /// The client's own word that it waits on the reader (#s76) — `None` when it says nothing,
    /// or for an agent whose adapter reads no such status. Gathered for a live process only.
    pub client_wait: Option<ClientWait>,
}

/// Rule 5's quiet threshold: a pending non-interactive tool with no live child reads
/// as a permission dialog only after this much silence — the pre-permission write
/// burst must settle first.
pub const PERMISSION_QUIET_SECS: u64 = 20;

/// Rules 7/fallback: how long a "starting"/mid-turn state may sit with no progress and
/// no running child before it reads as stalled (needs attention to unblock). For a session whose
/// process can't be known (rule 2c), how long an unfinished turn counts as work.
pub const STALL_AFTER_SECS: u64 = 600;

/// How long a call that only waits for the session's own background work (#s1222) may sit quiet
/// with no live child before its result is taken as lost, in a turn that never ended (a turn end
/// closes it in the in-flight scan). Of 2,453 finished Yields on denali
/// (Claude Code 2.1.356), 93 lasted over [`STALL_AFTER_SECS`] and the longest 1,882 seconds, so
/// the stall window is too short for one.
pub const BACKGROUND_WAIT_SECS: u64 = 3600;

/// The §4 decision procedure — first match wins. Pure: same signals, same verdict.
pub fn derive_state(s: &StateSignals) -> Verdict {
    use AgentState::*;
    // 1. No live process: over, whatever the transcript hoped would happen next.
    if s.process == SessionProcess::Gone {
        return exited(&s.pending);
    }
    // 1b. The process can't be known (#s1282), and the files say the person stopped the turn: over,
    //     a call left open by the stop included.
    let unknown = s.process == SessionProcess::Unknown;
    if unknown && s.last == TailLast::Stopped {
        return exited(&[]);
    }
    // 2. A pending INTERACTIVE tool is a modal by definition (#21 vocabulary).
    if let Some(t) = s.pending.iter().find(|t| t.interactive) {
        let (reason, what) = if t.name == "ExitPlanMode" {
            (StateReason::PlanApproval, "plan ready for approval".into())
        } else {
            (
                StateReason::Question,
                // The question itself (#s1231): the first open call's that can be read. The last
                // prose may be an earlier turn's: a call can be the first thing a turn says.
                s.pending
                    .iter()
                    .filter(|t| t.interactive)
                    .find_map(|t| s.asked.iter().find(|(id, _)| *id == t.id))
                    .map(|(_, question)| question.clone())
                    .or_else(|| s.final_line.clone())
                    .unwrap_or_default(),
            )
        };
        return Verdict::observed(Wait, reason, what);
    }
    // 2b. The client SAYS it waits on the reader (#s76): on 2.1.296 its pending call was not in
    //     the transcript yet, so rules 2 and 5 could not see it. On 2.1.352 (#s1104) a Bash call's
    //     record is on disk while its prompt is up, and a Write's is not. Either way, without this
    //     a session held by a question, a permission prompt or a plan reads as Thinking or as a
    //     tool running — not Blocked.
    if let Some(w) = s.client_wait {
        let (reason, what) = match w {
            ClientWait::Question => (
                StateReason::Question,
                s.final_line.clone().unwrap_or_default(),
            ),
            ClientWait::Permission => (StateReason::Permission, String::new()),
            ClientWait::PlanApproval => {
                (StateReason::PlanApproval, "plan ready for approval".into())
            }
        };
        return Verdict::observed(Wait, reason, what);
    }
    // 2c. The process can't be known (#s1282): an open call, a queued prompt or an unfinished turn is
    //     work only while the session's files go on. After ten quiet minutes it may be working, stopped
    //     or stuck, and nobody can tell, so it is `quiet` (#s1286, Hong's choice on #s1283): neither
    //     `exited`, which reads as done, nor `exited-mid-work` or `stalled`, which ask for a person. A
    //     turn that ended is judged by rule 6 however long ago that was, and an open question by rule 2.
    if unknown
        && s.quiet_secs >= STALL_AFTER_SECS
        && (s.last != TailLast::AssistantEnded || s.queued_prompt || !s.pending.is_empty())
    {
        return Verdict::observed(Idle, StateReason::Quiet, "");
    }
    // 3. A queued prompt means the user already acted; progress resumes unattended.
    if s.queued_prompt {
        return Verdict::observed(Busy, StateReason::QueuedPrompt, "");
    }
    // 4. Growth is the plainest busy — context from what is open: the call beside a background
    //    wait, as rule 5 names it once the transcript is quiet (#s1222), else the wait itself, in
    //    rule 5a's words (#s1226).
    if s.grew_recently {
        let beside = s.pending.iter().find(|t| !t.waits_on_background);
        return if let Some(t) = beside {
            Verdict::observed(Busy, StateReason::Tool, t.name.clone())
        } else if s.pending.is_empty() {
            Verdict::observed(Busy, StateReason::Thinking, "")
        } else {
            Verdict::observed(Busy, StateReason::BackgroundWork, "")
        };
    }
    // 5. Quiet with pending non-interactive tools: a live child says a tool is genuinely
    //    running (#82 — a silent build is busy); no child + enough quiet is the shape of
    //    a permission dialog. Unknown child state stays busy — the safe direction. A call the
    //    client wrote as started (#s1101) is past its permission gate, so it runs whatever the
    //    child probe says (a quiet Edit or TaskStop runs in the client's own process); a
    //    permission prompt the client raises is read from its own word (rule 2b). Its result can
    //    be lost (the process killed and resumed into the same file, the call retried under a new
    //    id), so it runs only while the stall rule below would not fire: quiet for the stall
    //    window with no live child, it gives way to the rules below and reads as the stall rule
    //    reads (#s1101 review). A turn end after it ends it in the in-flight scan already. A
    //    started call is never an inferred permission wait, stalled or not. A call that only
    //    waits for the session's own background work is judged by rule 5a, after these: it says
    //    nothing about the call beside it, which may be the one that waits on a person. The
    //    permission guess rests on the process's children, so a session whose process can't be known
    //    (#s1282) is never given it.
    let stalled = s.quiet_secs >= STALL_AFTER_SECS && s.tool_children != Some(true);
    if let Some(t) = s
        .pending
        .iter()
        .find(|t| t.started && !t.waits_on_background)
    {
        if !stalled {
            return Verdict::observed(Busy, StateReason::Tool, t.name.clone());
        }
    }
    if let Some(t) = s
        .pending
        .iter()
        .find(|t| !t.started && !t.waits_on_background)
    {
        return match s.tool_children {
            Some(false) if !unknown && s.quiet_secs >= PERMISSION_QUIET_SECS => Verdict {
                state: Wait,
                reason: StateReason::Permission,
                detail: t.name.clone(),
                confidence: Confidence::Inferred,
            },
            _ => Verdict::observed(Busy, StateReason::Tool, t.name.clone()),
        };
    }
    // 5a. A call that only waits for the session's own background work (#s1222, Claude Code's
    //     Yield): nobody has to act, no `call-started` is written for it and it starts no child,
    //     so neither the quiet nor the child probe says anything against it. Its result can be
    //     lost as a started call's can. A turn end after it ends it in the in-flight scan, as it
    //     ends a started call; in a turn that never ended, quiet for a bound of its own with no
    //     live child it gives way to the rules below. It is never an inferred permission wait.
    //     It has a reason of its own (#s1226, Hong's choice on #s1225), and no detail: the tool's
    //     name says nothing to a person.
    let lost = s.quiet_secs >= BACKGROUND_WAIT_SECS && s.tool_children != Some(true);
    if !lost && s.pending.iter().any(|t| t.waits_on_background) {
        return Verdict::observed(Busy, StateReason::BackgroundWork, "");
    }
    // 5b. A workflow fleet is still running (#252). This sits AFTER the wait/pending arms —
    // a question still needs answering while a fleet works — and BEFORE every idle arm below,
    // because a session with live agents is not idle however quiet its own transcript is. The
    // `Workflow` call returned long ago and the members write elsewhere, so without this the
    // session reads `Done`, or `Stalled` once it ages, and `Stalled` is the BLOCKED bucket:
    // a healthy fleet would cry wolf in the one bucket that has to stay trustworthy.
    if s.fleet_running {
        return Verdict::observed(Busy, StateReason::Fleet, "");
    }
    // 6. Nothing open, turn ended: idle — the context is what the ending SAID.
    if s.last == TailLast::AssistantEnded {
        let detail = s.final_line.clone().unwrap_or_default();
        return if s.last_failure {
            // BEFORE the question and tool-error arms: a turn that died did not end by asking
            // anything, and its final prose is the error text rather than an answer (#249).
            Verdict::observed(Idle, StateReason::Failed, detail)
        } else if s.ends_with_question {
            Verdict::observed(Idle, StateReason::EndedQuestion, detail)
        } else if s.last_tool_error {
            Verdict::observed(Idle, StateReason::Error, detail)
        } else {
            Verdict::observed(Idle, StateReason::Done, detail)
        };
    }
    // 7 + fallback. A prompt in with nothing observable yet, or assistant output that
    //    never concluded: busy — until it has sat unmoving long enough with no child,
    //    which is a stall the human has to unblock (`stalled`, computed at rule 5).
    if stalled {
        return Verdict::observed(Idle, StateReason::Stalled, "");
    }
    match s.last {
        TailLast::User | TailLast::Stopped => Verdict::observed(Busy, StateReason::Starting, ""),
        _ => Verdict::observed(Busy, StateReason::Thinking, ""),
    }
}

/// Rule 1's verdict on a session that is over, by the calls still open.
fn exited(pending: &[PendingTool]) -> Verdict {
    if pending.is_empty() {
        return Verdict::observed(AgentState::Idle, StateReason::Exited, "");
    }
    Verdict::observed(
        AgentState::Idle,
        StateReason::ExitedMidWork,
        format!("exited with {} pending", tool_list(pending)),
    )
}

fn tool_list(pending: &[PendingTool]) -> String {
    let names: Vec<&str> = pending.iter().map(|t| t.name.as_str()).take(3).collect();
    names.join(", ")
}

/// The generic final-text question heuristic — the DEFAULT body of the adapter's
/// `ends_with_question` hook (#194, owner-resolved: an adapter hook from day one, like
/// #21). It only refines idle's CONTEXT, never flips busy/wait, so a miss costs a
/// softer notification, not a wrong state.
pub fn generic_ends_with_question(final_text: &str) -> bool {
    let t = final_text.trim_end();
    if t.ends_with('?') || t.ends_with('？') {
        return true;
    }
    let last_para = t.rsplit("\n\n").next().unwrap_or(t).to_lowercase();
    [
        "let me know",
        "shall i",
        "want me to",
        "which of",
        "say the word",
        "should i",
    ]
    .iter()
    .any(|p| last_para.contains(p))
}

/// One state TRANSITION, as written to the consumer-facing `events.jsonl` (§5/§7 of the
/// design). The writer is the monitor; this type lives here so every consumer
/// deserializes against exactly what was serialized.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StateEvent {
    /// Schema version.
    pub v: u16,
    /// RFC3339 UTC of the transition.
    pub ts: String,
    pub sid: String,
    pub agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub title: String,
    pub state: AgentState,
    /// The state this transition left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<AgentState>,
    pub reason: StateReason,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub detail: String,
    pub confidence: Confidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The controllable terminal target (tmux pane / screen name), when one exists —
    /// named, never used (§4 of the liveness probe).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
}

/// What the bounded tail decode said (S4) — computed by [`tail_pulse`].
#[derive(Debug, Clone, Default)]
pub struct TailPulse {
    pub last: TailLast,
    /// The last assistant prose in the window (full text; consumers first-line it).
    pub final_text: Option<String>,
    /// The question each call of the current turn with no result yet puts to the reader (#s1231; full
    /// text too), by the call's id, in order. One whose result was lost is over with its turn, or
    /// with the person's next word.
    pub asked: Vec<(String, String)>,
    pub queued_prompt: bool,
    pub last_tool_error: bool,
    /// The turn's last word was a FAILURE note — the API failed, or the agent reported the turn
    /// itself failed (#249). Distinct from `last_tool_error`, which is a failed tool INSIDE a
    /// turn that then carried on and ended normally.
    pub last_failure: bool,
}

/// How many tail bytes [`tail_pulse`] decodes first. Smaller than the liveness in-flight
/// window: this read is per changed session per tick, and the SEMANTIC facts it wants
/// live at the very end of the file.
pub const PULSE_TAIL_BYTES: u64 = 64 * 1024;

/// The widest tail [`tail_pulse`] reads (#s68). The end of a file can hold no turn at all:
/// Claude Code compacts a session left at its prompt, and what that writes — the summary and
/// the attachments it carries forward, one of them 150 KB — put 194 KB and 254 KB between the
/// last answer and the end of the two measured here, so the first window read neither, and the
/// session a turn with no word yet: `busy · thinking`, then `idle · stalled`. A window in which
/// no line has an opinion on the turn is widened fourfold until one does, the file is read
/// whole, or this is reached. So is one whose last word is a quiet turn's closer with no real
/// answer before it (#s924): background jobs can end in a run of quiet turns, and the last real
/// answer, the card's line and its question, was measured up to 305 KB back (67 of 191 closers
/// on denali more than this first window back, none past this cap).
pub const PULSE_TAIL_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Decode the transcript's bounded tail through the adapter's OWN decoder and report
/// the conversation's last word (design §4 S4). Lossy on the window edge for the same
/// reason the liveness scan is (#82): a split character must not cost the whole signal.
pub fn tail_pulse(adapter: &dyn TranscriptAdapter, path: &Path) -> TailPulse {
    let mut window = PULSE_TAIL_BYTES;
    loop {
        let Some(read) = pulse_within(adapter, path, window) else {
            return TailPulse::default();
        };
        let settled = read.had_opinion && !read.answer_further_back;
        if settled || read.whole || window >= PULSE_TAIL_MAX_BYTES {
            return read.pulse;
        }
        window *= 4;
    }
}

/// One [`tail_pulse`] read of a file's last bytes.
struct PulseRead {
    pulse: TailPulse,
    /// Some line in the window had an opinion on the turn ([`TranscriptAdapter::turn_ended`]).
    had_opinion: bool,
    /// A quiet turn's closer ([`NoteKind::QuietReply`]) was read and no real answer before it
    /// (#s924): the last word is further back than this window.
    ///
    /// [`NoteKind::QuietReply`]: crate::engine::message::NoteKind::QuietReply
    answer_further_back: bool,
    /// The window began at the start of the file.
    whole: bool,
}

fn pulse_within(adapter: &dyn TranscriptAdapter, path: &Path, window: u64) -> Option<PulseRead> {
    use std::io::{Read, Seek, SeekFrom};
    let mut pulse = TailPulse::default();
    // The JSONL's tail, a compressed rollout's decoded one (#s383).
    let mut f = crate::source::open(path).ok()?;
    let len = f.len().unwrap_or(0);
    let start = len.saturating_sub(window);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    let buf = String::from_utf8_lossy(&raw);
    let mut lines: Vec<&str> = buf.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // the window's first line is severed — never decode it
    }
    // A line written beside the conversation says nothing about the turn (#s68, #s70): a
    // `/remote-control` or a manual `/compact` run at the prompt left a command as the last
    // word, and the session a turn waiting on the model. Decided over the whole window before
    // anything is dropped, since a command is paired with the output that answers it.
    let aside = adapter.turn_aside(&lines);
    let mut i = 0;
    lines.retain(|_| {
        i += 1;
        !aside.get(i - 1).copied().unwrap_or(false)
    });

    // The turn-ended fact comes from the RAW lines through the adapter's vocabulary
    // hook — the last line with an opinion wins. Whether that line is the person's stop is asked
    // of it alone (#s1282): any word after a stop has an opinion of its own.
    let mut ended: Option<bool> = None;
    let mut stopped = false;
    for line in lines.iter().rev() {
        if let Some(e) = adapter.turn_ended(line) {
            ended = Some(e);
            stopped = adapter.turn_stopped(line);
            break;
        }
    }

    // Everything else comes from the DECODED messages. Where each turn opened is the raw lines'
    // fact again (#s924): the first line inside a turn after one that ended it. A quiet turn's
    // closer puts the failure flags back as they were there, and a notice that opens one decodes
    // to a plain note, like many lines that open nothing.
    let mut pre = adapter.line_preprocessor();
    let mut cwd = String::new();
    let mut msgs: Vec<Message> = Vec::new();
    let mut opens: Vec<usize> = Vec::new();
    let mut prev_ended = true;
    // #s1025: where the messages of the last line with an opinion on the turn begin.
    let mut opinion_from = 0usize;
    for line in &lines {
        let body = line.trim_end();
        if body.is_empty() {
            continue;
        }
        if let Some(e) = adapter.turn_ended(body) {
            if !e && prev_ended {
                opens.push(msgs.len());
            }
            prev_ended = e;
            opinion_from = msgs.len();
        }
        match pre.process(body) {
            PreprocessedLine::Ignore => continue,
            PreprocessedLine::Messages(m) => msgs.extend(m),
            PreprocessedLine::Include => adapter.decode_line(body, &mut cwd, &mut msgs),
        }
    }
    // The client's queue, kept as the fold keeps it (#s608): FIFO, an enqueue with no content (an
    // image-only message) holding its place, a pop with content taking its match and one without
    // taking the front, and a prompt delivered with no pop recorded taking its match (#52). Each
    // item says whether it is a prompt the person typed. A count fell out of step with the
    // client: a content-less pop took a typed prompt queued behind an image-only message, and a
    // pop matching nothing still took one away, so the count went below zero and a later prompt
    // read as none.
    let mut queue: Vec<(String, bool)> = Vec::new();
    let mut last_user = false;
    let mut saw_conversation = false;
    // #s924: a quiet closer read, a person's word anywhere in the window, one since the last real
    // answer, and the failure flags as the current turn opened.
    let mut quiet_seen = false;
    let mut user_seen = false;
    let mut user_since_answer = false;
    let mut at_open = (false, false);
    // #s1025: a failure came after the last word that opened a turn (the person's, a notice's,
    // another session's), before the agent said anything, and where that word is.
    let mut failed_since_word = false;
    let mut word_at = 0usize;
    let mut opens = opens.into_iter().peekable();
    for (at, m) in msgs.iter().enumerate() {
        while opens.next_if(|&o| o <= at).is_some() {
            at_open = (pulse.last_failure, pulse.last_tool_error);
            pulse.asked.clear();
        }
        let delivered = match m {
            Message::UserText { text }
            | Message::UserReply { text, .. }
            | Message::UserInbox { text, .. }
            | Message::AccountNotice { text, .. }
            | Message::AttachmentPrompt { text } => Some(text),
            Message::PeerText {
                queued: Some(raw), ..
            } => Some(raw),
            _ => None,
        };
        // Empty words (a prompt of pictures alone, #s617) name no queued prompt, as in the fold.
        if let Some(t) = delivered.filter(|t| !t.trim().is_empty()) {
            if let Some(i) = queue.iter().position(|(q, _)| q == t.trim()) {
                queue.remove(i);
            }
        }
        match m {
            // The person's own words: typed, a reply, one relayed from them (#s272), a command, an
            // interrupt. #s924: each answers the last answer or asks something new, and the state
            // of the turn before it is read here too: Claude's `turn_ended` reads an interrupt,
            // and a notice after one, as inside the turn, so no turn opens there by the raw lines.
            Message::UserText { .. }
            | Message::UserReply { .. }
            | Message::UserInbox { .. }
            | Message::Command { .. } => {
                last_user = true;
                saw_conversation = true;
                user_seen = true;
                user_since_answer = true;
                failed_since_word = false;
                word_at = at;
                at_open = (pulse.last_failure, pulse.last_tool_error);
                pulse.asked.clear();
            }
            // #s754: a notice asks the agent to act, so the agent answers it as a prompt. Neither
            // it nor another session's message is the person's word: a quiet turn one opens keeps
            // the person's question.
            Message::AccountNotice { .. } | Message::PeerText { .. } => {
                last_user = true;
                saw_conversation = true;
                failed_since_word = false;
                word_at = at;
            }
            Message::AssistantText(t) | Message::AssistantCutOff(t) => {
                last_user = false;
                saw_conversation = true;
                user_since_answer = false;
                pulse.final_text = Some(t.clone());
                // Prose after a failure means the turn RECOVERED — Claude Code retries an API
                // error and carries on — so the flag tracks the last word, not "ever happened".
                pulse.last_failure = false;
            }
            // #s499: a reply the client wrote in the agent's place is drawn as a note, and is
            // still the turn's last word here, exactly as the prose it used to fold to was.
            Message::AssistantMessage { text, .. }
            | Message::SystemNote {
                text,
                kind: crate::engine::message::NoteKind::ClientReply,
            } => {
                last_user = false;
                saw_conversation = true;
                user_since_answer = false;
                pulse.final_text = Some(text.clone());
                pulse.last_failure = false;
            }
            // #s924: a quiet turn's closer ends the turn the client opened and says nothing: the
            // last word, and so the card's line, its question and any failure, stay as they were
            // before that turn opened. A failure inside it (an API error the client retried, a
            // tool that failed) went no further. A person's word after the last answer answered
            // it or asked something else, and nothing they read since says anything, so the card
            // keeps no line rather than bring back a question already answered.
            Message::SystemNote {
                kind: crate::engine::message::NoteKind::QuietReply,
                ..
            } => {
                last_user = false;
                saw_conversation = true;
                quiet_seen = true;
                (pulse.last_failure, pulse.last_tool_error) = at_open;
                if user_since_answer {
                    pulse.final_text = None;
                }
            }
            // #s470: an API error naming a stopped reply is drawn as that reply's mark, and is
            // still the failure that ended the request.
            Message::SystemNote {
                kind: crate::engine::message::NoteKind::Failure,
                ..
            }
            | Message::RefusedError { .. } => {
                pulse.last_failure = true;
                failed_since_word = true;
            }
            Message::ToolUse {
                id, name, input, ..
            } => {
                let question = adapter.tool_question(name, input);
                pulse.asked.extend(question.map(|q| (id.clone(), q)));
            }
            Message::ToolResult {
                tool_use_id,
                is_error,
                ..
            } => {
                pulse.last_tool_error = *is_error == Some(true);
                pulse.asked.retain(|(id, _)| id != tool_use_id);
            }
            Message::QueueOp {
                op, content, prose, ..
            } => match op {
                QueueOpKind::Enqueue => queue.push(match content {
                    Some(c) => (c.trim().to_string(), *prose),
                    None => (String::new(), false),
                }),
                QueueOpKind::Dequeue | QueueOpKind::Remove => {
                    let at = match content.as_deref().map(str::trim) {
                        Some(c) => queue.iter().position(|(q, _)| q == c),
                        None => (!queue.is_empty()).then_some(0),
                    };
                    if let Some(i) = at {
                        queue.remove(i);
                    }
                }
                // #242: `popAll` EMPTIES the queue — nothing is pending, not one fewer item.
                // Left to the `_` arm this reads as "still queued" for the rest of the session,
                // and the session reports as waiting on a prompt it no longer holds.
                QueueOpKind::PopAll => queue.clear(),
            },
            _ => {}
        }
    }
    pulse.queued_prompt = queue.iter().any(|(_, typed)| *typed);
    // #s1025: a request that failed before the agent said a word leaves the opening word as the
    // last one, so the session read as starting, and as stalled ten minutes on, never as failed.
    // When the last line with an opinion ENDED the turn (Claude's API error record, which says
    // `stop_sequence`), the turn is over: it ended in that failure. Over 1,879 of this machine's
    // transcripts, 54 of 98 API errors came before any reply, and 4 transcripts end on one. A
    // failure the turn carried on from is not this shape: its last line is a later one. The line
    // that ended the turn has to come after the word: an earlier turn's answer says the turn
    // ended too, and a word on a line with no opinion (a queued prompt's pickup), then a retry
    // note, is a request still in flight.
    let failed_before_reply =
        last_user && failed_since_word && ended == Some(true) && opinion_from > word_at;
    if failed_before_reply {
        // The failed turn said nothing, so an earlier turn's answer is not its line: the row's
        // detail would show it in place of the failure.
        pulse.final_text = None;
    }
    pulse.last = if !saw_conversation {
        TailLast::Unknown
    } else if stopped {
        TailLast::Stopped
    } else if last_user && !failed_before_reply {
        TailLast::User
    } else if ended == Some(true) {
        TailLast::AssistantEnded
    } else {
        TailLast::AssistantMid
    };
    // Further back only for an ended turn, whose line the card shows, and only when no person's
    // word in the window stands between the quiet run and an older answer.
    let answer_further_back = quiet_seen
        && !failed_before_reply
        && !user_seen
        && pulse.final_text.is_none()
        && pulse.last == TailLast::AssistantEnded;
    Some(PulseRead {
        pulse,
        had_opinion: ended.is_some(),
        answer_further_back,
        whole: start == 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> StateSignals {
        StateSignals {
            process: SessionProcess::Alive,
            ..Default::default()
        }
    }
    fn pending(name: &str, interactive: bool) -> PendingTool {
        PendingTool {
            id: "t1".into(),
            name: name.into(),
            interactive,
            waits_on_background: false,
            started: false,
        }
    }

    /// Rule 1: a dead process is idle whatever the transcript says — and pending work
    /// makes it attention-needing, not busy (the old system's "stuck in busy").
    #[test]
    fn a_dead_process_is_idle_never_busy() {
        let mut s = base();
        s.process = SessionProcess::Gone;
        s.grew_recently = true; // even with a fresh-looking file
        assert_eq!(derive_state(&s).reason, StateReason::Exited);
        s.pending = vec![pending("Bash", false)];
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Idle, StateReason::ExitedMidWork)
        );
    }

    /// #s1282: with a process that can't be known the files decide. An open question waits however
    /// long; an open call, a queued prompt or an unfinished turn is busy for ten quiet minutes and
    /// then `quiet` (#s1286), never a guessed permission and never `stalled`; the person's stop ends the turn at
    /// once, a call it left open included; a turn that ended keeps its own word. Gone, each is over.
    #[test]
    fn a_process_that_can_t_be_known_leaves_the_files_to_decide() {
        use AgentState::{Busy, Idle, Wait};
        const LONG: u64 = STALL_AFTER_SECS * 40;
        let ends = |last: TailLast, calls: Vec<PendingTool>, queued: bool| StateSignals {
            process: SessionProcess::Unknown,
            // The probe's answer for a process that isn't the session's own.
            tool_children: Some(false),
            last,
            pending: calls,
            queued_prompt: queued,
            ..Default::default()
        };
        let bash = || vec![pending("Bash", false)];
        let over = (Idle, StateReason::Exited);
        let quiet = (Idle, StateReason::Quiet);
        let done = (Idle, StateReason::Done);
        let cases = [
            (
                ends(
                    TailLast::AssistantMid,
                    vec![pending("AskUserQuestion", true)],
                    false,
                ),
                (Wait, StateReason::Question),
                (Wait, StateReason::Question),
            ),
            (
                ends(
                    TailLast::AssistantMid,
                    vec![pending("ExitPlanMode", true)],
                    false,
                ),
                (Wait, StateReason::PlanApproval),
                (Wait, StateReason::PlanApproval),
            ),
            (
                ends(TailLast::AssistantMid, bash(), false),
                (Busy, StateReason::Tool),
                quiet,
            ),
            (
                ends(TailLast::User, vec![], false),
                (Busy, StateReason::Starting),
                quiet,
            ),
            (
                ends(TailLast::AssistantMid, vec![], false),
                (Busy, StateReason::Thinking),
                quiet,
            ),
            // Nothing in the tail can be read as anybody's word.
            (
                ends(TailLast::Unknown, vec![], false),
                (Busy, StateReason::Thinking),
                quiet,
            ),
            (
                ends(TailLast::AssistantEnded, vec![], true),
                (Busy, StateReason::QueuedPrompt),
                quiet,
            ),
            // An answer that says it ended the turn, with a call of its own still open.
            (
                ends(TailLast::AssistantEnded, bash(), false),
                (Busy, StateReason::Tool),
                quiet,
            ),
            (ends(TailLast::AssistantEnded, vec![], false), done, done),
            (ends(TailLast::Stopped, vec![], false), over, over),
            (ends(TailLast::Stopped, bash(), false), over, over),
        ];
        for (mut s, soon, later) in cases {
            for (secs, says) in [
                (PERMISSION_QUIET_SECS + 1, soon),
                (STALL_AFTER_SECS - 1, soon),
                (STALL_AFTER_SECS, later),
                (LONG, later),
            ] {
                s.quiet_secs = secs;
                let v = derive_state(&s);
                assert_eq!((v.state, v.reason), says, "quiet {secs} s: {s:?}");
            }
            s.process = SessionProcess::Gone;
            s.quiet_secs = 1;
            assert_eq!(derive_state(&s).state, Idle, "gone: {s:?}");
        }
        // The files still growing after a stop, or dated long ago, change neither.
        let mut s = ends(TailLast::Stopped, vec![], false);
        s.grew_recently = true;
        assert_eq!(derive_state(&s).reason, StateReason::Exited);
        let mut s = ends(TailLast::AssistantMid, bash(), false);
        (s.grew_recently, s.quiet_secs) = (true, LONG);
        let v = derive_state(&s);
        assert_eq!((v.reason, v.reason.as_str()), (StateReason::Quiet, "quiet"));
        assert_eq!(v.detail, "", "nothing is known to add");
    }

    /// #s1282: a stop says nothing new of a session with a process of its own: it reads as the
    /// person's word, starting and then stalled.
    #[test]
    fn a_stop_in_a_live_session_reads_as_the_person_s_word() {
        for quiet in [1, STALL_AFTER_SECS] {
            let [user, stopped] = [TailLast::User, TailLast::Stopped].map(|last| {
                let mut s = base();
                (s.last, s.quiet_secs) = (last, quiet);
                derive_state(&s)
            });
            assert_eq!(user, stopped, "quiet {quiet} s");
        }
    }

    /// Rule 2: an interactive tool is a modal wait, and it outranks growth (the
    /// question was WRITTEN, so the file just grew — still a wait).
    #[test]
    fn an_interactive_tool_is_a_wait_even_while_fresh() {
        let mut s = base();
        s.grew_recently = true;
        s.pending = vec![pending("AskUserQuestion", true)];
        s.final_line = Some("Which option?".into());
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Wait, StateReason::Question)
        );
        assert_eq!(v.detail, "Which option?");
        // #s1231: the call's own question before the last prose, which may be an earlier turn's;
        // and with neither, nothing: a tool's name tells a person nothing.
        let asked = |id: &str, q: &str| (id.to_string(), q.to_string());
        s.asked = vec![asked("t1", "Which colour?")];
        assert_eq!(derive_state(&s).detail, "Which colour?");
        // Not one that no open call asks; and of two open calls, the first whose question is known
        // (a call whose result was lost stays pending, its question gone with its turn).
        s.asked = vec![asked("t0", "Which shape?")];
        assert_eq!(derive_state(&s).detail, "Which option?");
        s.asked.push(asked("t2", "Which size?"));
        s.pending.push(PendingTool {
            id: "t2".into(),
            ..pending("AskUserQuestion", true)
        });
        assert_eq!(derive_state(&s).detail, "Which size?");
        (s.asked, s.final_line) = (vec![], None);
        assert_eq!(derive_state(&s).detail, "");
        s.asked = vec![asked("t1", "Which colour?")];
        s.pending = vec![pending("ExitPlanMode", true)];
        let v = derive_state(&s);
        assert_eq!(
            (v.reason, v.detail.as_str()),
            (StateReason::PlanApproval, "plan ready for approval")
        );
    }

    /// Rule 2b (#s76): the client's own word that it waits on the reader is a wait, whatever
    /// the transcript shows — Claude Code 2.1.296 keeps the pending call out of it, so the
    /// session otherwise reads Thinking (or Starting, before its first reply).
    #[test]
    fn the_clients_own_wait_is_a_wait_when_the_transcript_shows_none() {
        for (last, grew) in [(TailLast::AssistantMid, false), (TailLast::User, true)] {
            let mut s = base();
            s.last = last;
            s.grew_recently = grew;
            assert_ne!(
                derive_state(&s).state,
                AgentState::Wait,
                "no client word: no wait"
            );
            for (w, reason) in [
                (ClientWait::Question, StateReason::Question),
                (ClientWait::Permission, StateReason::Permission),
                (ClientWait::PlanApproval, StateReason::PlanApproval),
            ] {
                s.client_wait = Some(w);
                let v = derive_state(&s);
                assert_eq!((v.state, v.reason), (AgentState::Wait, reason), "{w:?}");
                assert_eq!(v.confidence, Confidence::Observed);
            }
        }
        // A dead process's status file speaks for no one: rule 1 still answers first.
        let mut s = base();
        s.process = SessionProcess::Gone;
        s.client_wait = Some(ClientWait::Question);
        assert_eq!(derive_state(&s).reason, StateReason::Exited);
        // A pending interactive tool in the transcript keeps its own detail (rule 2 first).
        let mut s = base();
        s.pending = vec![pending("AskUserQuestion", true)];
        s.final_line = Some("Which option?".into());
        s.client_wait = Some(ClientWait::Question);
        assert_eq!(derive_state(&s).detail, "Which option?");
    }

    /// Rule 3: a queued prompt beats wait/idle below it — the user already acted.
    #[test]
    fn a_queued_prompt_is_busy() {
        let mut s = base();
        s.queued_prompt = true;
        s.last = TailLast::AssistantEnded;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Busy, StateReason::QueuedPrompt)
        );
    }

    /// Rules 4/5: the #82 case — a silent long-running tool stays busy through its live
    /// child, at ANY quiet age; only no-child + quiet reads as a permission dialog, and
    /// that verdict is marked inferred.
    #[test]
    fn quiet_pending_tools_split_on_the_child_probe() {
        let mut s = base();
        s.pending = vec![pending("Bash", false)];
        s.quiet_secs = 3600;
        s.tool_children = Some(true);
        let v = derive_state(&s);
        assert_eq!((v.state, v.reason), (AgentState::Busy, StateReason::Tool));
        s.tool_children = Some(false);
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Wait, StateReason::Permission)
        );
        assert_eq!(v.confidence, Confidence::Inferred);
        // Below the quiet threshold the pre-permission write burst is still settling.
        s.quiet_secs = PERMISSION_QUIET_SECS - 1;
        assert_eq!(derive_state(&s).state, AgentState::Busy);
        // Unprobed children stay busy — the safe direction.
        s.quiet_secs = 3600;
        s.tool_children = None;
        assert_eq!(derive_state(&s).state, AgentState::Busy);
    }

    /// Rule 5 (#s1101): a call the client wrote as started is past its permission gate, so a
    /// quiet session with no child is still running it, never inferred to wait on a person; the
    /// card names the started call's tool. An unstarted call beside it changes nothing. Past the
    /// permission threshold, inside the stall window.
    #[test]
    fn a_started_call_is_never_read_as_a_permission_wait() {
        let mut s = base();
        s.quiet_secs = STALL_AFTER_SECS - 1;
        assert!(s.quiet_secs >= PERMISSION_QUIET_SECS);
        s.tool_children = Some(false);
        let started = PendingTool {
            id: "t2".into(),
            name: "Edit".into(),
            interactive: false,
            waits_on_background: false,
            started: true,
        };
        for pending in [
            vec![started.clone()],
            vec![pending("Bash", false), started.clone()],
        ] {
            s.pending = pending;
            let v = derive_state(&s);
            assert_eq!(
                (v.state, v.reason, v.detail.as_str(), v.confidence),
                (
                    AgentState::Busy,
                    StateReason::Tool,
                    "Edit",
                    Confidence::Observed
                ),
                "{:?}",
                s.pending
            );
        }
        // The client's own word that it waits still answers first (rule 2b).
        s.client_wait = Some(ClientWait::Permission);
        assert_eq!(derive_state(&s).reason, StateReason::Permission);
        // A dead process with a started call exited mid-work, as with any other (rule 1).
        s.client_wait = None;
        s.process = SessionProcess::Gone;
        assert_eq!(derive_state(&s).reason, StateReason::ExitedMidWork);
    }

    /// #s1101 review: a started call that never got a result (the process killed and resumed into
    /// the same file, a call retried under a new id) is no call running once it has sat quiet for
    /// the stall window with no child: it reads as the stall rule reads, not `busy · tool` for
    /// good. A live child keeps it busy at any age, as rule 5 keeps any call; and stalled, it is
    /// still never an inferred permission wait.
    #[test]
    fn a_started_call_quiet_past_the_stall_window_with_no_child_is_a_stall() {
        let started = PendingTool {
            id: "t3".into(),
            name: "Bash".into(),
            interactive: false,
            waits_on_background: false,
            started: true,
        };
        let mut s = base();
        s.last = TailLast::AssistantMid;
        s.pending = vec![started];
        s.quiet_secs = STALL_AFTER_SECS;
        s.tool_children = Some(false);
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.confidence),
            (AgentState::Idle, StateReason::Stalled, Confidence::Observed),
            "a started call quiet for the stall window with no child"
        );
        s.tool_children = Some(true);
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.detail.as_str()),
            (AgentState::Busy, StateReason::Tool, "Bash"),
            "a live child keeps it running at any age"
        );
        s.tool_children = Some(false);
        s.quiet_secs = STALL_AFTER_SECS - 1;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.detail.as_str()),
            (AgentState::Busy, StateReason::Tool, "Bash"),
            "inside the window it runs"
        );
    }

    /// Claude Code's Yield as the consumer hands it over (#s1222): the adapter says it only waits
    /// for the session's own background work, and no `call-started` is written for it.
    fn yielded() -> PendingTool {
        PendingTool {
            id: "y1".into(),
            waits_on_background: true,
            ..pending("Yield", false)
        }
    }

    /// Rule 5a (#s1222): a session in Claude Code's Yield waits for its own background work, so it
    /// is busy whatever the child probe says, past the permission threshold and past the stall
    /// window (1,882 seconds is the longest measured), up to a bound of its own. Its reason is its
    /// own, `background-work`, and it names no tool (#s1226).
    #[test]
    fn a_wait_for_the_sessions_own_background_work_is_busy() {
        let mut s = base();
        s.last = TailLast::AssistantMid;
        s.pending = vec![yielded()];
        for quiet in [25, STALL_AFTER_SECS, 1_882, BACKGROUND_WAIT_SECS - 1] {
            for children in [Some(false), None, Some(true)] {
                s.quiet_secs = quiet;
                s.tool_children = children;
                let v = derive_state(&s);
                assert_eq!(
                    (v.state, v.reason, v.detail.as_str(), v.confidence),
                    (
                        AgentState::Busy,
                        StateReason::BackgroundWork,
                        "",
                        Confidence::Observed
                    ),
                    "quiet {quiet}, children {children:?}"
                );
            }
        }
        // A client that wrote such a call as started changes nothing: the bound is this call's.
        s.quiet_secs = 1_882;
        s.tool_children = Some(false);
        s.pending[0].started = true;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.detail.as_str()),
            (AgentState::Busy, StateReason::BackgroundWork, "")
        );
        // The word other tools read, the same in the row and in the state files.
        assert_eq!(v.reason.as_str(), "background-work");
        assert_eq!(
            serde_json::to_value(v.reason).unwrap(),
            serde_json::json!("background-work")
        );
    }

    /// #s1222: a Yield whose result was lost (the process killed and resumed into the same file)
    /// is no wait for good. Quiet for its bound with no live child, it gives way to the rules
    /// below, and is never an inferred permission wait. A live child keeps it busy at any age.
    #[test]
    fn a_background_wait_quiet_past_its_bound_with_no_child_gives_way() {
        let mut s = base();
        s.pending = vec![yielded()];
        s.quiet_secs = BACKGROUND_WAIT_SECS;
        for children in [Some(false), None] {
            s.tool_children = children;
            for (last, reason) in [
                (TailLast::AssistantMid, StateReason::Stalled),
                (TailLast::AssistantEnded, StateReason::Done),
            ] {
                s.last = last;
                let v = derive_state(&s);
                assert_eq!(
                    (v.state, v.reason),
                    (AgentState::Idle, reason),
                    "{last:?}, children {children:?}"
                );
            }
        }
        s.last = TailLast::AssistantMid;
        s.tool_children = Some(true);
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.detail.as_str()),
            (AgentState::Busy, StateReason::BackgroundWork, ""),
            "a live child keeps it busy at any age"
        );
    }

    /// #s1222: a Yield says nothing about the call beside it (261 of 729 measured had one still
    /// open). A Bash with no sign that it started is judged as if it were alone: the permission
    /// wait, by its own name, whichever was called first, and whatever the client wrote of the
    /// Yield.
    #[test]
    fn a_call_waiting_on_a_person_beside_a_background_wait_is_still_that_wait() {
        let bash = pending("Bash", false);
        let started_yield = PendingTool {
            started: true,
            ..yielded()
        };
        for calls in [
            vec![yielded(), bash.clone()],
            vec![bash.clone(), yielded()],
            vec![started_yield, bash.clone()],
        ] {
            let mut s = base();
            s.pending = calls;
            s.quiet_secs = 25;
            s.tool_children = Some(false);
            let v = derive_state(&s);
            assert_eq!(
                (v.state, v.reason, v.detail.as_str(), v.confidence),
                (
                    AgentState::Wait,
                    StateReason::Permission,
                    "Bash",
                    Confidence::Inferred
                ),
                "{:?}",
                s.pending
            );
            // Its own child running: that Bash runs.
            s.tool_children = Some(true);
            let v = derive_state(&s);
            assert_eq!((v.state, v.detail.as_str()), (AgentState::Busy, "Bash"));
        }
    }

    /// #s1222: a started call beside a Yield reads as that tool running, whichever came first.
    /// Once the started call has sat out the stall window, the Yield is what is left.
    #[test]
    fn a_started_call_beside_a_background_wait_reads_as_that_tool() {
        let edit = PendingTool {
            id: "t2".into(),
            started: true,
            ..pending("Edit", false)
        };
        for calls in [vec![yielded(), edit.clone()], vec![edit.clone(), yielded()]] {
            let mut s = base();
            s.pending = calls;
            s.quiet_secs = 25;
            s.tool_children = Some(false);
            let v = derive_state(&s);
            assert_eq!(
                (v.state, v.reason, v.detail.as_str()),
                (AgentState::Busy, StateReason::Tool, "Edit")
            );
            s.quiet_secs = STALL_AFTER_SECS;
            let v = derive_state(&s);
            assert_eq!(
                (v.state, v.reason, v.detail.as_str()),
                (AgentState::Busy, StateReason::BackgroundWork, "")
            );
        }
    }

    /// #s1222, di-replay's review: while the transcript grows, the call beside a Yield is named, in
    /// either order, as it is once the transcript is quiet. Yields alone, one or two, are the wait
    /// (#s1226).
    #[test]
    fn a_growing_transcript_names_the_call_beside_a_background_wait() {
        let edit = pending("Edit", false);
        for (calls, reason, named) in [
            (vec![yielded(), edit.clone()], StateReason::Tool, "Edit"),
            (vec![edit, yielded()], StateReason::Tool, "Edit"),
            (vec![yielded()], StateReason::BackgroundWork, ""),
            (vec![yielded(), yielded()], StateReason::BackgroundWork, ""),
        ] {
            let mut s = base();
            s.pending = calls;
            for grew in [true, false] {
                s.grew_recently = grew;
                s.quiet_secs = if grew { 0 } else { 5 };
                let v = derive_state(&s);
                assert_eq!(
                    (v.state, v.reason, v.detail.as_str()),
                    (AgentState::Busy, reason, named),
                    "grew: {grew}"
                );
            }
        }
    }

    /// #s1222, guards: what answers before rule 5 still answers before a Yield. A question asked
    /// beside it, the client's own wait, a queued prompt, and a process that is gone.
    #[test]
    fn a_background_wait_answers_after_the_rules_above_it() {
        let mut s = base();
        s.quiet_secs = 25;
        s.tool_children = Some(false);
        s.pending = vec![yielded(), pending("AskUserQuestion", true)];
        assert_eq!(derive_state(&s).reason, StateReason::Question);
        s.pending = vec![yielded()];
        s.client_wait = Some(ClientWait::Permission);
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.confidence),
            (
                AgentState::Wait,
                StateReason::Permission,
                Confidence::Observed
            )
        );
        s.client_wait = None;
        s.queued_prompt = true;
        assert_eq!(derive_state(&s).reason, StateReason::QueuedPrompt);
        s.queued_prompt = false;
        s.process = SessionProcess::Gone;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason, v.detail.as_str()),
            (
                AgentState::Idle,
                StateReason::ExitedMidWork,
                "exited with Yield pending"
            )
        );
    }

    /// Rule 6: an ended turn is idle, with the context split three ways.
    #[test]
    fn an_ended_turn_is_idle_with_context() {
        let mut s = base();
        s.last = TailLast::AssistantEnded;
        s.final_line = Some("All done.".into());
        assert_eq!(derive_state(&s).reason, StateReason::Done);
        s.ends_with_question = true;
        assert_eq!(derive_state(&s).reason, StateReason::EndedQuestion);
        s.ends_with_question = false;
        s.last_tool_error = true;
        assert_eq!(derive_state(&s).reason, StateReason::Error);
    }

    /// #249 — a turn the API killed is not a turn that finished. Before this, an API error was
    /// a `SystemNote` and nothing in the signals could see it: `last_tool_error` covers a failed
    /// TOOL result, so the verdict fell through to `Done` and the session said it had finished
    /// cleanly. Measured over 50 real sessions: 21 contain an API error and 2 END on one.
    #[test]
    fn a_turn_that_died_is_not_a_turn_that_finished() {
        let mut s = base();
        s.last = TailLast::AssistantEnded;
        s.final_line = Some("API error: overloaded (HTTP 529)".into());
        assert_eq!(
            derive_state(&s).reason,
            StateReason::Done,
            "the shape of the bug: with no failure signal this reads as a clean finish"
        );
        s.last_failure = true;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Idle, StateReason::Failed),
            "…and with it, the turn is reported as having failed"
        );

        // It wins over the other two endings. A dying turn does not end by ASKING anything —
        // its final prose is the error text, which `ends_with_question` can misread — and a
        // tool that failed earlier is not the reason this turn stopped.
        s.ends_with_question = true;
        assert_eq!(derive_state(&s).reason, StateReason::Failed);
        s.ends_with_question = false;
        s.last_tool_error = true;
        assert_eq!(derive_state(&s).reason, StateReason::Failed);
    }

    /// #252 — a session whose workflow fleet is still running is BUSY, however quiet its own
    /// transcript is. A `Workflow` call returns at once, so it leaves no pending tool, and the
    /// members write to their own files — so every other signal here says "nothing happening".
    #[test]
    fn a_running_fleet_keeps_the_session_busy() {
        let mut s = base();
        s.last = TailLast::AssistantEnded;
        s.final_line = Some("Fanned the work out.".into());
        assert_eq!(
            derive_state(&s).reason,
            StateReason::Done,
            "the shape of the bug: the launching turn ended, so the session reads finished"
        );
        s.fleet_running = true;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Busy, StateReason::Fleet),
            "…and with a live fleet it is busy instead"
        );

        // It must not age into `Stalled`, which is the BLOCKED bucket — a healthy fleet crying
        // wolf there is worse than the original wrong answer.
        s.quiet_secs = STALL_AFTER_SECS * 4;
        s.last = TailLast::User;
        assert_eq!(
            derive_state(&s).reason,
            StateReason::Fleet,
            "however long the parent transcript stays quiet, the fleet is why"
        );

        // But it does NOT outrank someone being asked something: a question still needs a
        // person while the fleet works.
        s.pending = vec![PendingTool {
            interactive: true,
            waits_on_background: false,
            id: "t1".into(),
            name: "AskUserQuestion".into(),
            started: false,
        }];
        s.process = SessionProcess::Alive;
        assert_eq!(
            derive_state(&s).reason,
            StateReason::Question,
            "a pending question outranks the fleet — the reader is still being waited on"
        );
    }

    /// Rule 7 + fallback: a fresh prompt is busy; the same state aged past the stall
    /// window with no child is idle·stalled — never busy forever.
    #[test]
    fn starting_ages_into_stalled() {
        let mut s = base();
        s.last = TailLast::User;
        assert_eq!(derive_state(&s).reason, StateReason::Starting);
        s.quiet_secs = STALL_AFTER_SECS;
        let v = derive_state(&s);
        assert_eq!(
            (v.state, v.reason),
            (AgentState::Idle, StateReason::Stalled)
        );
        // A live child holds it busy regardless of age.
        s.tool_children = Some(true);
        assert_eq!(derive_state(&s).state, AgentState::Busy);
    }

    /// The generic question heuristic: terminal `?` (ASCII and CJK) and closing offers.
    #[test]
    fn the_generic_question_heuristic() {
        assert!(generic_ends_with_question("Should I proceed?"));
        assert!(generic_ends_with_question("修复完成，需要发布吗？"));
        assert!(generic_ends_with_question(
            "Done.\n\nLet me know if you want the fix."
        ));
        assert!(!generic_ends_with_question("All shipped. CI is green."));
    }

    /// The event schema round-trips, and lowercase/kebab wire names hold.
    #[test]
    fn the_event_schema_round_trips() {
        let e = StateEvent {
            v: 1,
            ts: "2026-08-14T23:59:59Z".into(),
            sid: "abc".into(),
            agent: "claude".into(),
            cwd: Some("/w".into()),
            title: "t".into(),
            state: AgentState::Wait,
            prev: Some(AgentState::Busy),
            reason: StateReason::PlanApproval,
            detail: "plan ready".into(),
            confidence: Confidence::Observed,
            pid: Some(1),
            term: Some("%3".into()),
        };
        let j = serde_json::to_string(&e).unwrap();
        assert!(j.contains(r#""state":"wait""#) && j.contains(r#""reason":"plan-approval""#));
        let back: StateEvent = serde_json::from_str(&j).unwrap();
        assert_eq!(back.reason, StateReason::PlanApproval);
    }
}
