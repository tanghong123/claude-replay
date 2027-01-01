//! The **agent-neutral render-block vocabulary**: the [`Block`] data model (+ [`Attachment`],
//! [`SubAgent`], [`AgentStatus`], …) and its classification — [`block_kind`] and the coarse
//! [`fold_key`] / fine [`BlockKind::html`] projections that drive folding and styling. The
//! machinery that *builds* these blocks — the Layer-2 `Replayer` fold and its `Shaping`
//! seam — lives in `engine::replay`; each agent's Layer-1 tokenizer in the
//! `claude-replay-agents` families. Nothing here is dropped or truncated;
//! what shows collapsed is a fold-policy decision made in `view`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Agent-neutral quotation pairs, recognized at the native message boundary.
/// Version 1 preserves all remaining text in `context` and any explicit overall request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyContext {
    pub version: u8,
    pub items: Vec<ReplyItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub context: String,
}

/// One selected passage and its associated user-authored text, in source order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyItem {
    pub quote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ReplyResponse>,
}

/// Explicit comments and undelimited following text remain distinct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyResponse {
    Comment { text: String },
    FollowingText { text: String },
}

/// A tool call's persisted terminal state. Agent adapters normalize their native words onto this
/// small vocabulary; an absent status remains distinct from an explicit unknown terminal word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolStatus {
    Completed,
    Failed,
    Declined,
    /// Stopped before it ran by a hook, a permission rule or auto mode (#s600; Claude Code's
    /// `toolDenialKind` "permission-rule" or an `automode-*` kind): it never ran, and no person
    /// said no.
    Blocked,
    Cancelled,
    Unknown,
}

/// Exact elapsed time recorded for a tool call. Keeping seconds + nanoseconds avoids throwing
/// away sub-millisecond executions while remaining JSON/cache friendly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDuration {
    pub secs: u64,
    pub nanos: u32,
}

/// Structural execution facts associated with a canonical tool block. Presenters decide how to
/// display them; adapters never bake status/duration prose into command output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolExecution {
    pub status: Option<ToolStatus>,
    pub exit_code: Option<i32>,
    pub duration: Option<ToolDuration>,
    /// The command ran OUTSIDE the agent's Bash sandbox in a transcript that ran with the sandbox
    /// on (#s381, Hong's choice on #s372): Claude Code records `sandboxed` on every Bash result,
    /// and a `false` there means something only where the sandbox was on, since with it off every
    /// command runs outside it. The pages and the TUI mark such a card; `--json` does not carry it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside_sandbox: bool,
    /// The command's output reported a failure that its exit code did not show (#s827): Claude
    /// Code 2.1.334 records `hiddenRunFailure` on a Bash result when the printed text of a test
    /// run, a build, a type check or a linter reports a failure and the exit code may be another
    /// program's, as after a pipe into `tail`. It is not the call's status: the call keeps the
    /// status its result gave it, and is never Failed for this. The pages and the TUI mark such a
    /// card; `--json` does not carry it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_failure: Option<HiddenFailure>,
    /// A Cancelled call whose record does not say whether it was stopped before it ran or while
    /// it ran (#s956): Antigravity's `CANCELED` step, and a Claude Code call whose session ended
    /// before its result was recorded (#s1114, `toolCallEnded` "end_unknown", 2.1.352). Claude
    /// Code otherwise says which (`toolCallEnded`, #s949), and a Cancelled call without this was
    /// stopped while it ran. The pages and the TUI say of such an edit only that it was stopped and
    /// may be partly applied; `--json` does not carry it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop_timing_unknown: bool,
    /// How long the call waited before it ran (#s1107, Hong's choice on #s1102): the timestamp of
    /// Claude Code's `call-started` record for it (2.1.349+, written when a Bash, Edit, Write or
    /// TaskStop call really starts) minus its call record's, recorded with its time (`duration`,
    /// which still runs from the call record to its result). `None` for a call with no
    /// `call-started`, and for one whose wait was not positive. The pages and the TUI note a wait
    /// of a second or more beside the time (`present::tool_wait_note`); `--json` carries every
    /// one as `wait_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<ToolDuration>,
    /// A hook, not the person, said yes to the permission prompt this call raised (#s1398, Hong's
    /// choice on #s1400): Claude Code 2.1.358 records it in the result's `permissionDecision`. The
    /// pages and the TUI say so beside the time (`present::tool_notes`); `--json` carries it as
    /// `allowed_by: "hook"`. A yes the person gave says nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allowed_by_hook: bool,
}

impl ToolExecution {
    /// A call of which nothing is known yet: what a fact that comes before any other is put on.
    pub const NONE: Self = Self {
        status: None,
        exit_code: None,
        duration: None,
        outside_sandbox: false,
        hidden_failure: None,
        stop_timing_unknown: false,
        wait: None,
        allowed_by_hook: false,
    };
}

/// What a command's output reported that its exit code hid (`ToolExecution::hidden_failure`,
/// #s827), as Claude Code names it: `tests` for failed tests, `other` for the rest (a linter's
/// errors, coverage under its bar, a file that did not load).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HiddenFailure {
    Tests,
    Other,
}

impl HiddenFailure {
    /// The client's own word for it, `None` for a word it is not known to write.
    pub fn from_client(word: &str) -> Option<Self> {
        match word {
            "tests" => Some(Self::Tests),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    /// The mark a card wears for it, on every surface that draws one.
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Tests => REPORTED_FAILED_TESTS,
            Self::Other => REPORTED_A_FAILURE,
        }
    }
}

/// The mark on a call whose output reported failed tests its exit code hid
/// (`HiddenFailure::Tests`, #s827).
pub const REPORTED_FAILED_TESTS: &str = "reported failed tests";

/// The mark on a call whose output reported another failure its exit code hid
/// (`HiddenFailure::Other`, #s827).
pub const REPORTED_A_FAILURE: &str = "reported a failure";

/// A tool call that PUBLISHED something — a durable, addressable thing the reader may want to
/// open, rather than an effect confined to the machine. Today that is Claude's `Artifact`
/// tool, whose identity (the URL) exists only in the result's prose; an adapter lifts it here
/// so both frontends can link it instead of leaving a bare string in the output.
///
/// Deliberately a fact ABOUT a tool call, not a block of its own: an artifact publish is a
/// tool use — it has a status, a duration, and a place in the turn — and the readable summary
/// of a session's artifacts is a *roster* (one entry per URL, however many republishes), which
/// belongs to a client that can group, not to the per-call block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    /// What to call it: the `title` the tool was given, else the file's stem.
    pub name: String,
    /// The published URL — the STABLE identity. Republishing the same artifact keeps it, so a
    /// roster groups on this and never on the source path (a republish may come from another
    /// file, or from another conversation via the `url` parameter).
    pub url: String,
    /// The one-line description the call supplied, if any.
    pub description: String,
    /// The emoji the call chose as a favicon, if any — shown as the roster's bullet.
    pub icon: String,
    /// The files this call REMOVED from the artifact (#s155), as its result recorded them —
    /// relative paths, in order. A removed file has no home to link, and neither the card's link
    /// nor the result's prose says this call removed it, so this is the only record of it. Empty
    /// for every publish that removed nothing (nearly all of them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    /// How many of the call's `edits` the result says it APPLIED (#s182, `editsApplied`, Claude
    /// Code 2.1.303): an edit of a file in the artifact by `old_str`/`new_str`, whose hunks the
    /// block's `diffs` carry. The result is the fact and the input the request, so a count below
    /// the edits sent is said on the card. `None` for a publish that sent no edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits_applied: Option<usize>,
}

/// The questions a call put to the reader, with every option it offered (#255) — and, once the
/// call is answered, what the reader said to each (#280).
///
/// The transcript records all of it — each question's header, whether it took more than one
/// answer, and every option's label AND description — while the viewer used to show the first
/// question's text and the labels that came back. On a two-question call offering three options
/// each, that is 2 of the 8 things the asker wrote.
///
/// Carried as a fact ABOUT the call for the same reason [`Published`] is: the questions are the
/// call's own input, and a block of their own would break the turn into pieces that are not
/// what happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    /// The questions, in the order they were put.
    pub questions: Vec<AskedQuestion>,
    /// Why the call came back WITHOUT an answer (#281), when it did. `None` while the call waits
    /// and once it is answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unanswered: Option<Unanswered>,
    /// What the reader said when they declined (#s684): the words the client's refusal attributes
    /// to them ("…the user said:"), without the note to the model it may add after them, with
    /// `unanswered` [`Unanswered::Declined`]. `None` for a bare decline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// Why a call that put questions to the reader came back with no answer (#281).
///
/// A call that has come back is not waiting, whatever it carries — yet the card said "Waiting
/// for user input" about every one of these, forever: 25 of the 223 questions in the owner's
/// sessions, measured, one in nine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unanswered {
    /// The client stopped waiting after this long, and the agent went on without an answer.
    TimedOut { after_ms: u64 },
    /// The reader dismissed the question in the client, and the agent was told not to proceed.
    Declined,
    /// The reader chose to DISCUSS the questions instead of answering (#s684): the client denied
    /// the call and asked the agent to find out what they want to clarify. Any answers or notes
    /// they had given by then are on the questions.
    Discussed,
    /// The call failed for some other reason; its result says which.
    Failed,
}

/// One question of an [`Asked`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedQuestion {
    /// The short chip the asker labelled it with ("Project space", "Release").
    pub header: String,
    /// The question itself.
    pub question: String,
    /// Whether more than one option could be chosen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multi_select: bool,
    /// Every option offered — label and description both, because the description is where the
    /// trade-off was written.
    pub options: Vec<AskedOption>,
    /// What the reader answered (#280), as the client recorded it: an option's label, several
    /// labels comma-joined for a multi-select, or the reader's OWN words, typed instead of
    /// picked. `None` until the call is answered, and for a question answered with notes alone.
    ///
    /// Carried verbatim; which options it names is the presenter's question. The card used to
    /// learn the answer from the result's prose, which cannot be read back in general — the
    /// reader's own quotes end a quoted answer early — and it only ever matched labels, so a
    /// typed answer (one in five, measured) was drawn nowhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The notes the reader attached to the answer (#280); empty when none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// One option of an [`AskedQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedOption {
    /// What the option was called — the text an answer comes back as.
    pub label: String,
    /// What it meant; empty when the asker wrote none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What the asker DREW for it (#282): an ASCII mockup, a file tree, a code sketch — shown
    /// beside the options so the reader can compare them, and verbatim, since its whitespace is
    /// the drawing. Empty when the option has none (most do not: 260 of 832 had one, measured).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
}

impl Published {
    /// How the artifact reads in a tool header: `🧭 rowt-deck`, or just the name when the
    /// call chose no emoji.
    pub fn label(&self) -> String {
        if self.icon.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.icon, self.name)
        }
    }
}

/// The role an assistant prose message played in its turn. Some agents persist this distinction
/// directly (Codex calls them `commentary` and `final_answer`); others expose an equivalent
/// structural signal (Claude's `stop_reason`). When neither is conclusive the adapter keeps using
/// unphased [`Block::AssistantText`] instead of guessing from the prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssistantPhase {
    Commentary,
    Final,
}

// ── semantic aliases for otherwise-ambiguous primitives ────────────────────────────────────
// Transparent type aliases (not distinct types): they make a field's *meaning* — and its unit
// — readable at the API surface, without the `.0` ergonomics of a newtype. Use them wherever
// the public data model carries one of these quantities.

