//! The canonical **message log** — the Layer 1 ↔ Layer 2 contract of the session
//! engine (see `design/parser-engine.md` §0, §6.1-resolved).
//!
//! A `Message` is the fine-grained "one message per interesting line/content-item"
//! vocabulary an agent's **raw parser** (Layer 1, `tokenize`) emits. It is the **shared,
//! agent-neutral interface**: each agent's L1 decoder maps *its own* raw transcript format
//! onto these variants — including the richer ones (`Completion`, `Command`, `SkillBody`,
//! `SystemNote`, `QueueOp`, `Attachment`). Because agents name/shape these things
//! differently, all of that format parsing is L1's job; the variants carry **structured,
//! normalized fields**, never raw agent strings. The agent-agnostic **replay / state
//! builder** (Layer 2, `replay`) folds the stream into the block list — back-patch, thinking
//! clock, user-turn stamping, queue lifecycle, turn grouping — and parses **no** raw agent
//! format. An agent that has no analogue for a variant (Codex emits no `QueueOp` or
//! `SkillBody`) simply never produces it.
//!
//! Phase note: no variant carries a built `Block` (the M14 block-model lift) — `ToolUse`
//! holds raw `name`/`input`/`cwd` and L2 shapes the block via `Shaping::build_tool`; the
//! richer content variants carry structured fields L1 fills in. `Attachment` is a leaf value.
//! One later, separately-gated step remains: the incremental phase's `seq`/`offset`/`Reset`
//! envelope (§5.2 Phase 6). `tokenize`/`replay` are pure and I/O-free (§3.6's sans-I/O core).

use crate::engine::tasks::TaskOp;
use crate::model::{AgentStatus, AssistantPhase, Attachment, EpochSeconds};
use serde_json::Value;

/// Which queue-operation a `queue-operation` line performed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueOpKind {
    Enqueue,
    Remove,
    Dequeue,
    /// The queue was **emptied** (`popAll`) — what an EDIT of a queued message looks like: the
    /// client drops everything pending and immediately re-enqueues the corrected text.
    ///
    /// Its `content` names only the item the reader was acting on (typically the last one), **not**
    /// the set it removed — measured on a session where two items were pending and the record named
    /// one of them. So this can never be folded as a [`Remove`](Self::Remove), which takes a single
    /// item BY CONTENT: that would drop the named marker and leave every other one rendering as
    /// though it were still pending, while the client had already emptied the queue (#242).
    PopAll,
}

/// What a [`Message::SystemNote`] IS — the notes all render through one path and read as one
/// blob of injected text, so anything that has to treat one differently needs this rather than
/// a guess at its wording (#249).
///
/// `Plain` is every note that carries no special meaning, and is the `Default`, so a call site
/// that has nothing to say writes `NoteKind::default()` and behaves exactly as it did before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NoteKind {
    /// Ordinary injected content: an `isMeta` body, a compact summary, a task notification.
    #[default]
    Plain,
    /// The TURN ITSELF failed, as opposed to a tool inside it. A turn that ends on one DIED; it
    /// did not finish, and telling those apart is what #249 is about — `last_tool_error` already
    /// covers a failed tool result, and nothing covered this.
    ///
    /// What qualifies today: Claude's `isApiErrorMessage` records and its `system`/`api_error`
    /// records (#236), and Codex's `task_complete` carrying an error. Named for the meaning
    /// rather than for the API, so an agent whose turns fail some other way fits here too.
    Failure,
    /// A reply the CLIENT wrote in the agent's place (#s499): drawn as a note, since the agent
    /// never said it, and still the turn's last word to the state signals, as the prose it used
    /// to fold to was, so a session ending on one keeps the state it had.
    ///
    /// What qualifies today: Claude Code's placeholder, the `<synthetic>` reply "No response
    /// requested." it splices in when a resumed conversation ends on a prompt no answer followed.
    ClientReply,
    /// The reply that closed a turn the client opened by itself, when the agent had nothing to
    /// say (#s922, #s924): drawn as a [`NoteKind::ClientReply`] is. To the state signals it ends
    /// the turn and changes nothing else: the last word stays the last real answer's, so a
    /// session card keeps that answer's line, and its question, after each background job.
    ///
    /// What qualifies today: a Claude reply flagged `closesQuietTurn` (client 2.1.339) whose only
    /// text is the placeholder "No response requested.", the model's or the client's.
    QuietReply,
    /// A sub-agent's own background task told it something (#s918, #s920): a command's end, a
    /// Monitor event, a check-in. It folds to [`crate::model::Block::TaskNotice`], which joins
    /// the run of calls it arrived in rather than ending it.
    ///
    /// What qualifies today: each notice that is no agent's report in a Claude sub-agent's
    /// pickup of its tasks' notices mid-turn. One picked up between turns is a plain note, which
    /// ends a run a turn that ended in thought left open (#s920 review).
    TaskNotice,
}