/// A flat, **zero-based index into a [`Session`](crate::Session)'s `blocks`** — the position of
/// a block in the top-level stream (a valid subscript, `session.blocks[i]`). It is **not** a
/// byte offset into the transcript nor a line number.
pub type BlockIndex = usize;

/// An absolute instant as **seconds since the Unix epoch, 1970-01-01T00:00:00 UTC**. Parsed
/// from the transcript's ISO-8601 UTC timestamps (`…Z`), so it is **UTC-based and
/// timezone-independent** — no local-zone offset is ever applied; render in whatever zone you
/// like. `f64` keeps sub-second precision (transcripts are whole-second in practice). A
/// duration is the difference of two of these, in seconds.
pub type EpochSeconds = f64;

/// A monetary amount in **US dollars** — e.g. an estimated token cost (dollars, not tokens).
pub type UsdCost = f64;

/// A byte offset into a transcript file (a position, not a length/count).
pub type ByteOffset = u64;

/// A spawned sub-agent's id — its [`SubAgent::agent_id`] (== the completion event's
/// `AgentDone::agent_id`), which also names the child transcript file `agent-<id>.jsonl`. The
/// key of a [`Session`](crate::Session)'s `sub_agents` map ([`SubAgentMeta`]).
pub type AgentId = String;

/// One hunk of a Claude Code `structuredPatch` — gives the real file line
/// numbers so an Edit diff can number its rows correctly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hunk {
    /// 1-based line number of this hunk's first line on the OLD side.
    pub old_start: usize,
    /// 1-based line number of this hunk's first line on the NEW side.
    pub new_start: usize,
    /// Patch lines; each begins with ' ' (context), '+' (added), or '-' (removed).
    pub lines: Vec<String>,
    /// Which file this hunk belongs to, when the source says (#263). An Edit's
    /// `structuredPatch` is one file and the call's own target names it, so this stays `None`
    /// there and nothing about an Edit's rendering changes. A Bash command that edited files
    /// records `bashEditDiff`, which is several files at once and whose call target is the
    /// COMMAND — so each hunk has to carry its own name or the reader cannot tell which file
    /// they are looking at. A file the transcript named but recorded no hunks for (a binary,
    /// or a change past the five-file cap) arrives as one hunk with empty `lines`: the name
    /// is the whole of what is known.
    ///
    /// `#[serde(default)]` because `Hunk` rides the persisted meta stream.
    #[serde(default)]
    pub file: Option<String>,
}

/// What a relayed message from the person carries besides their words (#s272,
/// [`Block::UserInbox`]). Each field is what the relay wrote, unescaped; an attribute it left out
/// is `None` or empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inbox {
    /// Who sent it, as the relay names them.
    pub from: String,
    /// The message's own id. A session takes the first copy of an id as theirs, and any later
    /// one as text.
    pub id: String,
    /// Where it was written: `dingtalk`, `dashboard` or `card`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// `message`, `relay`, `settled` or `reaction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// When it was sent, as written (ISO 8601).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The issues it is about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<String>,
    /// A relay's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// A relay's task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Why the relay chose that agent when it was inferred (`repo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guess: Option<String>,
    /// What the message replies to or quotes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<InboxQuote>,
    /// The relay's own instructions to the agent (`<do>`): addressed to the agent, not the reader.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
}

/// A notice agent-accounts typed into the session's pane (#s754, [`Block::AccountNotice`]): a
/// move to another Claude account is coming, the session moved, a move was called off, no account
/// has room, or there is room again. Its v1 shape is agentdev-toolbox's
/// `agent-tooling/agent-accounts/docs/notice-format.md`; each field is what the notice wrote,
/// unescaped, and an attribute it left out is `None`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    /// What happened: `moving`, `moved`, `called-off`, `wait` or `resume`. A kind v1 gains later
    /// is drawn from its headline, as any notice is.
    pub kind: String,
    /// The notice's own id. A session takes the first copy of an id as the notice, and any later
    /// one as text.
    pub id: String,
    /// When it was written (ISO 8601 with its offset).
    pub at: String,
    /// The Claude account the session is on as it reads the notice.
    pub on: String,
    /// `moved`: the account it left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `moving` and `called-off`: the account the move goes (or was going) to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// `wait`: when an account has room again, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// What happened, in one sentence shown alone.
    pub headline: String,
    /// Facts the agent needs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Words quoted as they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<NoticeQuote>,
    /// What the agent does now, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<String>,
}

/// What a message another session sent through `agent-monitor relay` (#s819) says of itself
/// besides its sender's name and its words (#s890, [`Block::PeerText`]'s `relay`): the sender's
/// Mac, the agent it is for, the transport that typed it, its id, and where it is kept as a note
/// signed by its sender. Each field is what the envelope wrote, unescaped; an attribute it left
/// out is `None`. The envelope itself is unsigned: the note on `task` is its proof (#s819), which
/// is why the pages name that note on the card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relay {
    /// The sender's Mac, by its tailnet name (`from-box`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_box: Option<String>,
    /// The agent it is meant for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The transport that typed it: `herdr` or `tmux`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// The sender's id for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The task whose note holds the same text, signed by its sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// That note's time, as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How to answer it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    /// The turn as it was typed (the client's paste, fenced as any paste is), by which a queued
    /// copy is popped. `--json` does not state it (#s901): the line is the sender's, its body
    /// in `text` and these other fields beside it.
    #[serde(default)]
    pub typed: String,
}

/// Words a [`Notice`] quotes: `of` is `draft` (what a person had typed, unsent, when the session
/// was stopped) or `answering` (the prompt the session was answering when the move ended its turn).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoticeQuote {
    pub of: String,
    pub text: String,
}

/// The words an [`Inbox`] message replies to or quotes, and whose they were.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InboxQuote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub text: String,
}