/// The session a relayed message arrived from as a session message (#s655): what a
/// [`Message::PeerText`] would have carried, but the raw text it was queued under, which the
/// `UserInbox`'s `text` already is.
#[derive(Debug, Clone)]
pub struct InboxPeer {
    pub from: String,
    pub mode: Option<String>,
    pub text: String,
    pub addr: Option<String>,
}

/// One entry in the canonical message log. Ordered exactly as the transcript's lines
/// (and, within a line, its content items) appear.
#[derive(Debug, Clone)]
pub enum Message {
    /// The start of a successfully-parsed transcript line, carrying its epoch-seconds
    /// timestamp. Drives the deferred user-turn stamping: the fold stamps the *previous*
    /// line's turns with the running `pending_ts`, then adopts this line's ts — exactly
    /// `parse_main`'s `pending_ts` / `stamped` dance, so `user_times` come out identical.
    LineStart(Option<EpochSeconds>),
    /// Assistant prose content item (already non-empty).
    AssistantText(String),
    /// Assistant prose the person cut off mid-stream (#s305, `Block::AssistantCutOff`).
    AssistantCutOff(String),
    /// Assistant prose with an explicitly persisted phase.
    AssistantMessage {
        text: String,
        phase: AssistantPhase,
        inferred: bool,
    },
    /// Assistant thinking content item + this line's ts (the fold computes the duration
    /// as `ts − the previous line's ts` — CC's thinking clock, #57).
    Thinking {
        text: String,
        ts: Option<EpochSeconds>,
    },
    /// A `tool_use` (an ordinary tool or an `Agent`/`Task` spawn) — its **raw** fields
    /// (the join `id`, the tool `name`, the call `input`, and the session `cwd` used to
    /// relativize path targets), NOT a built block. The fold builds the block via the
    /// agent's `Shaping::build_tool` hook, then appends it, records `id → index` for the
    /// back-patch, and tracks the most recent `Skill`. Keeping the raw fields here (rather
    /// than a `Block`) is the block-model lift: Layer 1 no longer shapes blocks.
    ToolUse {
        id: String,
        name: String,
        input: Value,
        cwd: String,
    },
    /// #s1107: a call really started (Claude Code's `call-started` record, 2.1.349+), by the
    /// call's id, at that record's time. It comes before the call's own record or after it; the
    /// fold keeps the first for each id and, for a shaping that times calls, gives the call its
    /// wait (`ToolExecution::wait`) from it when the call's result joins.
    CallStarted { id: String, at: EpochSeconds },
    /// A `tool_result` to join by id: its text plus the message-level `toolUseResult`
    /// metadata (`Value::Null` when absent).
    ToolResult {
        tool_use_id: String,
        text: String,
        tur: Value,
        /// Whether this result reports a FAILURE, when the agent's format says (#23/#26):
        /// Claude's `is_error` content key — written on failure and OMITTED on success (for
        /// every tool but Bash), so for Claude an absent key decodes as `Some(false)` and
        /// `is_error` is never `None`. `None` is reserved for formats that give no signal
        /// either way (Codex rollouts carry none) — "unknown" stays distinct from "succeeded",
        /// so a consumer computing a failure RATE can exclude the undecidable instead of
        /// silently counting it as success.
        is_error: Option<bool>,
    },
    /// A genuine human turn, classified as neither a command nor injected/system content.
    /// Ordinary transport text is cleaned by L1; rejected quotation candidates retain their
    /// complete input. Becomes a `UserText` block.
    UserText { text: String },
    /// A human turn with exact-match quotation metadata and complete original text.
    UserReply {
        text: String,
        context: crate::model::ReplyContext,
    },
    /// A message the person sent through a relay, whose signature the adapter verified (#s272).
    /// The fold makes it a `UserInbox` block the first time its id is met in the session, and a
    /// `UserText` of `text` after that. `text` is what the turn would be as ordinary text (it is
    /// also the content a queued copy is matched by); `words`, `inbox` and `images` are the
    /// message read whole, its pictures becoming attachments after it.
    UserInbox {
        text: String,
        words: String,
        inbox: Box<crate::model::Inbox>,
        images: Vec<Attachment>,
        /// The session it came from, when it arrived as another session's message (#s655): a
        /// later copy of its id is then that session's `PeerText`, as it was before the check.
        /// The person's card carries no address, so the fold learns the sender's name only from
        /// such a copy, which a resumed fold reads back from its committed blocks as well.
        peer: Option<Box<InboxPeer>>,
    },
    /// A notice from agent-accounts whose signature the adapter verified (#s754). The fold makes
    /// it an `AccountNotice` block the first time its id is met in the session, and a `UserText`
    /// of `text` after that. `text` is what the turn would be as ordinary text, and the content a
    /// queued copy is matched by.
    AccountNotice {
        text: String,
        notice: Box<crate::model::Notice>,
        /// Picked up into the turn the agent was running (a `queued_command` pickup): it has no
        /// client turn of its own, so no duration of its own follows it.
        mid_turn: bool,
    },
    /// A message from another agent session (#s79): opens a turn like a prompt and becomes a
    /// `PeerText` block, never a `UserText` — the person did not type it. `text` is the message
    /// alone; `from` and `mode` name the sending session as the client recorded them.
    ///
    /// `queued` is the RAW text the client queued it under, when it arrived mid-turn: the fold
    /// matches the pending queue on it exactly as it does a queued prompt (#52), so a peer
    /// message's queue item is popped at pickup. `None` for one delivered between turns.
    PeerText {
        from: String,
        mode: Option<String>,
        text: String,
        queued: Option<String>,
        /// The address it came from (`uds:/tmp/cc-socks/<pid>.sock`, `bridge:session_…`), when
        /// the record says: a reply's `to` names it, and the fold learns the sender's name for it
        /// (#s355).
        addr: Option<String>,
        /// What a message `agent-monitor relay` typed says of itself (#s890), when it is one.
        relay: Option<Box<crate::model::Relay>>,
    },
    /// Injected/system content that isn't a human turn — a caveat-stripped `isMeta` body, a
    /// `/compact` summary, a task-notification's one-line summary, or an orphan skill body.
    /// Becomes a foldable `ToolResult` block. L1 has already reduced it to its final text.
    ///
    /// `kind` says what the note IS, because two consumers need to tell one note from another
    /// and neither can do it from the text (#249): the state machine, which must not read a
    /// turn killed by an API error as a clean finish, and the renderer, which folds every note
    /// into the same result gutter (the #236 follow-up). Defaults to [`NoteKind::Plain`], so a
    /// note nobody has classified behaves exactly as it did before.
    SystemNote { text: String, kind: NoteKind },
    /// A notice of a background command's end, with the output the client recorded beside it, or
    /// of whatever else ended a Yield's wait (#s1221, #s1222). L1 has read all of it: the fold
    /// places the row ([`crate::model::Block::TaskDelivery`]). It opens no turn and is no word of
    /// the agent's, so the state signals pass it by.
    TaskDelivery(Box<crate::model::TaskDelivery>),
    /// A reply the safety classifier STOPPED (#s378): the message id of the refused reply and the
    /// category the client recorded for it, from the reply's own record. It draws nothing itself;
    /// the fold remembers it for the note that names it ([`Message::RefusedNote`]).
    Refused {
        id: String,
        category: Option<String>,
    },
    /// The client's note to the model that a reply was stopped (#s378), naming that reply's
    /// message id. Folds to `Block::SafetyStop` when the fold met the reply it names, and
    /// otherwise to the result line any other note is (`text` is exactly what that note's
    /// `SystemNote` would have carried). `kept_nothing` is the client's word that it kept nothing
    /// of the stopped reply, so no record of it exists to be met (`isVirtual`, Claude Code 2.1.335+,
    /// #s843): such a note is the mark all the same, with no category, since only the reply's own
    /// record carries one.
    RefusedNote {
        id: String,
        text: String,
        kept_nothing: bool,
    },
    /// The client's API-error record after a stopped reply, naming that reply (#s470, Claude Code
    /// 2.1.322): the same event as [`Message::RefusedNote`] recorded another way, and folded the
    /// same way, to the reply's `Block::SafetyStop` mark when the fold met the reply and otherwise
    /// to the result line (`text` is exactly what the record's failure `SystemNote` would have
    /// carried). Unlike the note it is still a FAILURE to the state signals, as the
    /// [`NoteKind::Failure`] note it replaces was: the client ended the request with an error.
    RefusedError { id: String, text: String },
    /// An assistant record begins (#s500): its own id, ahead of the messages its content makes.
    /// It draws nothing; the fold remembers where each record of the open turn began, so a note
    /// that withdraws records ([`Message::RetryNote`]) can find what they drew.
    ReplyRecord { uuid: String },
    /// The client's note to the model after it withdrew a reply whose tool call it could not use
    /// and asked for a retry (#s500), naming the withdrawn records by id. Folds to
    /// `Block::Withdrawn`, the reply folded under it, when the named records are exactly the last
    /// ones the fold met in the open turn and drew only thinking and prose; otherwise to the result
    /// line any other note is (`text` is exactly what that note's `SystemNote` would have carried).
    RetryNote { ids: Vec<String>, text: String },
    /// The transcript ran with the agent's Bash sandbox ON (#s381): Claude Code's
    /// `sandbox_instructions` attachment at the head of a session or a sub-agent. Draws nothing;
    /// the fold remembers it, through the meta stream, for the runs below.
    SandboxOn,
    /// Where a call's command ran, as its result's record says (#s381; Claude Code's `sandboxed`):
    /// `inside` the sandbox or not. An inside run also says the sandbox was on. Draws nothing
    /// itself; in a fold that knows the sandbox was on, an outside run marks its call.
    SandboxRun { tool_use_id: String, inside: bool },
    /// The client says a hook answered yes to the permission prompt this call raised, in place of
    /// the person (#s1398), its result already joined. The fold marks the call
    /// (`ToolExecution::allowed_by_hook`).
    AllowedByHook { tool_use_id: String },
    /// The client says a call was refused before it ran (#s594; Claude Code's
    /// `toolDenialBeforeRun`, or the person's no at its permission prompt), its result already
    /// joined. The fold marks the call Declined in place of the Failed its error made it, its output
    /// the person's own reason (`words`) when they gave one, else none: the client's sentence to the
    /// model goes, as a refused edit's does. `warning` is what the permission prompt showed before
    /// they refused (#s1397), when the record says, kept apart from their words. A question is left
    /// to its own reading (#281), which already says the reader refused it.
    ToolDeclined {
        tool_use_id: String,
        words: Option<String>,
        warning: Option<String>,
    },
    /// The client says a hook, a permission rule or auto mode stopped a call before it ran
    /// (#s600; Claude Code's `toolDenialKind` "permission-rule" or an auto mode kind), its result
    /// already joined. The fold marks the call Blocked in place of the Failed its error made it,
    /// its output `reason`, the client's text as the result carries it, which names the hook, the
    /// rule or auto mode and why (`None`: the output the result gave stays). A question is left
    /// to its own reading (#281).
    ToolBlocked {
        tool_use_id: String,
        reason: Option<String>,
    },
    /// The client says the person stopped a call while it ran (#s949; Claude Code's
    /// `toolCallEnded` "stopped_during_run", 2.1.340), its result already joined. The fold marks
    /// the call Cancelled in place of the Failed its error made it (or the Declined an edit's
    /// refusal text made it): it was stopped, and may have run in part. Its output stays as the
    /// result left it. A question is left to its own reading (#281). `timing_unknown` when the
    /// record does not say whether the call ran at all (#s1114: Claude Code's `toolCallEnded`
    /// "end_unknown", 2.1.352, the session ended before its result was recorded): the fold then
    /// sets `ToolExecution::stop_timing_unknown` as well, so an edit claims no more than that it
    /// was stopped and may be partly applied.
    ToolStopped {
        tool_use_id: String,
        timing_unknown: bool,
    },
    /// A loaded skill's instruction body (L1-detected). The fold nests it into the most
    /// recent `Skill` tool block; if there is none, it falls back to `fallback` as a
    /// `SystemNote`-style result block. Only L1 knows the raw format; the fold only places it.
    SkillBody { text: String, fallback: String },
    /// A slash-command invocation (`/name args`) with any inline stdout — L1-parsed from
    /// Claude's `<command-name>`/`<command-args>`/`<local-command-stdout>` wrappers. Becomes
    /// a `Command` block.
    Command {
        name: String,
        args: String,
        output: Vec<String>,
    },
    /// Standalone local-command stdout (no command line on the same message). The fold
    /// appends it to the preceding `Command` block, else starts a command-less one.
    CommandStdout { text: String },
    /// A consumed mid-turn prompt (`queued_command` with `commandMode == "prompt"`) —
    /// rendered as a user turn at the point it took effect.
    AttachmentPrompt { text: String },
    /// A file / plan / image attachment to surface as-is. A `File` one the person's prompt
    /// named ([`Message::Mentions`]) is marked given as it is folded.
    Attachment(Attachment),
    /// The names the person wrote after an `@` in the prompt just before (#s836, #s838), as the
    /// agent's client reads a mention. An adapter emits it at the end of a record that THE PERSON
    /// wrote, and only there: not an agent's prompt to a sub-agent, not a record of another
    /// origin, not a message relayed from another session, and for a reply only the person's own
    /// words, never what they quoted. It draws nothing. The fold marks each `File` attachment that
    /// follows the prompt block, with nothing but attachments between, and that one of the names
    /// names ([`Attachment::named_by`]), as given: the person gave it with the prompt. An empty
    /// list ends what the prompt before it gave: files a client put into the context follow.
    Mentions(Vec<String>),
    /// Where the images of the latest user prompt were saved on disk, in the order the prompt
    /// carried them (#324: Claude's `inlined_image_paths`, written a record or two after a prompt
    /// with pasted images). The fold back-patches each onto its image's `Attachment::path`, as it
    /// does a `TurnDuration` onto the turn head, and only when the counts agree: a path on the
    /// wrong image would offer the wrong file.
    ImagePaths { paths: Vec<String> },
    /// A task-queue operation (#15) — emitted by an agent's L1 ALONGSIDE the
    /// `ToolUse` when it sees a `TaskCreate`/`TaskUpdate` call (only the tokenizer
    /// sees tool inputs; the built `ToolUse` block doesn't retain them). Folded by
    /// the ACCUMULATOR into the session's [`TaskList`](crate::engine::tasks::TaskList)
    /// — not by the block replayer, so the block oracle and its equivalence gates
    /// are untouched. An agent with no task tools (Codex) never emits it.
    TaskOp(TaskOp),
    /// A `queue-operation` line + its content (if any). The fold owns the queue
    /// *lifecycle* (marker emit, FIFO pop, immediate-pickup suppression) but no longer
    /// parses the content: `prose` is L1's classification of whether this enqueue should
    /// render as a visible `⧗ queued` marker (vs. a silent bookkeeping entry).
    /// How long the turn that just ENDED took, in milliseconds, from Claude's
    /// `system`/`turn_duration` record (#257). It closes a turn rather than opening one, so the
    /// fold back-patches it onto the turn head already stamped, floored to the whole seconds a
    /// reader is shown. `at` is the record's own timestamp, which the fold needs to tell a real
    /// duration from a burst: 6 records in 3,444 are written within a millisecond or two of a turn
    /// head, and a turn that took a minute cannot have opened 10 ms ago. `at` less `ms` is when
    /// the work began, which tells a notice's own work from the work it followed (#s754).
    TurnDuration { ms: u64, at: Option<EpochSeconds> },
    QueueOp {
        op: QueueOpKind,
        content: Option<String>,
        prose: bool,
        /// Why the client performed this op, verbatim from the record (`absorbed_mid_turn` on
        /// nearly every `remove`, `delivered_to_agent` twice in the whole corpus), or `None`
        /// when it said nothing. Carried as DATA and deliberately not rendered: measured over
        /// 3,093 prose removes in the owner's transcripts, 99.4% are followed by the delivery
        /// of that same text, so the page already answers "where did my queued message go?" by
        /// showing the message. Kept because it is the only machine-readable statement of
        /// intent on the record, and a consumer that needs it should not have to re-parse the
        /// line (#242).
        reason: Option<String>,
    },
    /// An agent/task **completion** — the structured form of Claude's `<task-notification>`,
    /// parsed by L1 so the fold never sees the raw format. The fold emits an `AgentDone`
    /// block and back-patches the matching `SubAgent`'s terminal status. `status` is `None`
    /// when the source carried no status word the adapter knows (the fold then reads
    /// `AgentDone` as `Unknown` but leaves the spawn's status untouched), and
    /// `AgentStatus::Waiting` for a report the client words as waiting on the agent's own
    /// background work (#s917). Join by `tool_use_id` first, else `task_id`.
    Completion {
        /// The spawning `Agent`/`Task` tool_use id (`<tool-use-id>`) — the primary join to the
        /// `SubAgent` spawn. Empty when the notification carried none.
        tool_use_id: String,
        /// The `<task-id>`; for an agent completion this **is the agent's id** (fallback join,
        /// matched against `SubAgent.agent_id`). Empty when absent.
        task_id: String,
        /// Terminal state (`<status>`); `None` when the notification carried none.
        status: Option<AgentStatus>,
        /// Human description from the notification (`Agent "…"`).
        description: String,
        /// The agent's returned text (`<result>`), if any.
        result: Option<String>,
    },
    /// A **context-compaction boundary** — the metadata half of a compaction, from the
    /// record the agent writes at the cut. The fold pushes a summary-less
    /// [`Block::Compaction`](crate::model::Block::Compaction); the prose arrives next as
    /// [`CompactSummary`](Self::CompactSummary).
    CompactBoundary {
        trigger: crate::model::CompactTrigger,
        pre_tokens: u64,
        post_tokens: u64,
    },
    /// A late before/after context-usage pair for the compaction boundary immediately before
    /// it. Some agents persist the boundary first and the compacted context size in a following
    /// usage snapshot, so Layer 1 cannot populate both fields in `CompactBoundary`. The fold
    /// back-patches that divider when this arrives; without a preceding divider it is ignored.
    CompactUsage { pre_tokens: u64, post_tokens: u64 },
    /// The **continuation summary** written back after a compaction — the prose half.
    /// The fold fills it into the `Compaction` block it follows, with at most attachments and
    /// task rows between (#s1469); with no such block it degrades to a `SystemNote`-style result
    /// block, which is what this content rendered as before compactions were paired.
    CompactSummary {
        text: String,
        /// What the agent was also given beside the summary (#s1469), where the record says.
        kept: Option<crate::model::KeptMessages>,
    },
    /// Why the client compacted (#s828), from the notice it writes a few records after the
    /// boundary. The fold sets it on the divider that notice follows, reaching back over the
    /// files the compaction put back and nothing else; with no such divider it is ignored.
    CompactCause { cause: crate::model::CompactCause },
}