/// One render block — the agent-neutral unit of a parsed transcript. A [`Session`](crate::Session)'s
/// `blocks` is an ordered `Vec<Block>` with tool results already joined onto their calls and
/// activity coalesced into thinking turns; each variant carries the content a presenter needs.
/// Classify a block with [`block_kind`] / [`fold_key`] and test collapsibility with [`foldable`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Block {
    /// A human turn (a `user` event whose content is a plain string).
    UserText(String),
    /// A quoted human reply. `text` retains the complete native input for ordinary readers;
    /// `context` is additive presentation data, never a replacement for that source.
    UserReply { text: String, context: ReplyContext },
    /// A message the person sent through a RELAY rather than typed here (#s272): Hong's
    /// DingTalk messages, dashboard replies and card taps, which aries-inbox types into the Aries
    /// session as one signed element. Only a message the adapter VERIFIED becomes this block (its
    /// signature, its place at the start of the turn, its id new to the session); anything else
    /// stays a `UserText`. It is the person's turn like any prompt. `text` is their words alone;
    /// `inbox` is everything else the relay wrote. Its pictures follow it as image `Attachment`s,
    /// as a prompt's pasted images do.
    UserInbox { text: String, inbox: Inbox },
    /// A notice from agent-accounts, the tool that moves agents between Claude accounts (#s754):
    /// Claude Code records each as a prompt the person typed, but it is the tool's, not the
    /// person's. Only a notice the adapter VERIFIED becomes this block (its signature with this
    /// Mac's notice key, its place at the start of the turn, its id new to the session); anything
    /// else stays the text it is. It does NOT open a turn: the work after it reads as part of the
    /// turn before, as after a compaction, and the pages draw it as a divider, its headline shown
    /// and the rest folded under it. `text` is what the turn would otherwise have been, as a
    /// prompt's text is, so `--json` keeps it beside the notice.
    AccountNotice { text: String, notice: Notice },
    /// A message from ANOTHER agent session, delivered into this one (Claude Code's
    /// cross-session messages, #s79). It opens a turn as a prompt does — the agent answers it —
    /// but it is not the human's: it carries who sent it, and every consumer that asks "what did
    /// the person type" (the `u:` search class, "your turns") must leave it out. `text` is the
    /// message alone, Markdown, without the client's wrapper or the instructions it adds for the
    /// model; `from` is the sending session's name as the client recorded it, and `mode` its
    /// permission mode when the record says (`bypass`, …). `addr` is the address it came from
    /// (`uds:/tmp/cc-socks/<pid>.sock`, `bridge:session_…`), which a reply names as its `to`
    /// (#s355): the fold learns the sender's name for that address from here.
    ///
    /// `relay` is set for a message another session sent through `agent-monitor relay` (#s890):
    /// it reached the session as the person's typed turn, an envelope the relay pasted, and is
    /// read as Hong decided on #s819, "the same as x-session messages". `from` is the envelope's
    /// `from-name`, `text` its body, and `relay` the rest of what it says of itself.
    PeerText {
        from: String,
        mode: Option<String>,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        addr: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<Box<Relay>>,
    },
    /// A mid-turn prompt the human submitted while the agent was busy — recorded as
    /// a `queue-operation` `enqueue`, shown as a dim `⧗ queued: …` marker at submit
    /// time. It marks the human's in-flight input and the submit-vs-pickup lag. If the
    /// agent picks it up immediately (no work in between) the marker is suppressed and
    /// only the `❯` turn (from the `queued_command` attachment) renders; if there was
    /// a gap, the marker stays and the turn appears later at pickup. Not a turn itself
    /// (no sidebar/sticky/`user_times` entry).
    QueueEvent { text: String },
    /// Assistant prose (markdown).
    AssistantText(String),
    /// Assistant prose the person CUT OFF while it streamed (#s305): Claude Code 2.1.311 keeps
    /// the partial reply when Esc stops it, flagging the record `isAbortedMidStream`, and the
    /// interrupt marker follows as the next user record. It is prose like `AssistantText` in
    /// every respect — the same kind, search class and `--json` line (the stream is public, and
    /// says nothing new) — and differs only where it is DRAWN: the pages and the TUI end it with
    /// a quiet "cut off" line, so a filtered or jumped-to view, where the marker is not beside
    /// it, still says the reply stopped there. The recorded text is kept as it is. On the pages the
    /// line is a `note` part, which their search reads as it reads every note, so "cut off" finds
    /// the reply there (both pages and the server's matcher alike); the TUI's search counts the
    /// prose alone.
    AssistantCutOff(String),
    /// Assistant prose whose turn phase is known. This stays distinct from `AssistantText` so
    /// older/other agent formats do not invent phase information.
    ///
    /// `inferred` separates the two ways a phase is known, because they do not license the same
    /// presentation. Codex *states* it (`commentary` / `final_answer`), so a frontend may render
    /// the two differently. Claude does not: the phase is derived from `stop_reason`, which is a
    /// conclusive signal about the TURN but was never a statement about how the prose should
    /// look — and Claude Code's own UI marks narration and final answer identically. So an
    /// inferred phase is data for a consumer that wants it, and the renderers deliberately
    /// present it exactly like `AssistantText`. `#[serde(default)]` ⇒ `false`,
    /// which is right for every record written before the field existed: only Codex made them.
    AssistantMessage {
        text: String,
        phase: AssistantPhase,
        #[serde(default)]
        inferred: bool,
    },
    /// A ✻ **work-span** block, coalesced like Claude Code (#57 — the empirically
    /// derived rule in `design/cc-activity-coalescing.md`): ALL consecutive thinking
    /// bursts + activity tool calls between two visible outputs fold into ONE of
    /// these. `text` joins the span's thinking texts (blank-line separated),
    /// `duration_secs` SUMS the bursts' durations (each = its ts − the previous
    /// event's ts; `None` if none derivable), `tools` holds the span's activity tool
    /// calls in order. Collapsed → `Thought for Xs, <activities>`; expanded → the
    /// tools followed by the thinking.
    Thinking {
        text: String,
        duration_secs: Option<u64>,
        tools: Vec<Block>,
    },
    /// A tool invocation: name + a short target (file/command/…), with its result
    /// joined in from the matching `tool_result`'s `toolUseResult` metadata.
    ToolUse {
        name: String,
        target: String,
        /// For Edit/Write/MultiEdit/NotebookEdit: (old, new) pairs to diff
        /// (fallback when `patch` is absent).
        diffs: Vec<(String, String)>,
        /// Tool output to show under the call (Bash stdout/stderr, Read content,
        /// generic result text). Edit/Write boilerplate is stripped → `None`.
        output: Option<String>,
        /// Edit/MultiEdit `structuredPatch` (real file line numbers), if present.
        patch: Option<Vec<Hunk>>,
        /// Read line count (from `toolUseResult.file.numLines`), if present.
        read_lines: Option<usize>,
        /// The **recorded cwd this tool ran under** (#173) — the running-current value the
        /// adapter threaded up to this line, the same base `target` was relativized against.
        /// Purely the reveal ACTION's anchor: a relative `target` joins onto it to reconstruct
        /// the absolute path, so the reveal survives a mid-session `cd` that the session-level
        /// `first_cwd` would misplace. Never rendered — the drawn bytes are `target` alone —
        /// so it stays out of the byte-identical output; empty when the transcript recorded no
        /// cwd (then `target` is already absolute and needs no base).
        cwd: String,
        /// Persisted status/exit/duration facts, when the source records them. Omitted from old
        /// cache records and from formats that carry no trustworthy execution metadata.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution: Option<ToolExecution>,
        /// What this call published, when it published something addressable (see
        /// [`Published`]). `None` for every ordinary tool — which is all of them but one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        published: Option<Box<Published>>,
        /// What this call ASKED, when it put a choice to the reader (see [`Asked`]). `None` for
        /// every tool but `AskUserQuestion` (#255).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asked: Option<Box<Asked>>,
        /// Every local file this call DELIVERED to the reader, in the order it named them
        /// (#275: `SendUserFile { files }`). `target` labels only the first and counts the
        /// rest (`~/…/deck.html +2`), so this is where the rest are: each one a path a page
        /// can stamp, open and reveal like any other. Empty for every other tool.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        delivered: Vec<String>,
        /// The words this call SENT to another agent (#s83: `SendMessage { message }`). The
        /// result is only the client's delivery receipt for the sending agent, so without this
        /// the message itself was nowhere on the card. `None` for every other tool.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sent: Option<String>,
        /// Who that message went TO (#s355): the call's `to` as written, which the fold replaces
        /// with the name a peer message from that address arrived under, so a reply to
        /// `uds:/tmp/cc-socks/<pid>.sock` reads as going to `hd-agentdev`. A `to` that is already
        /// a name stays as it is; an address no peer message named stays the address. `None` for
        /// every other tool.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sent_to: Option<String>,
        /// Where the client saved the WHOLE output of a Bash call whose transcript keeps only its
        /// first part (#s114, #s115: Claude Code's `persistedOutputPath`, Qwenwork's
        /// `persistedOutput.path`), as recorded: absolute. `output` opens with a notice saying so;
        /// this is the path a page offers as a file. `None` for every other call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_output: Option<String>,
        /// The file a Bash command run in the background writes its output into (#s808: Claude
        /// Code's `backgroundOutputPath`, 2.1.334; #s928: the `outputFile` of a Qwenwork-line result
        /// of `kind` "backgrounded", as the Qoder CLI writes), as recorded: absolute, inside the
        /// session's scratch. `output` is the client's sentence naming it; this is the path a page offers
        /// as a file. `None` for a command run in the foreground and for every other call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background_output: Option<String>,
        /// The copy the client saved of the one artifact file an Artifact `read` fetched (#s814:
        /// Claude Code's `file_read.saved_to`, 2.1.333), as recorded: absolute, inside the
        /// session's scratch. `output` is the client's text naming it, which does not carry the
        /// file; this is the path a page offers as a file. `None` for every other call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_copy: Option<String>,
        /// The warning the permission prompt showed on a call the person then refused (#s1397:
        /// Claude Code's `toolDenialNote`), without the client's opening line. The prompt's words,
        /// never the person's: the reason they gave, when they gave one, is `output`. Every card of
        /// such a call draws it under `present::PROMPT_WARNING_LABEL`. Not in `--json`. `None` for
        /// every other call, and for a refusal whose record carries no warning.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_warning: Option<String>,
        /// The sub-agent this call put back to work after it had reported (#s912): Claude Code's
        /// `SendMessage` to a stopped agent, whose result names it (`resumedAgentId`), and an
        /// Antigravity `send_message` that reached a child the conversation launched. The agent
        /// works again until its next report, so the sub-agent index and the live header read it
        /// as running from here ([`Block::resumed_agents`]). Never drawn and not in `--json`: the
        /// card already says the agent was resumed. `None` for every other call, and for Claude's
        /// message to an agent still running, which the client queues and names nothing;
        /// Antigravity's result does not say whether the child was running, so it names the child
        /// either way, and one still running reads as it did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resumes: Option<String>,
        /// The file this call names, absolute, when the SESSION created it whole (#s1138, Hong's
        /// choice on #s1137: "Open files the session created itself"): set on the call that
        /// created it (Claude's `Write`, once its result joined as no error; a file a Codex patch
        /// added, #s1139) and on every later
        /// call naming the same path in the same transcript. A page hands such a file over as it
        /// does one the session sent ([`crate::model::Attachment::given`] is the person's half):
        /// its first content is already in the transcript whole. The adapter says which calls
        /// name a file and which create one ([`crate::engine::replay::Shaping::file_call`]).
        /// Never drawn and not in `--json`. `None` for every other call, and for one naming a file
        /// the session only edited, or created only after this call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_file: Option<String>,
    },
    /// A tool result with no matching tool_use (rare).
    ToolResult(String),
    /// A note a sub-agent's own background task sent it (#s918, #s920): a command's end, a
    /// Monitor event with its text, a check-in. A result line in every other respect (the same
    /// kind, search class and `--json` line), it JOINS the run of calls it arrived in
    /// ([`joins_span`]) and draws as a row of that run, where it came: most arrive mid-turn,
    /// right after a call's result, and as their own line they cut a sub-agent's runs apart
    /// (measured on one page, 66 notices cut 11 runs into 36), while held to the run's end they
    /// moved a median of 66 s and up to hours. With no run open it is its own line. Only a notice
    /// picked up MID-turn is one: one picked up between turns is a plain [`Block::ToolResult`],
    /// which closes a run a turn that ended in thought left open (#s920 review).
    TaskNotice(String),
    /// The end of a command the agent ran in the background (#s1221), or whatever else ended the
    /// wait of a Yield call (#s1222): one row where the notice arrived, holding the command's
    /// output when the client recorded it. Mid-turn it is a row of the run it arrived in, as a
    /// [`Block::TaskNotice`] is; between turns it is a line of its own ([`TaskDelivery::mid_turn`]).
    /// A result in every other respect (the same kind and search class).
    TaskDelivery(Box<TaskDelivery>),
    /// A reply the safety classifier STOPPED (#s378, Hong's choice on #s371): Claude Code keeps the
    /// stopped reply (in every case measured, its thinking alone; the withheld text never reaches
    /// the transcript), records the classifier's `stop_details.category` on it, and writes a note
    /// to the model right after, naming the reply. That note used to draw as a plain result line,
    /// worded for the model, and nothing said the reply had been stopped. This block takes the
    /// note's place: one quiet line naming the classifier and the category
    /// ([`safety_stop_line`]), the note folded under it. It is a result in every other respect —
    /// the same kind, search class and `--json` line the note had (the stream is public, and the
    /// mark is drawn, not stated).
    SafetyStop {
        category: Option<String>,
        note: String,
    },
    /// A reply Claude Code WITHDREW for a broken tool call (#s500): when a response's tool call
    /// cannot be used and the client retries, it takes every record of that response out of its
    /// own conversation (and drops them on a resume) and writes the model a note naming them,
    /// after which the agent goes on in the same turn. The withdrawn reply used to draw as the
    /// agent's own, the note as a result line worded for the model. This block takes the note's
    /// place: one quiet line ([`WITHDRAWN_LINE`]) with the withdrawn reply (thinking and prose,
    /// as it was, never a tool call) and then the note folded under it; the reply no longer
    /// draws where it was. Like [`Block::SafetyStop`] it is a result in every other respect: the
    /// same kind, search class and `--json` line the note had, and the stream states the reply
    /// where it stood, just before that line (the stream is public, and the mark is drawn, not
    /// stated; the reply is billed and counted as it was; only where it is drawn moves).
    Withdrawn { note: String, reply: Vec<Block> },
    /// A file, plan, or image the transcript embedded or referenced. Surfaced (the
    /// viewer used to drop these) so the reader can **download** embedded content or
    /// **reveal** a path-only reference in the file manager. See `Attachment`.
    Attachment(Attachment),
    /// An `Agent`/`Task` spawn of a sub-agent. Collapsed it reads like an ordinary
    /// `⏺ Agent(type: description)` tool line (in the agent hue); expanded it adds the
    /// prompt, the result, and one selectable row per spawned agent id — activating a
    /// row descends into that agent's transcript (`blocks`). See `SubAgent`.
    SubAgent(SubAgent),
    /// A sub-agent **completion** event — the later `<task-notification>` for a spawned
    /// agent, rendered as its OWN message at the point the notification arrived (the
    /// spawn `SubAgent` block stays "launched" up where it was created). Reads
    /// `⏺ Agent(type: description) done · <result>` in the agent hue. See the two-event
    /// rendering in `render.rs`.
    AgentDone {
        /// The completing agent's id (matches its spawn `SubAgent.agent_id`).
        agent_id: String,
        /// The agent kind, copied from the matching spawn (may be empty if unmatched).
        agent_type: String,
        /// The agent's description, from the notification `<summary>` (`Agent "…" …`).
        description: String,
        /// The terminal state from the notification `<status>`.
        status: AgentStatus,
        /// The agent's returned text, from the notification `<result>` (if any).
        result: Option<String>,
    },
    /// A slash command (e.g. `/compact`) and its local stdout. Rendered like
    /// Claude Code's `❯ /command` header + dim `⎿ output` lines, folded by
    /// default. Parsed from the `<command-name>`/`<command-args>`/
    /// `<local-command-stdout>` wrappers Claude Code injects as user messages.
    Command {
        /// The command, e.g. `/compact`.
        name: String,
        /// Command arguments (may be empty).
        args: String,
        /// `local-command-stdout` chunks shown beneath the header (may be empty).
        output: Vec<String>,
    },
    /// A **context compaction** — the point where the agent dropped the conversation so far
    /// and continued from a summary. Rendered as a dim, foldable *divider* (an epoch
    /// boundary), collapsed to `context compacted (auto · 996k → 18k)` and expanding to
    /// the summary prose. Not a turn: it gets no `user_times`/sidebar-turn entry (see the
    /// `UserText | Command` predicates), only an epoch tick in the turn list.
    ///
    /// Built from the boundary plus any facts its agent persists separately: Claude pairs a
    /// metadata record with the summary message that follows it (`Message::CompactBoundary`
    /// then `Message::CompactSummary`), while Codex follows the boundary with a usage snapshot
    /// (`Message::CompactUsage`) that fills the before/after sizes. The fold tolerates missing
    /// halves: a lone boundary renders with the facts it has, and a lone summary stays an
    /// ordinary system note.
    Compaction {
        /// Whether the agent compacted on its own (the context filled) or the human asked.
        trigger: CompactTrigger,
        /// Context size immediately BEFORE the compaction, in tokens. The honest gauge of
        /// how large the conversation had grown — transcript bytes understate it.
        pre_tokens: u64,
        /// Context size immediately after, in tokens. `pre_tokens - post_tokens` is what
        /// this compaction dropped; the session total is the sum over compactions (see
        /// `Metrics::extra`'s `compact_dropped`), which reproduces the transcript's own
        /// `cumulativeDroppedTokens` — a field only 54 of those 65 records carry, which is
        /// why it is summed here rather than read.
        post_tokens: u64,
        /// The continuation summary the agent wrote back into the transcript. Empty when
        /// the transcript carried a boundary with no summary after it.
        summary: String,
        /// Why the client compacted when it was not the context filling (#s828): read from the
        /// notice it writes a few records after the boundary, which names the cause by a tag.
        /// The boundary's own trigger says `auto` either way. `None` for every compaction no
        /// such notice follows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cause: Option<CompactCause>,
        /// What the agent was also given beside the summary (#s1469): how many earlier messages,
        /// replies and tool calls. `None` where the summary's record lists none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kept: Option<KeptMessages>,
    },
}

/// How much of the earlier conversation a compaction gave the agent beside its summary (#s1469,
/// Claude Code 2.1.358). Counts alone: each already stands where it was said or run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptMessages {
    /// Messages to the agent: the person's own, and what was pasted or relayed to it.
    pub messages: u32,
    /// The agent's replies.
    pub replies: u32,
    /// Tool calls.
    pub calls: u32,
}

impl KeptMessages {
    /// The line that says it (#s1469): `Kept beside the summary: 5 messages, 2 replies, 5 tool
    /// calls`, a count of 0 left out; `None` when all are 0. It ends an opened compaction divider,
    /// or a summary that found none, so the TUI, `--dump` and both pages say the same thing.
    pub fn line(self) -> Option<String> {
        let count = |n: u32, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {many}")),
        };
        let parts: Vec<String> = [
            count(self.messages, "message", "messages"),
            count(self.replies, "reply", "replies"),
            count(self.calls, "tool call", "tool calls"),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| format!("Kept beside the summary: {}", parts.join(", ")))
    }
}

/// Why the client compacted on its own other than for a full context (#s828), from the tag of
/// the notice that follows the boundary (Claude Code 2.1.335). Each is worded from the TAG, never
/// from the notice's sentence: one tag carries more than one sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactCause {
    /// `compacted_while_away`: the session was compacted while the person was away.
    WhileAway,
    /// `compacted_after_cache_expiry`: the prompt cache had expired.
    CacheExpired,
}

impl CompactCause {
    /// The cause a notice's `tag` names, or `None` for any other tag.
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "compacted_while_away" => Some(Self::WhileAway),
            "compacted_after_cache_expiry" => Some(Self::CacheExpired),
            _ => None,
        }
    }

    /// The words the divider adds after its trigger: `context compacted · auto · while away`.
    pub fn phrase(self) -> &'static str {
        match self {
            Self::WhileAway => "while away",
            Self::CacheExpired => "after the prompt cache expired",
        }
    }

    /// A stable word for a page's structured field (`away`, `cache`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WhileAway => "away",
            Self::CacheExpired => "cache",
        }
    }
}

/// What caused a [`Block::Compaction`] — the agent running out of context, or the human
/// asking for it (`/compact`). Closed like [`AttachmentKind`]: an unrecognised trigger
/// string is not a new variant, it is `Auto` (the conservative reading — a compaction the
/// human didn't ask for).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompactTrigger {
    /// The context filled and the agent compacted itself.
    Auto,
    /// The human ran `/compact`.
    Manual,
}

impl CompactTrigger {
    /// Parse the transcript's trigger string; anything unrecognised (or absent) reads as
    /// [`Auto`](Self::Auto).
    pub fn parse(s: &str) -> Self {
        match s {
            "manual" => Self::Manual,
            _ => Self::Auto,
        }
    }

    /// The lowercase label shown in the divider (`auto`/`manual`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }
}

impl std::fmt::Display for CompactTrigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A file / plan / image the transcript carried. The viewer surfaces it so the reader
/// can act on it: a [`AttachmentContent::Deferred`] locator ⇒ the bytes are embedded in the
/// transcript and **downloadable** (loaded on demand via the facade's `Transcript::load_attachment`);
/// [`AttachmentContent::None`] ⇒ only a path is known, so the action is **reveal in the file
/// manager** (`path`). `--dump`/`--dump-html` only ever show the name.
/// What an [`Attachment`] is — the closed set that drives its header label and how it's
/// surfaced. `File` is an embedded file body; `Plan` a plan-mode document; `Edited` / `Ref`
/// mark a file the turn edited or merely referenced; `Image` an embedded image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttachmentKind {
    File,
    Plan,
    Edited,
    Ref,
    Image,
}
impl AttachmentKind {
    /// The lowercase label shown in the block header (`file`/`plan`/`edited`/`ref`/`image`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Plan => "plan",
            Self::Edited => "edited",
            Self::Ref => "ref",
            Self::Image => "image",
        }
    }
}
impl std::fmt::Display for AttachmentKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    /// What kind of attachment this is (drives the header label); see [`AttachmentKind`].
    pub kind: AttachmentKind,
    /// Display name — a repo-relative path when available, else the file's basename.
    pub name: String,
    /// Absolute on-disk path, when known — the reveal-in-file-manager target and the
    /// default filename for a download.
    pub path: Option<String>,
    /// A **locator** for the content — never the bytes. See [`AttachmentContent`].
    pub content: AttachmentContent,
    /// How many lines the transcript recorded for this file, when it said (#261). Claude Code's
    /// own TUI prints it — "Read …/btfg1gosc.output (9 lines)" — and the record carries it as
    /// `content.file.numLines`; we used to drop it on the floor, so no frontend could show a
    /// size for a file a compaction had put back into context.
    ///
    /// `#[serde(default)]` because this type rides the PERSISTED meta stream: a cache written
    /// before the field existed must still load. A change to what a block OUTPUTS also needs
    /// `FOLD_VERSION` bumped, or a cached session is resumed from records that predate it.
    #[serde(default)]
    pub lines: Option<u32>,
    /// The person gave this file with their prompt (#s836), as the fold found it: a `file`
    /// attachment that comes right after the person's prompt, with nothing between but that
    /// prompt's other attachments, and that the prompt names ([`Message::Mentions`], which an
    /// adapter emits only for a record the person wrote, #s838). Claude Code writes the same
    /// `file` record for a file it puts back into context after a compaction (measured, 2.1.336:
    /// the same keys), so the record alone cannot say whose it is.
    ///
    /// It is what lets an adapter hand the file over ([`TranscriptAdapter::hands_over`]), which
    /// serves it past the render allowlist, so it defaults to false: a cache written before the
    /// field loads with nothing handed.
    ///
    /// [`TranscriptAdapter::hands_over`]: crate::adapter::TranscriptAdapter::hands_over
    /// [`Message::Mentions`]: crate::engine::message::Message::Mentions
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub given: bool,
}

impl Attachment {
    /// Whether a name the person wrote after an `@` names this file (#s836): its path as the
    /// client displays it (relative to the session's folder), its absolute path, or a `~/` path
    /// that lands on that absolute path under a home folder (`/Users/<name>`, `/home/<name>`,
    /// `/root`).
    pub fn named_by(&self, token: &str) -> bool {
        if token == self.name {
            return true;
        }
        let Some(path) = self.path.as_deref() else {
            return false;
        };
        if token == path {
            return true;
        }
        let Some(rest) = token.strip_prefix("~/").filter(|r| !r.is_empty()) else {
            return false;
        };
        let Some(home) = path.strip_suffix(rest).and_then(|h| h.strip_suffix('/')) else {
            return false;
        };
        home == "/root"
            || ["/Users/", "/home/"].iter().any(|top| {
                home.strip_prefix(top)
                    .is_some_and(|user| !user.is_empty() && !user.contains('/'))
            })
    }
}

/// A **locator** for an attachment's content — never the bytes. A resident
/// [`Session`](crate::Session) holds only this per attachment, so a transcript full of
/// embedded files/images never balloons into memory. Content is loaded on demand — one
/// attachment at a time — via the facade's `Transcript::load_attachment` and dropped after use.
///
/// "Downloadable" (the old `content.is_some()`) is `matches!(content, AttachmentContent::Deferred { .. })`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AttachmentContent {
    /// Path-only: no embedded content (reveal `path` in the file manager).
    None,
    /// Content is embedded in the transcript on the line at this byte offset; load on demand.
    /// `index` disambiguates several content-bearing attachments on ONE line (e.g. two images
    /// pasted into one user message) — the 0-based ordinal among that line's loadable
    /// attachments, in document order. Almost always `0` (one per line).
    ///
    /// `span` (#193) is the OPTIONAL acceleration an elided value carries: the scanner
    /// recorded exactly where the dropped bytes live, so the loader can seek instead of
    /// re-walking the line. `(at, index)` remain the authority — every attachment has them,
    /// only elided values have a span, and a span that fails its load-time validation falls
    /// back to the `(at, index)` walk. Skipped when `None` so an un-elided fold serializes
    /// byte-identically to the pre-#193 shape.
    Deferred {
        at: ByteOffset,
        index: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        span: Option<SpanHint>,
    },
}

/// The locator hint for an elided attachment body (#193): the marker's absolute span, the
/// kept frame (both needed to reconstruct the value: `prefix + dropped + postfix`), and
/// what the walk would otherwise re-derive from sibling fields (`mime` — Claude keeps it
/// beside the value, not inside it). Parsed by decode from the in-band marker; validated
/// at load time — a marker is untrusted input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpanHint {
    /// Absolute file offset of the first dropped byte.
    pub off: u64,
    /// Dropped byte count.
    pub len: u64,
    /// The value's kept head (as decode received it).
    pub prefix: String,
    /// The value's kept tail.
    pub postfix: String,
    /// The MIME type decode derived from context, where the value alone doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

/// Attachment content actually loaded into memory (transiently) by
/// the facade's `Transcript::load_attachment`. One of these is resident at a time — built,
/// embedded/written by the caller, then dropped. Never stored on a [`Block`].
#[derive(Debug, Clone, PartialEq)]
pub enum LoadedAttachment {
    /// UTF-8 text (a `file` body or a plan) — written verbatim on download.
    Text(String),
    /// Base64 bytes + MIME type (an image) — decoded on download, or inlined as a
    /// `data:<mime>;base64,<b64>` URI in the HTML export.
    Base64 { mime: String, b64: String },
}