impl Message {
    /// Can this message open a **turn** — i.e. author a `UserText`/`Command` block (#96 §6.1)?
    ///
    /// The set is every `Replayer::apply` arm that pushes one, and it lives here so a new arm
    /// sits beside the predicate it must update. Read off the fold, not guessed: `CommandStdout`
    /// belongs because it pushes a `Block::Command` when there is no preceding `Command` to
    /// attach to — the case that is easy to miss. `SkillBody` and `QueueOp` push a `ToolResult`
    /// and a `QueueEvent` and are excluded.
    ///
    /// **Over-approximating is safe, under-approximating is not**: a missed line loses a resume
    /// point, while a spurious one only wastes a capture that the "did it author a block?" check
    /// then discards.
    pub fn can_open_turn(&self) -> bool {
        matches!(
            self,
            Message::UserText { .. }
                | Message::UserReply { .. }
                | Message::UserInbox { .. }
                // #s754: a later copy of a notice is the text it is, which opens a turn. A first
                // one authors a notice, which opens none: its capture is kept, but the frontier
                // sits only at a turn head or a queue marker (`finalize_completed`), so it never
                // matches one and is dropped once the frontier passes it.
                | Message::AccountNotice { .. }
                | Message::PeerText { .. }
                | Message::Command { .. }
                | Message::CommandStdout { .. }
                | Message::AttachmentPrompt { .. }
        )
    }
}