/// A spawned sub-agent (`Agent`/`Task` tool). The spawn's `input` gives
/// `agent_type`/`description`/`prompt`; its `tool_result`'s `toolUseResult` gives
/// `agent_id`/`status`/`result`/`output_file`; a later `<task-notification>` keyed by
/// `tool_use_id` (or `agent_id`) supplies the terminal status. `blocks` is the child
/// transcript (`subagents/agent-<id>.jsonl`), parsed by the same `parse_main` and
/// filled in by the path-aware wrapper; nested `SubAgent`s inside it are grandchildren.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubAgent {
    /// The child's agent id (== the completion notification's `task-id`; file stem).
    pub agent_id: String,
    /// The spawn `Agent` tool_use id — the primary join key to the completion event.
    pub tool_use_id: String,
    pub agent_type: String,
    /// The workflow PHASE this member ran under, when its run recorded one (#241) — the
    /// `phase()` group from the script, e.g. "Find" or "Verify". `None` for every ordinary
    /// spawn and for the older workflow runs whose journal names no phase (59 of 68 measured),
    /// so a presenter groups by it only where the run actually said so.
    #[serde(default)]
    pub phase: Option<String>,
    pub description: String,
    /// The spawn prompt (the child's first user message, byte-equal).
    pub prompt: String,
    pub status: AgentStatus,
    /// The agent's returned text — inline for a sync spawn, from the completion
    /// notification's `<result>` / `output_file` / the child's final message otherwise.
    pub result: Option<String>,
    /// For an async spawn, the `tasks/agent-<id>.output` path (result lands here).
    pub output_file: Option<String>,
    /// The child transcript, parsed via `parse_main`. Empty until the path-aware
    /// wrapper resolves `subagents/agent-<id>.jsonl` (absent for a copied `.jsonl`).
    pub blocks: Vec<Block>,
    /// This agent's own cost plus all descendants', rolled up (US dollars); see [`UsdCost`].
    /// `None` if unknown.
    pub subtree_cost: Option<UsdCost>,
}

/// A sub-agent's lifecycle state. Launched states come from the spawn's
/// `toolUseResult.status`; terminal states from its completion `<task-notification>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentStatus {
    /// Spawned synchronously and still shown running (no result yet seen).
    Running,
    /// Spawned in the background (`toolUseResult.status == "async_launched"`).
    AsyncLaunched,
    Completed,
    Failed,
    Killed,
    Stopped,
    /// The agent reported, but stopped with background work of its own still running, and waits
    /// on it until its next report (#s917, Hong's choice on #s919). Claude Code words such a
    /// report "Agent "…" is waiting on its own background work", under the status `completed`
    /// it gives a finished one: of 3,909 measured on denali, 3,712 were followed by another
    /// report, and of 1,805 saying finished, 2. Idle meanwhile, so it is no active agent: it
    /// counts as [terminal](Self::is_terminal) until a resume opens it again, and its next
    /// report says whether it finished.
    Waiting,
    /// A completion event fired, but its status word is not one we recognize (#26 class):
    /// the agent has terminated, yet the outcome is genuinely unknown. Kept distinct so an
    /// unrecognized word is never coerced to the false-positive `Completed` — the same
    /// mistake #26 fixed for `is_error`.
    Unknown,
}

impl AgentStatus {
    /// A terminal state — no more activity expected (drives "running" animation off).
    /// [`Unknown`](Self::Unknown) is terminal: a completion event fired, so the agent is done.
    /// So is [`Waiting`](Self::Waiting) until its next report (#s917): an idle wait is no active
    /// agent.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed
                | Self::Failed
                | Self::Killed
                | Self::Stopped
                | Self::Waiting
                | Self::Unknown
        )
    }
    /// Past-tense verb for the completion event line (`Agent "…" completed`).
    pub fn done_verb(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Killed => "killed",
            Self::Stopped => "stopped",
            Self::Waiting => "waiting",
            // A completion with an unrecognized status word: honest neutral verb, never the
            // false "completed" (#26 class). Same word as the non-terminal fallback below.
            Self::Unknown => "finished",
            // Non-terminal states never reach a completion event; treat as "finished".
            Self::Running | Self::AsyncLaunched => "finished",
        }
    }
}

/// The single lookup-owner of a spawned sub-agent's intrinsic attributes + the pointers needed
/// to locate its lifecycle events (in the parent's `blocks`) and its on-disk artifacts.
/// Replaces the derived `SessionIndex.agents` copy. The blocks remain the source for what they
/// render; this is the navigation/lookup index. Keyed by [`AgentId`] in a
/// [`Session`](crate::Session)'s `sub_agents` map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubAgentMeta {
    /// The sub-agent's **type label from the spawn** (`SubAgent::agent_type`) — a free-form,
    /// open-set string (e.g. `general-purpose`, `code-reviewer`), **not** the [`Agent`](crate::Agent)
    /// that produced the transcript. May be empty.
    pub agent_type: String,
    /// Terminal-or-running truth — the liveness signal; see [`AgentStatus`]. Mirrors the spawn
    /// `SubAgent::status`.
    pub status: AgentStatus,
    /// Rolled-up **cost in US dollars** of this sub-agent *and* its descendants, from the spawn
    /// `SubAgent::subtree_cost`. `None` when the child transcript wasn't loaded or cost couldn't
    /// be derived.
    pub subtree_cost: Option<UsdCost>,
    // ── locate the agent's generated artifacts ──
    /// The child transcript file (`subagents/agent-<id>.jsonl`), resolved by the path-aware
    /// parse. `None` on a flat/unresolved parse or when the file is absent.
    pub transcript: Option<PathBuf>,
    /// The async result sidecar (`tasks/agent-<id>.output`) for a background spawn, from the
    /// spawn `SubAgent::output_file`. `None` for a synchronous spawn.
    pub output_file: Option<String>,
    // ── pointers to the two events in the parent's blocks vector ──
    /// Index into the parent [`Session`](crate::Session)'s `blocks` of this agent's spawn
    /// [`Block::SubAgent`] — the jump target; see [`BlockIndex`].
    pub spawn_at: BlockIndex,
    /// Index into the parent's `blocks` of the matching completion [`Block::AgentDone`], if it
    /// arrived; `None` while the agent is still running / its completion never came.
    pub done_at: Option<BlockIndex>,
}

/// The fold-policy category for a block. One key per block; `--fold`/`--unfold`
/// and the default fold policy are keyed on these (see `view`).
/// The one presentation classification (M13) both the TUI fold policy and the HTML
/// `data-kind` derive from. The **fine** set: it splits a `Thinking` block into bare
/// `think` vs. a grouped-activity `act`, and keeps `ToolResult` distinct from a generic
/// tool. Two projections tame it: [`BlockKind::fold_key`] (the coarser TUI / type-filter
/// view) and [`BlockKind::html`] (the finer CSS `data-kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    User,
    Peer,
    Queue,
    Assistant,
    Think,
    Act,
    ToolResult,
    Attachment,
    Agent,
    Command,
    Bash,
    Edit,
    Write,
    Read,
    Skill,
    Tool,
    Compaction,
    /// A notice from agent-accounts (#s754): the tool's, never the person's.
    Notice,
}

/// The mark on a Bash call that ran outside the agent's sandbox in a transcript that ran with it
/// on (`ToolExecution::outside_sandbox`, #s381), on every surface that draws one.
pub const OUTSIDE_SANDBOX: &str = "outside the sandbox";

/// The line that marks a reply the safety classifier stopped (`Block::SafetyStop`, #s378), on
/// every surface that draws one: the classifier, then the category the client recorded, when it
/// recorded one.
pub fn safety_stop_line(category: Option<&str>) -> String {
    match category.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => format!("Stopped by the safety classifier · {c}"),
        None => "Stopped by the safety classifier".to_string(),
    }
}

/// The line that marks a reply the client withdrew for a broken tool call and asked the model to
/// retry (`Block::Withdrawn`, #s500), on every surface that draws one.
pub const WITHDRAWN_LINE: &str = "Retried: the reply gave no usable tool call";

/// The line that ends a reply the person cut off mid-stream (`Block::AssistantCutOff`, #s305),
/// on every surface that draws one.
pub const CUT_OFF_NOTE: &str = "Cut off: interrupted mid-reply";

/// The row of a [`Block::TaskDelivery`]: what a notice told the agent of a background command's
/// end, and the output the client recorded beside it (#s1221, Claude Code 2.1.356's
/// `taskDelivery`). A notice with no such record, or with one the adapter does not know, is its
/// `line` alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskDelivery {
    /// The notice's own line, and a Monitor's event under it: the row's head when there is no
    /// `description`.
    pub line: String,
    /// The command's description, on one line. `None` where the notice is not worded as a
    /// command's end is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How it ended, its exit code and how long it ran: Failed for any code but 0, unless the
    /// client calls that exit no failure (#s1248), whose phrase then opens the `output`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ToolExecution>,
    /// What it printed, without its terminal styling, under the client's phrase for its exit where
    /// there is one. `None` when there is neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// The client kept only the end of a long output; its own line saying so is not in `output`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// The file holding the whole of a cut output. A path is offered, never drawn as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_output: Option<String>,
    /// It arrived while the agent worked, so it is a row of the run of calls it arrived in.
    pub mid_turn: bool,
    /// The line `--json` states for it, the one it stated before this row existed. `None` for a
    /// notice a main session picked up mid-turn, which had none: the stream is public, so such a
    /// row adds no line to it ([`Block::is_unstated_row`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated: Option<String>,
}

impl TaskDelivery {
    /// What the row's head calls it, before the command's description.
    pub const NAME: &'static str = "Background command";
    /// What the row says of an output whose start the client left out.
    pub const CUT: &'static str = "The start of the output was left out";

    /// Whether anything is folded under the head. A command that printed nothing has nothing
    /// there; a notice drawn as its own line keeps that line whole under it, as
    /// [`Block::TaskNotice`] does.
    pub fn opens(&self) -> bool {
        self.description.is_none() || self.output.is_some() || self.cut
    }
}

/// Classify a block. (An `Agent`/`Task` `ToolUse` never reaches here — the tokenizer turns
/// it into a `SubAgent` — so it maps to the generic `Tool`, harmlessly.)
pub fn block_kind(b: &Block) -> BlockKind {
    use BlockKind::*;
    match b {
        Block::UserText(_) | Block::UserReply { .. } | Block::UserInbox { .. } => User,
        Block::PeerText { .. } => Peer,
        Block::QueueEvent { .. } => Queue,
        Block::AssistantText(_) | Block::AssistantCutOff(_) | Block::AssistantMessage { .. } => {
            Assistant
        }
        // A run is the calls it made: a task notice in one (#s920) makes no thinking a run, as
        // the block stream, which writes the run with its calls alone, also says.
        Block::Thinking { tools, .. } => {
            if run_calls(tools) == 0 {
                Think
            } else {
                Act
            }
        }
        Block::ToolResult(_)
        | Block::TaskNotice(_)
        | Block::TaskDelivery(_)
        | Block::SafetyStop { .. }
        | Block::Withdrawn { .. } => ToolResult,
        Block::Attachment(_) => Attachment,
        Block::SubAgent(_) | Block::AgentDone { .. } => Agent,
        Block::Command { .. } => Command,
        Block::Compaction { .. } => Compaction,
        Block::AccountNotice { .. } => Notice,
        Block::ToolUse { name, .. } => match name.as_str() {
            "Bash" => Bash,
            "Edit" | "MultiEdit" => Edit,
            "Write" | "NotebookEdit" => Write,
            "Read" | "Grep" | "Glob" | "LS" | "NotebookRead" => Read,
            "Skill" => Skill,
            _ => Tool,
        },
    }
}

impl BlockKind {
    /// The TUI fold-policy / HTML type-filter key — coarser: `thinking` for both think/act,
    /// `tool_result` kept distinct.
    pub fn fold_key(self) -> &'static str {
        use BlockKind::*;
        match self {
            User => "user",
            Peer => "peer",
            Queue => "queue",
            Assistant => "assistant",
            Think | Act => "thinking",
            ToolResult => "tool_result",
            Attachment => "attachment",
            Agent => "agent",
            Command => "command",
            Bash => "bash",
            Edit => "edit",
            Write => "write",
            Read => "read",
            Skill => "skill",
            Tool => "tool",
            Compaction => "compaction",
            Notice => "notice",
        }
    }

    /// The HTML `data-kind` — finer: `think`/`act` split, `tool` for a bare result.
    pub fn html(self) -> &'static str {
        use BlockKind::*;
        match self {
            User => "user",
            Peer => "peer",
            Queue => "queue",
            Assistant => "assistant",
            Think => "think",
            Act => "act",
            ToolResult => "tool",
            Attachment => "attachment",
            Agent => "agent",
            Command => "command",
            Bash => "bash",
            Edit => "edit",
            Write => "write",
            Read => "read",
            Skill => "skill",
            Tool => "tool",
            Compaction => "compaction",
            Notice => "notice",
        }
    }
}

pub fn fold_key(b: &Block) -> &'static str {
    // A call that recorded a DIFF folds as an edit — open by default, the change in view — as
    // Claude Code draws it: a shell command that changed files (#s20) and a Write over an existing
    // file (#s21; its `structuredPatch` is the diff, #92). Its kind stays Bash or Write for the
    // icon, the search letter and the filters. A fresh-file Write keeps folding as a write: the
    // TUI's fold of it IS the preview Claude Code shows.
    if matches!(b, Block::ToolUse { patch: Some(h), .. } if !h.is_empty())
        && matches!(block_kind(b), BlockKind::Bash | BlockKind::Write)
    {
        return "edit";
    }
    block_kind(b).fold_key()
}

impl Block {
    /// Does this block OPEN a turn — a human prompt, a slash command, or another session's
    /// message (#s79)? The one definition every turn boundary, turn count, sticky strip and turn
    /// list reads, so a new turn-opening block is added here and nowhere else.
    pub fn opens_turn(&self) -> bool {
        matches!(
            self,
            Block::UserText(_)
                | Block::UserReply { .. }
                | Block::UserInbox { .. }
                | Block::Command { .. }
                | Block::PeerText { .. }
        )
    }

    /// Is this a row about a background task, which a run of calls can hold and which is no call
    /// (#s920, #s1221)? Every reader that counts a run's calls, or splits them from its rows,
    /// asks this.
    pub fn is_task_row(&self) -> bool {
        matches!(self, Block::TaskNotice(_) | Block::TaskDelivery(_))
    }

    /// Is this a row the public stream says nothing of ([`TaskDelivery::stated`])? Before #s1221
    /// there was no block here, so three things look back past one: a compaction's cause, a prompt's
    /// files and a withdrawn reply. A compaction's summary looks back past one too, and past
    /// attachments (#s1469). A command's output still joins only the block right before it: in 76
    /// such pairs measured, none had a notice between.
    pub fn is_unstated_row(&self) -> bool {
        matches!(self, Block::TaskDelivery(d) if d.stated.is_none())
    }

    /// The sub-agents this block put back to work after they reported (#s912): a call's
    /// [`resumes`](Block::ToolUse), and those of the calls an activity run holds. The one
    /// definition the sub-agent index, the live header and the meta stream read, so an agent
    /// resumed reads as running until its next [`Block::AgentDone`]. Empty for almost every block.
    pub fn resumed_agents(&self) -> Vec<&str> {
        match self {
            Block::ToolUse {
                resumes: Some(id), ..
            } if !id.is_empty() => vec![id.as_str()],
            Block::Thinking { tools, .. } => tools.iter().flat_map(Block::resumed_agents).collect(),
            _ => Vec::new(),
        }
    }
}

/// Whether a block can be collapsed/expanded (has foldable body content). The single
/// source of truth for both presenters — the TUI (`render::foldable`) and the HTML export
/// (`html_export::is_fold`) delegate here so they can never disagree. Prose turns
/// (`UserText`/assistant prose), the `⧗ queued` marker, and attachments are not foldable;
/// tools, results, thinking, commands, compaction dividers, and sub-agent spawn/completion
/// blocks are.
pub fn foldable(b: &Block) -> bool {
    if let Block::TaskDelivery(d) = b {
        return d.opens();
    }
    matches!(
        b,
        Block::ToolUse { .. }
            | Block::ToolResult(_)
            | Block::TaskNotice(_)
            | Block::SafetyStop { .. }
            | Block::Withdrawn { .. }
            | Block::Thinking { .. }
            | Block::Command { .. }
            | Block::SubAgent(_)
            | Block::AgentDone { .. }
            | Block::Compaction { .. }
            | Block::AccountNotice { .. }
    )
}

/// Append a loaded skill's instruction body to its `Skill` tool_use block at `idx`,
/// so the whole skill load reads as one collapsible unit (named by the skill) instead
/// of a loose result block beside the call. Returns `false` when there's no recent
/// `Skill` block to attach to — the caller then falls back to a standalone result.
#[doc(hidden)]
pub fn attach_skill_body(out: &mut [Block], idx: Option<usize>, body: &str) -> bool {
    let Some(i) = idx else { return false };
    if let Some(Block::ToolUse { name, output, .. }) = out.get_mut(i) {
        if name == "Skill" {
            let b = body.trim();
            match output {
                Some(o) => {
                    o.push_str("\n\n");
                    o.push_str(b);
                }
                None => *output = Some(b.to_string()),
            }
            return true;
        }
    }
    false
}

/// Tools that get summarized into a `Thought for …` turn line (transient reads/searches
/// whose results feed the thinking) rather than shown expanded; Edit/Write/other tools
/// produce durable output (diffs, etc.) and stay expanded.
///
/// **Canonical tool vocabulary.** This and [`block_kind`] (and the fold's `"Skill"` check)
/// classify on Claude Code's tool *names* — that's the engine's canonical vocabulary. It's
/// agent-neutral by contract, not by coincidence: each agent's `Shaping::build_tool`
/// normalizes its own tool names onto these (see `codex_model::normalize_tool_name`), so a
/// tool a given agent never emits simply never matches. A new agent maps its tools into this
/// vocabulary in its adapter; the shared classifiers don't grow per-agent arms.
pub(crate) fn is_activity_tool(name: &str) -> bool {
    // MCP calls (`mcp__<server>__<tool>`) coalesce too — observed on CC 2.x
    // (#90): a browser-automation run renders as ONE span line, `Thought for
    // 1m 33s, called claude-in-chrome 4 times, ran 3 shell commands`.
    matches!(
        name,
        "Bash" | "Read" | "NotebookRead" | "Grep" | "Glob" | "LS"
    ) || name.starts_with("mcp__")
}

/// The tools that change a file by name. Since #s23 they JOIN an activity run rather than end
/// it — the owner's rule, as the Claude app draws a run ("Ran 5 commands, created a file
/// +158 −0"): a change made in the middle of a process is part of that process, and the run's
/// line names it and carries its size. A run made of nothing BUT changes is no run at all:
/// those stay as their own cards (see `coalesce_spans`).
pub fn is_edit_tool(name: &str) -> bool {
    matches!(name, "Edit" | "MultiEdit" | "Write" | "NotebookEdit")
}

/// The calls a run holds: its rows less the task notices that joined it (#s920), which are no
/// call. Every count of a session's or a sub-agent's tool calls reads a run through this.
pub fn run_calls(tools: &[Block]) -> usize {
    tools.iter().filter(|t| !t.is_task_row()).count()
}

/// Whether [`coalesce_spans`] takes `b` into an open run, or holds it for one: thinking, an
/// activity call or a change, an attachment, and a background task's row that came mid-turn
/// (#s920, #s1221). Any other block ends the run. One definition, so a reader of shaped blocks (#s500,
/// `block_json::write_blocks`) finds the run `coalesce_spans` made. Hidden, as the seam's other
/// plumbing is: core's block stream reads it, and no adapter needs it.
#[doc(hidden)]
pub fn joins_span(b: &Block) -> bool {
    match b {
        Block::Thinking { .. } | Block::Attachment(_) | Block::TaskNotice(_) => true,
        Block::TaskDelivery(d) => d.mid_turn,
        Block::ToolUse { name, .. } => is_activity_tool(name) || is_edit_tool(name),
        _ => false,
    }
}

/// Coalesce each **span** of consecutive thinking + activity tool calls (and, since #s23, the
/// calls that change files) into one `Thinking` block — Claude Code's between-outputs rule (#57;
/// the full empirical derivation is `design/cc-activity-coalescing.md`). Any other block ends
/// the span: assistant text, user turns/commands, the other expanded tools (WebFetch/spawns/…),
/// and the task-bookkeeping tools (TaskUpdate & co — CC renders them
/// invisibly but they still split the span; we keep their blocks visible). The one
/// exception: `Attachment` blocks are span-transparent — CC doesn't render them and
/// its spans demonstrably carry across one — so they never flush the run.
///
/// They are HELD until the run flushes, and emitted directly after it (#256). They used to go
/// straight to `out`, which the comment here called "in place" — but the run has not been
/// written yet at that moment, so in practice every attachment was emitted AHEAD of the whole
/// span. A screenshot taken twenty calls into a turn came to rest against the user's prompt,
/// which is what #256 reported. Holding them keeps the run un-split (#90) and puts them back
/// on the side of the run they actually happened on.
/// Thinking texts join blank-line separated; durations sum; even a LONE activity
/// tool folds (CC never leaves one expanded). A run of nothing but edits — no thinking, no other
/// call — is not a process and is not folded: each edit stays a card of its own (#s23).
///
/// Merging its own output again with more of the same kind gives what one pass over the whole
/// would have (`a_second_pass_merges_as_one_pass_would`): a merged run takes more thinking and
/// calls as its raw parts did, and what it held still follows it. The block stream relies on it to
/// state a withdrawn reply where it stood (#s500, `block_json::write_blocks`). It holds wherever
/// a thinking carries text or a call, as every adapter's does (Codex's textless thinking always
/// holds calls): a run of thinking with neither draws nothing and its time goes with it, where one
/// pass would give that time to the thinking after it.
pub fn coalesce_spans(blocks: Vec<Block>) -> Vec<Block> {
    fn flush(
        texts: &mut Vec<String>,
        dur: &mut Option<u64>,
        tools: &mut Vec<Block>,
        held: &mut Vec<Block>,
        out: &mut Vec<Block>,
    ) {
        // A task notice among the edits (#s920) is no call: it makes the edits no process, and
        // goes out among them in its place.
        let only_edits = texts.is_empty()
            && dur.is_none()
            && tools.iter().all(|t| match t {
                Block::ToolUse { name, .. } => is_edit_tool(name),
                t => t.is_task_row(),
            });
        if only_edits {
            out.append(tools);
        } else if !texts.is_empty() || !tools.is_empty() {
            out.push(Block::Thinking {
                text: std::mem::take(texts).join("\n\n"),
                duration_secs: dur.take(),
                tools: std::mem::take(tools),
            });
        }
        // Whatever the run produced follows it, in the order it happened.
        out.append(held);
        // A run that drew nothing (thinking with no text and no call) gives its time to nothing.
        // It used to carry over into the next run, across whatever ended this one. No adapter's
        // raw blocks make such a run (Claude's thinking always has text or a placeholder), so no
        // output moved; a second pass relies on it (#s500, `a_second_pass_merges_as_one_pass_would`).
        *dur = None;
    }
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    let (mut texts, mut dur, mut tools) = (Vec::new(), None::<u64>, Vec::new());
    // Attachments seen since the run opened; emitted by `flush`, after the run's own block.
    let mut held: Vec<Block> = Vec::new();
    for b in blocks {
        match b {
            Block::Thinking {
                text,
                duration_secs,
                tools: inner,
            } => {
                // Raw folds emit tool-less thinkings; accept pre-grouped ones anyway.
                tools.extend(inner);
                if !text.trim().is_empty() {
                    texts.push(text);
                }
                if let Some(d) = duration_secs {
                    dur = Some(dur.unwrap_or(0) + d);
                }
            }
            // #s23: a change joins the run it happened in — an Edit or Write, and a shell command
            // whose result carries an edit diff (`bashEditDiff`, #263), which #s20 had lifted out.
            // The run's line names it and carries its +N −N.
            Block::ToolUse { .. } if joins_span(&b) => tools.push(b),
            // #s920, #s1221: a background task's row is a row of the run it arrived in, in its
            // place among the calls; it opens no run, so with none open it is its own line.
            Block::TaskNotice(_) | Block::TaskDelivery(_) if joins_span(&b) => {
                if texts.is_empty() && tools.is_empty() {
                    out.push(b);
                } else {
                    tools.push(b);
                }
            }
            // #256: inside an open run it waits for the run; with no run open there is nothing
            // to wait for, and it emits exactly where it is. That second case is a pasted image
            // in a prompt, and it was always right.
            Block::Attachment(_) if !texts.is_empty() || !tools.is_empty() => held.push(b),
            Block::Attachment(_) => out.push(b),
            other => {
                flush(&mut texts, &mut dur, &mut tools, &mut held, &mut out);
                out.push(other);
            }
        }
    }
    flush(&mut texts, &mut dur, &mut tools, &mut held, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    // its parse entries + decode helpers now live in `claude_model`.

    /// #s500: shaping a stream, then shaping its output again with the rest of the raw stream, is
    /// one pass over the whole, at every split. The block stream relies on it to state a
    /// withdrawn reply (raw blocks) after the run the shaping made before it. And `joins_span`
    /// names exactly what the pass takes into a run.
    #[test]
    fn a_second_pass_merges_as_one_pass_would() {
        let call = |name: &str| Block::ToolUse {
            name: name.into(),
            target: name.to_lowercase(),
            diffs: Vec::new(),
            output: None,
            patch: None,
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
        let think = |text: &str, secs: Option<u64>| Block::Thinking {
            text: text.into(),
            duration_secs: secs,
            tools: Vec::new(),
        };
        let img = || {
            Block::Attachment(Attachment {
                given: false,
                lines: None,
                kind: AttachmentKind::Image,
                name: "shot.png".into(),
                path: None,
                content: AttachmentContent::None,
            })
        };
        let notice = |t: &str| Block::TaskNotice(t.into());
        let end = |t: &str, mid_turn: bool| {
            Block::TaskDelivery(Box::new(TaskDelivery {
                line: t.into(),
                mid_turn,
                ..TaskDelivery::default()
            }))
        };
        let streams = vec![
            vec![
                Block::UserText("go".into()),
                think("list", Some(1)),
                call("Bash"),
                think("count", Some(2)),
                Block::ToolResult("note".into()),
            ],
            vec![
                Block::UserText("go".into()),
                think("a", None),
                img(),
                call("Read"),
                think("", Some(3)),
                think("b", Some(1)),
                Block::AssistantText("so".into()),
                think("c", None),
            ],
            vec![
                img(),
                call("Edit"),
                img(),
                call("Write"),
                think("then", Some(4)),
                call("WebFetch"),
                call("Edit"),
                Block::ToolResult("x".into()),
                call("Edit"),
            ],
            vec![
                think("", Some(2)),
                Block::UserText("go".into()),
                call("Grep"),
                call("mcp__s__t"),
                think("", None),
                Block::AssistantText("end".into()),
            ],
            // #s920: a sub-agent's task notice, with no run open, in a run, beside a held
            // attachment, and among a run of edits alone.
            vec![
                notice("a"),
                Block::UserText("go".into()),
                notice("b"),
                think("x", Some(1)),
                call("Bash"),
                notice("c"),
                img(),
                call("Read"),
                notice("d"),
                Block::AssistantText("so".into()),
                call("Edit"),
                notice("e"),
                call("Write"),
                Block::ToolResult("end".into()),
                think("y", None),
                notice("f"),
            ],
            // #s1221: a background command's end the same, and one between turns, which closes
            // the run a turn that ended in thought left open.
            vec![
                end("a", true),
                think("x", Some(1)),
                call("Bash"),
                end("b", true),
                img(),
                call("Read"),
                think("y", None),
                end("c", false),
                call("Read"),
                Block::AssistantText("so".into()),
                call("Edit"),
                end("d", true),
                call("Write"),
            ],
        ];
        for stream in &streams {
            let whole = coalesce_spans(stream.clone());
            for at in 0..=stream.len() {
                let mut again = coalesce_spans(stream[..at].to_vec());
                again.extend(stream[at..].iter().cloned());
                assert_eq!(coalesce_spans(again), whole, "split at {at} of {stream:?}");
            }
        }
        for b in streams.iter().flatten() {
            let alone = coalesce_spans(vec![Block::UserText("u".into()), b.clone()]);
            let joined = coalesce_spans(vec![think("t", None), b.clone()]);
            assert_eq!(
                joins_span(b),
                joined.len() == 1 || matches!(b, Block::Attachment(_)),
                "{b:?}: {alone:?} / {joined:?}"
            );
        }
    }

    /// #s1221: a background command's end is a row of the run it came in mid-turn, and is no call
    /// of it; between turns it ends the run before it. It opens where there is something under its
    /// head: a command that printed nothing has nothing there.
    #[test]
    fn a_background_commands_end_is_no_call_and_opens_where_it_printed() {
        let read = Block::ToolUse {
            name: "Read".into(),
            target: "nests.txt".into(),
            diffs: Vec::new(),
            output: None,
            patch: None,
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
        let end = |mid_turn: bool| TaskDelivery {
            line: "Background command \"count\" completed (exit code 0)".into(),
            description: Some("count".into()),
            mid_turn,
            ..TaskDelivery::default()
        };
        let row = |d: TaskDelivery| Block::TaskDelivery(Box::new(d));
        let mid = coalesce_spans(vec![read.clone(), row(end(true)), read.clone()]);
        let [Block::Thinking { tools, .. }] = mid.as_slice() else {
            panic!("one run: {mid:#?}");
        };
        assert_eq!((tools.len(), run_calls(tools)), (3, 2));
        assert_eq!(crate::summary::activities(tools), "read 1 file");
        let own = coalesce_spans(vec![read.clone(), row(end(false)), read]);
        assert!(
            matches!(
                own.as_slice(),
                [
                    Block::Thinking { .. },
                    Block::TaskDelivery(_),
                    Block::Thinking { .. }
                ]
            ),
            "{own:#?}"
        );
        assert!(!row(end(true)).opens_turn());
        assert_eq!(block_kind(&row(end(true))), BlockKind::ToolResult);
        for (why, d, opens) in [
            ("printed nothing", end(true), false),
            (
                "printed",
                TaskDelivery {
                    output: Some("41".into()),
                    ..end(true)
                },
                true,
            ),
            (
                "cut",
                TaskDelivery {
                    cut: true,
                    ..end(true)
                },
                true,
            ),
            (
                "a line of its own",
                TaskDelivery {
                    description: None,
                    ..end(true)
                },
                true,
            ),
        ] {
            assert_eq!(foldable(&row(d)), opens, "{why}");
        }
    }

    /// #s920: a sub-agent's task notice is a row of the run it arrived in, in its place among the
    /// calls, and a line of its own where no run is open; among a run of edits alone it leaves
    /// them cards, in their order. It is no call: the run's count and line are its calls'.
    #[test]
    fn a_task_notice_is_a_row_of_its_run_and_a_line_outside_one() {
        let call = |name: &str| Block::ToolUse {
            name: name.into(),
            target: name.to_lowercase(),
            diffs: Vec::new(),
            output: None,
            patch: None,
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
        let notice = |t: &str| Block::TaskNotice(t.into());
        let img = Block::Attachment(Attachment {
            given: false,
            lines: None,
            kind: AttachmentKind::Image,
            name: "shot.png".into(),
            path: None,
            content: AttachmentContent::None,
        });
        let out = coalesce_spans(vec![
            notice("a"),
            Block::UserText("go".into()),
            notice("b"),
            Block::Thinking {
                text: "x".into(),
                duration_secs: Some(1),
                tools: Vec::new(),
            },
            call("Bash"),
            notice("c"),
            img.clone(),
            call("Read"),
            notice("d"),
            Block::AssistantText("so".into()),
            call("Edit"),
            notice("e"),
            call("Write"),
            Block::AssistantText("end".into()),
        ]);
        let run = vec![call("Bash"), notice("c"), call("Read"), notice("d")];
        assert_eq!(
            out,
            vec![
                notice("a"),
                Block::UserText("go".into()),
                notice("b"),
                Block::Thinking {
                    text: "x".into(),
                    duration_secs: Some(1),
                    tools: run.clone(),
                },
                img,
                Block::AssistantText("so".into()),
                call("Edit"),
                notice("e"),
                call("Write"),
                Block::AssistantText("end".into()),
            ]
        );
        assert_eq!(run_calls(&run), 2);
        assert_eq!(
            crate::summary::thinking_summary("x", Some(1), &run),
            crate::summary::thinking_summary("x", Some(1), &[call("Bash"), call("Read")])
        );
        // A thought a notice joined reads as the thought it was, and is classed as one (#s920
        // review); a run with a call in it is still a run.
        assert_eq!(
            crate::summary::thinking_summary("one\ntwo", None, &[notice("c")]),
            crate::summary::thinking_summary("one\ntwo", None, &[])
        );
        let thought = |tools| Block::Thinking {
            text: "one".into(),
            duration_secs: None,
            tools,
        };
        assert_eq!(block_kind(&thought(vec![notice("c")])), BlockKind::Think);
        assert_eq!(
            block_kind(&thought(vec![notice("c"), call("Read")])),
            BlockKind::Act
        );
    }

    /// #90: an MCP call inside a thinking+activity run must JOIN the span, not
    /// split it (CC folds the whole run into one line).
    #[test]
    fn mcp_tools_join_the_coalesced_span() {
        let t = |name: &str| Block::ToolUse {
            name: name.into(),
            target: String::new(),
            diffs: Vec::new(),
            output: None,
            patch: None,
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
        let blocks = vec![
            Block::Thinking {
                text: "a".into(),
                duration_secs: Some(3),
                tools: Vec::new(),
            },
            t("mcp__claude-in-chrome__javascript_tool"),
            Block::Thinking {
                text: "b".into(),
                duration_secs: Some(2),
                tools: Vec::new(),
            },
            t("Bash"),
            Block::AssistantText("done".into()),
        ];
        let out = coalesce_spans(blocks);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(
            matches!(&out[0], Block::Thinking { tools, duration_secs: Some(5), .. } if tools.len() == 2),
            "{out:?}"
        );
    }

    /// #s23 (amending #s20): a change JOINS the run it happened in — a shell command that edited a
    /// file, an Edit, a Write — so a run reads as one line naming its changes, as the Claude app
    /// draws it. A run of nothing but edits is no run: each stays a card of its own.
    #[test]
    fn a_change_joins_its_run_and_edits_alone_stand_alone() {
        let tool = |name: &str, cmd: &str, patch: Option<Vec<Hunk>>| Block::ToolUse {
            name: name.into(),
            target: cmd.into(),
            diffs: Vec::new(),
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
        let hunk = Hunk {
            old_start: 1081,
            new_start: 1081,
            lines: vec![
                "-        return 0".into(),
                "+        return a.get(\"exit\", 0)".into(),
            ],
            file: Some("skills/taskq/scripts/taskq_shared.py".into()),
        };
        let thought = |t: &str| Block::Thinking {
            text: t.into(),
            duration_secs: Some(3),
            tools: Vec::new(),
        };
        let out = coalesce_spans(vec![
            thought("a"),
            tool("Bash", "grep -n told x.py", None),
            tool("Bash", "python3 - <<PY", Some(vec![hunk])),
            tool("Edit", "x.py", None),
            thought("b"),
            tool("Write", "notes.md", None),
            Block::AssistantText("done".into()),
            tool("Edit", "y.py", None),
            tool("Write", "z.md", None),
            Block::AssistantText("and".into()),
        ]);
        let names = |b: &Block| match b {
            Block::Thinking { tools, .. } => format!(
                "run[{}]",
                tools
                    .iter()
                    .map(|t| match t {
                        Block::ToolUse { target, .. } => target.as_str(),
                        _ => "?",
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Block::ToolUse { target, .. } => target.clone(),
            Block::AssistantText(t) => t.clone(),
            other => format!("{other:?}"),
        };
        assert_eq!(
            out.iter().map(names).collect::<Vec<_>>(),
            [
                "run[grep -n told x.py, python3 - <<PY, x.py, notes.md]",
                "done",
                "y.py",
                "z.md",
                "and",
            ],
            "the changes join the run they are in; two edits alone stay two cards"
        );
        assert_eq!(fold_key(&tool("Bash", "ls", None)), "bash");
    }

    /// #s21: a Write OVER AN EXISTING FILE records a diff (its `structuredPatch`, #92) and folds as
    /// an edit, open by default, where it used to fold shut as a write with its diff under it — 661
    /// of them on the owner's machine. A fresh-file Write (no patch) still folds as a write, whose
    /// TUI fold is the preview Claude Code shows; an empty patch is no diff.
    #[test]
    fn a_write_over_an_existing_file_folds_as_an_edit() {
        let write = |patch: Option<Vec<Hunk>>| Block::ToolUse {
            name: "Write".into(),
            target: "notes.md".into(),
            diffs: vec![(String::new(), "one\ntwo\n".into())],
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
        let hunk = Hunk {
            old_start: 1,
            new_start: 1,
            lines: vec!["-one".into(), "+one".into(), "+two".into()],
            file: None,
        };
        let overwrite = write(Some(vec![hunk]));
        assert_eq!(fold_key(&overwrite), "edit");
        assert_eq!(
            block_kind(&overwrite),
            BlockKind::Write,
            "its kind stays Write"
        );
        assert_eq!(fold_key(&write(None)), "write");
        assert_eq!(fold_key(&write(Some(Vec::new()))), "write");
        assert!(!crate::fold::FoldPolicy::default().collapses(&overwrite));
    }

    /// #256: an attachment produced INSIDE an activity run follows the run, and does not lead it.
    ///
    /// It used to go straight to `out` while the run was still buffered, so it was written ahead
    /// of the whole span — a screenshot taken twenty calls into a turn came to rest against the
    /// user's prompt. Holding it until the flush keeps the run un-split (#90, the reason it is
    /// span-transparent at all) while putting it on the side of the run it happened on. An
    /// attachment with no run open still emits exactly where it is: that is a pasted image in a
    /// prompt, and it was always correct.
    #[test]
    fn an_attachment_from_a_run_follows_it_and_one_outside_a_run_stays_put() {
        let t = |name: &str| Block::ToolUse {
            name: name.into(),
            target: String::new(),
            diffs: Vec::new(),
            output: None,
            patch: None,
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
        let img = || {
            Block::Attachment(Attachment {
                given: false,
                lines: None,
                kind: AttachmentKind::Image,
                name: "shot.png".into(),
                path: None,
                content: AttachmentContent::None,
            })
        };

        // (a) Inside a run: the run stays ONE block and the image follows it.
        let out = coalesce_spans(vec![
            Block::UserText("go".into()),
            t("Bash"),
            t("mcp__claude-in-chrome__computer"),
            img(),
            t("Bash"),
            Block::AssistantText("done".into()),
        ]);
        assert!(
            matches!(out[0], Block::UserText(_))
                && matches!(&out[1], Block::Thinking { tools, .. } if tools.len() == 3)
                && matches!(out[2], Block::Attachment(_))
                && matches!(out[3], Block::AssistantText(_)),
            "one run of three calls, then the image it produced: {out:?}"
        );
        assert_eq!(
            out.len(),
            4,
            "the attachment did not split the run: {out:?}"
        );

        // (b) Outside any run — a pasted image in a prompt — stays exactly where it is, and is
        // NOT swallowed by the run that follows it.
        let out = coalesce_spans(vec![
            Block::UserText("see this".into()),
            img(),
            t("Bash"),
            Block::AssistantText("done".into()),
        ]);
        assert!(
            matches!(out[0], Block::UserText(_))
                && matches!(out[1], Block::Attachment(_))
                && matches!(out[2], Block::Thinking { .. }),
            "a pasted image leads the run it precedes: {out:?}"
        );

        // (c) Two runs, one image each: each image follows ITS OWN run, so a turn with several
        // runs still reads in order rather than collecting its images at the end.
        let out = coalesce_spans(vec![
            t("Bash"),
            img(),
            Block::AssistantText("between".into()),
            t("Bash"),
            img(),
            Block::AssistantText("after".into()),
        ]);
        let kinds: Vec<&str> = out
            .iter()
            .map(|b| match b {
                Block::Thinking { .. } => "run",
                Block::Attachment(_) => "img",
                Block::AssistantText(_) => "text",
                _ => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            vec!["run", "img", "text", "run", "img", "text"],
            "each run keeps its own image: {out:?}"
        );
    }

    #[test]
    fn relativize_uses_cwd_then_home_tilde() {
        use crate::engine::path::relativize_with;
        let home = Some("/Users/h");
        // Under the session cwd → relative.
        assert_eq!(
            relativize_with("/Users/h/proj/src/a.rs", "/Users/h/proj", home),
            "src/a.rs"
        );
        // Not under cwd but under $HOME → ~/…  (matches Claude Code).
        assert_eq!(
            relativize_with("/Users/h/.claude/x.md", "/Users/h/proj", home),
            "~/.claude/x.md"
        );
        // Outside both → left absolute.
        assert_eq!(
            relativize_with("/etc/hosts", "/Users/h/proj", home),
            "/etc/hosts"
        );
    }

    #[test]
    fn fold_keys_categorize_tools() {
        let mk = |name: &str| Block::ToolUse {
            name: name.into(),
            target: String::new(),
            diffs: vec![],
            output: None,
            patch: None,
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
        assert_eq!(fold_key(&mk("Read")), "read");
        assert_eq!(fold_key(&mk("Grep")), "read");
        assert_eq!(fold_key(&mk("Bash")), "bash");
        assert_eq!(fold_key(&mk("Edit")), "edit");
        assert_eq!(fold_key(&mk("MultiEdit")), "edit");
        assert_eq!(fold_key(&mk("Write")), "write");
        assert_eq!(fold_key(&mk("SomeMcpTool")), "tool");
        assert_eq!(
            fold_key(&Block::Thinking {
                text: "x".into(),
                duration_secs: None,
                tools: vec![]
            }),
            "thinking"
        );
        assert_eq!(fold_key(&Block::ToolResult("x".into())), "tool_result");
    }

    /// M13: the one `BlockKind` projects to a coarse `fold_key` (TUI / filter) and a fine
    /// `html` (`data-kind`). Pin the distinctions that used to be two separate functions:
    /// Thinking splits think/act in html but coarsens to `thinking`; ToolResult is `tool` in
    /// html but `tool_result` in fold_key; tool names project identically.
    /// #s378: the mark on a stopped reply names the classifier and, when recorded, the category;
    /// it is a result in kind, so it folds, filters and reads in `--json` as the note did.
    #[test]
    fn a_safety_stop_reads_as_a_result_with_its_line() {
        assert_eq!(
            safety_stop_line(Some("cyber")),
            "Stopped by the safety classifier · cyber"
        );
        assert_eq!(safety_stop_line(None), "Stopped by the safety classifier");
        assert_eq!(
            safety_stop_line(Some("  ")),
            "Stopped by the safety classifier"
        );
        let b = Block::SafetyStop {
            category: Some("cyber".into()),
            note: "n".into(),
        };
        assert_eq!(block_kind(&b), BlockKind::ToolResult);
        assert_eq!(block_kind(&b).html(), "tool");
        assert_eq!(fold_key(&b), "tool_result");
        assert!(foldable(&b));
    }

    /// #s500: the mark on a withdrawn reply is a result in kind too, whatever it holds.
    #[test]
    fn a_withdrawn_reply_reads_as_a_result() {
        let b = Block::Withdrawn {
            note: "n".into(),
            reply: vec![Block::AssistantText("t".into())],
        };
        assert_eq!(block_kind(&b), BlockKind::ToolResult);
        assert_eq!(block_kind(&b).html(), "tool");
        assert_eq!(fold_key(&b), "tool_result");
        assert!(foldable(&b));
        assert!(!b.opens_turn());
        // The browser scenario (`scenarios.rs`, #s500) carries this line as a literal so it is red
        // on the code before the mark: change both together.
        assert_eq!(
            WITHDRAWN_LINE,
            "Retried: the reply gave no usable tool call"
        );
    }

    #[test]
    fn block_kind_fine_html_vs_coarse_fold_key() {
        let tool = |name: &str| Block::ToolUse {
            name: name.into(),
            target: String::new(),
            diffs: vec![],
            output: None,
            patch: None,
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
        let bare = Block::Thinking {
            text: "x".into(),
            duration_secs: None,
            tools: vec![],
        };
        let act = Block::Thinking {
            text: "x".into(),
            duration_secs: None,
            tools: vec![tool("Bash")],
        };
        assert_eq!(block_kind(&bare).html(), "think");
        assert_eq!(block_kind(&bare).fold_key(), "thinking");
        assert_eq!(block_kind(&act).html(), "act");
        assert_eq!(block_kind(&act).fold_key(), "thinking");
        assert_eq!(block_kind(&Block::ToolResult("x".into())).html(), "tool");
        assert_eq!(
            block_kind(&Block::ToolResult("x".into())).fold_key(),
            "tool_result"
        );
        for (n, k) in [
            ("Bash", "bash"),
            ("Edit", "edit"),
            ("MultiEdit", "edit"),
            ("Read", "read"),
            ("Grep", "read"),
            ("Write", "write"),
            ("Skill", "skill"),
            ("SomeMcpTool", "tool"),
        ] {
            assert_eq!(block_kind(&tool(n)).html(), k, "html {n}");
            assert_eq!(block_kind(&tool(n)).fold_key(), k, "fold {n}");
        }
    }
}
