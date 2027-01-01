//! **The meta stream** (#96) — the frontend-agnostic companion to the content stream.
//!
//! The content stream holds committed blocks; this one holds everything else a session knows
//! about itself, plus what a later invocation needs to resume folding. See
//! `design/durable-session-cache.md`; the vocabulary here mirrors its §4 exactly.
//!
//! A record is written **once per committing drain** and has three parts:
//!
//! - a **delta** — session facts, present on every record. Two classes: *counters* fold
//!   (scalars add, lists append, maps sum per key) and *gauges* replace.
//! - a **resume** payload — present iff this drain is a resume point (the §3 partition exists).
//!   Its presence *is* the indicator; there is no separate flag.
//! - a **checkpoint** — an absolute [`MaterializedMeta`], written periodically. Present only
//!   where `resume` is: a checkpoint a reader cannot resume from would let compaction leave a
//!   cache with state and no resume point.
//!
//! [`MaterializedMeta`] is the stream's **materialized view**: the stream is the deltas, this is
//! their sum. A checkpoint is simply one of these written down, which is why adopting one and
//! folding from the start must agree.

use crate::engine::session::{AnswerSpeed, AnswerTotals, ChildMeta, LastAnswer, SessionMeta};
use crate::engine::tasks::{TaskFold, TaskOp};
use crate::metrics::TokenCounts;
use crate::model::{AgentId, AgentStatus, Block, ByteOffset, EpochSeconds};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// A model name — the key tokens are attributed to (#104).
pub type Model = String;

/// The format this build writes. Bump when the record schema changes incompatibly; a new
/// *field* needs no bump (it arrives with `#[serde(default)]` and older records still load).
pub const FORMAT_VERSION: u16 = 1;

/// How many resumable drains between checkpoints. A checkpoint costs O(turns + tasks + spawns)
/// to write, so this amortises it; it also bounds a reader's work, which is otherwise O(records)
/// and grows without limit for a long-lived session.
///
/// The value is a **policy** knob, not a correctness one — every value produces a valid stream.
pub const CHECKPOINT_EVERY: usize = 64;

/// How many records must precede a checkpoint before compaction bothers rewriting the stream.
/// Also policy.
pub const COMPACT_AFTER: usize = 256;

/// The fold's version. **Bump this whenever block output changes** — otherwise a resume splices
/// blocks built by the old fold onto blocks built by the new one, and the seam is invisible.
///
/// The byte-identical gate is what catches a change that needs a bump: an intentional output
/// change re-baselines the gate, and that is the moment to bump here too.
///
/// **Metrics changes need a bump too**, not just block changes: every meta record persists the
/// token DELTAS its drain observed, so an accumulator fix (v6: the blank-model bucket and the
/// fork-baseline double count) leaves the wrong history in every cached stream. Resuming such
/// a stream keeps serving the inflated totals forever — one audited session showed 7.47B
/// cache-read tokens off a 437M transcript. A bump refolds cold, with the fixed accumulator.
///
/// v7: the Qoder adapter (#20) — `usage.credits` now folds into `extra["credits_micro"]`
/// (metrics) and `redacted_thinking` blocks decode to a placeholder instead of vanishing
/// (block output). A stream folded at v6 would splice a credits-less/placeholder-less
/// prefix onto a tail that has both.
///
/// v8: the repeat-collapsing accumulator (v1.70.0, ported from agent-metrics) — one API
/// call charged once, not once per content-item line. Streams folded at ≤v7 persist the
/// ~2× inflated deltas; without a refold they serve those totals forever, which is the
/// v6 story verbatim. (The `MetricsCursor` path handles its own legacy-state compat;
/// this bump is for the durable meta streams, which have refold-once instead.)
///
/// v9: running-current path relativization (#173) — a tool's `cwd` now tracks forward across
/// `cd`s instead of freezing at the first-recorded value, so a `ToolUse` block's `target`
/// (and the cwd it carries for reveal) can change mid-session. The cwd delta at
/// [`SessionAccumulator`](crate::engine::SessionAccumulator)'s emit point, dormant while cwd
/// was first-wins, now fires on a `cd`; a stream folded at ≤v8 would splice first-cwd-relative
/// targets onto a running-current tail.
///
/// v10: modern Codex semantic event normalization (commands, edits, plans, web, lifecycle).
///
/// v11: structured command exploration plus tool execution status/exit/duration. Older durable
/// streams contain undifferentiated Bash blocks and no execution metadata, so they must refold.
///
/// v12: structured assistant commentary/final phases and persisted Codex runtime snapshots
/// (context/settings/rate limits).
///
/// v13: Codex compaction count/dropped-token metrics and `total_tokens`-based current-context
/// occupancy. Older streams have already advanced past their compaction records, so restoring
/// them could never recover either statistic from the suffix.
///
/// v14: Codex compaction blocks carry the before/after context sizes recovered from their
/// adjacent usage snapshots. A v13 stream has already persisted those dividers with zeroes.
///
/// v15: durable resume points persist the adapter's opaque line-preprocessor and metrics state.
/// Without them, a resumed modern Codex fold forgets `semantic_exec` and renders JavaScript
/// orchestration as Bash; its cumulative usage fold also loses the model/last-total baseline,
/// producing a different cost in the HTML view than the monitor index.
///
/// v16 (#193): the bounded eliding reader. Deferred attachment locators may carry a `span`
/// hint (the marker's absolute span + kept frame), and `Metrics::extra` may carry the
/// elision gauges (`elided_lines`/`elided_bytes`/`skipped_lines`). The elision constants and
/// the adapters' key-suffix lists are part of this persisted-format contract: changing
/// either changes which blocks carry hints, and is a bump by this same doctrine.
///
/// v17: `taskq` audit records (`##taskq/v1` lines in a Bash result) decode into task ops.
/// A stream folded at v16 recorded NONE of them — the panel it replays is empty, or worse,
/// holds only the tasks whose records happen to lie past the resume point (measured on the
/// motivating session: 1 task of 47, and a `done` for a create the stream never saw, so it
/// rendered with no content at all). No suffix can recover the rest: the ops are in bytes
/// the resumed fold will never re-read.
///
/// v18: a `taskq create`'s DESCRIPTION, read from the Bash command that issued it. The record
/// a create prints carries `status`/`blockedBy` and nothing else, so a v17 stream holds every
/// task with an empty description — "no recorded description" on every row.
///
/// v19: the `taskq` decode reaches CODEX. v17/v18 taught it to Claude's family alone (and so,
/// by delegation, to QoderWork); a Codex session that ran its work through the queue folded
/// at v18 with an empty task panel, exactly as a Claude one did at v16. Codex-only, but the
/// version is the fold's, not an agent's, so every stream re-folds.
///
/// v20: a `--description "$D"` no longer records the literal `$D`. `shell_words` is not a
/// shell, so an unexpanded reference came back verbatim and every task built that way showed
/// its variable's NAME where its brief belongs (reported on two unrelated sessions). A v19
/// stream holds those literals.
///
/// v21: two `taskq` corrections that change which tasks exist and what they are called.
/// A `create` record now stands its task up on its own — so a create whose command half was
/// lost is a titled row rather than a hole — and a command whose quoting does not close
/// yields NO drafts, because a draft recovered from a mis-tokenized command lands under
/// another task's id. A v20 stream holds a task wearing the next task's subject, and is
/// missing the task after it.
///
/// v22: a `taskq` record must BEGIN its line. taskq prints its records, so a real one starts
/// at column 0; an indented one is a quotation — a document's code block, a diff's context
/// line. A v21 stream holds a task invented from `taskq-DESIGN.md`'s own sample record, which
/// two sessions acquired by merely reading that file.
///
/// v23: `taskq` rev 5 publishes a task's DESCRIPTION in its create/update records (bounded at
/// 8 KB, where every other field stays at 120), and resolving a create now fills a standing
/// row rather than replacing it — so a description the shell ate before the transcript saw it
/// is recoverable from the record. It has to be: rev 5 also made repo queues machine-local,
/// so `queue_tasks` answers nothing for a transcript read anywhere but the owning machine.
///
/// v24: a `taskq` task keys as `q<n>`, so it can no longer shadow a harness task of the same
/// number. Two queues share the panel and both number from 1; a v23 stream holds whichever
/// resolved last and silently lost the other (measured on a session running 115 native
/// creates beside a 34-task queue: 7 of the 34 survived).
///
/// v25: `taskq` state is recovered from the COMMAND and from the human output line, not from
/// the record alone. A mutation whose stdout was piped or redirected leaves no record — the
/// skill forbids that and agents do it anyway (measured on the session that reported it: 17
/// `done` commands, every one piped, 6 records surviving) — but the transcript keeps
/// `input.command` whole, and `Task #12 created successfully:` has the opposite survival
/// profile to the record it precedes. A v24 stream shows those tasks pending, or not at all.
///
/// v26: Claude assistant prose carries a turn PHASE. `stop_reason=tool_use` means the prose
/// introduced more work, `end_turn` closes the turn, and a tool call in the same content array
/// settles the older fixtures that omit `stop_reason` — so a Claude block is now
/// `AssistantMessage{phase, inferred: true}` where it was `AssistantText`. That is block output
/// changing, which a v25 stream cannot be resumed across: everything folded before the upgrade
/// would stay unphased and everything after would be phased, inside one session. The `inferred`
/// flag is what keeps the change invisible in the TUI and in `export.css` — only a phase the
/// transcript STATES (Codex) restyles the prose.
///
/// v27: a Claude `AskUserQuestion` block's target is the question put to the person (the
/// first, plus a count), where a v26 stream holds an empty target — the folded view then
/// named the tool and nothing else, while Codex's equivalent showed its question.
///
/// v28: THREE block-output changes shipped across v1.282.0-v1.284.0 without a bump, and the
/// owner saw the consequence — a session cached before the upgrade kept serving its old shape
/// while everything folded after it got the new one, inside one session, because a matching
/// `fold` lets the stream RESUME instead of rebuilding:
///   - #256: an attachment produced inside an activity run is emitted AFTER the run rather than
///     ahead of it. A v27 stream has the images leading the run, which the app shell then hangs
///     off the preceding prompt — exactly the misplacement #256 set out to fix.
///   - #255: a Claude `AskUserQuestion` block carries `asked` — every question and option. A
///     v27 stream has none, so the card shows the state and the answers alone.
///   - #257: the per-turn durations ride the meta beside `user_times`. A v27 record carries no
///     durations, so no turn shows how long it took.
///
/// v29: #261 — an `Attachment` carries the line count the transcript recorded
/// (`content.file.numLines`), and the head emits it as a `lines` chip. A v28 stream has no
/// count on any attachment, so a file a compaction put back into context shows no size at all —
/// and since the head is what changed, a resumed stream would show the size on the records
/// folded after the upgrade and not on the ones before it, inside one session.
///
/// v30: #263 — a Bash command that EDITS files records a real unified diff in
/// `toolUseResult.bashEditDiff`, which no line of this codebase had ever read. It now becomes
/// `ToolUse::patch` with each `Hunk` naming its own file, so a v29 stream has no diff at all on
/// any of those calls — 975 of them across the owner's sessions.
///
/// v31: #265 — a `fallback` content block (the run changed model mid-session because the first
/// was unavailable) becomes a visible note naming both models. A v30 stream drops it entirely,
/// so a resumed session would show the change on the turns folded after the upgrade and not on
/// the ones before it.
///
/// v32: #280 — each question of a Claude `AskUserQuestion` block carries the reader's ANSWER and
/// NOTES, read from `toolUseResult.answers`/`annotations`. A v31 stream has neither, so its card
/// falls back to the result's prose, which drops every typed answer and every note — the owner's
/// report, on the records folded before the upgrade and not on the ones after it.
///
/// v33: #281 — a Claude `AskUserQuestion` block that came back WITHOUT an answer says why
/// (`Asked::unanswered`: timed out, declined, failed). A v32 stream has no reason on any of them,
/// so their cards keep saying "Waiting for user input" about questions long over.
///
/// v34: #275 — a Claude `SendUserFile` block carries every file it delivered
/// (`ToolUse::delivered`). A v33 stream has only the first, as the header's label, so the other
/// files of a multi-file send stay a count with nothing behind it.
///
/// v35: #282 — an `AskUserQuestion` option carries the PREVIEW its asker drew for it
/// (`AskedOption::preview`). A v34 stream has none, so the card lists the options without the
/// mockups that were the point of offering them.
///
/// v36: #306 — an `Artifact` publish that CREATES an artifact from a type (`type_url`, no file)
/// becomes the same `ToolUse::published` fact a file publish is, its result prose dropped. A v35
/// stream kept the whole result — the type's instructions to the agent — and no link.
///
/// v37: PR #39 — a Codex accumulator carries each request's billing context (its service tier and
/// whether it crossed 272K input tokens) through a cursor restore, and a `service_tier: null`
/// setting now CLEARS the recorded tier instead of keeping the last one. A v36 cursor resumed with
/// the old tier semantics and no context.
///
/// v38: #325 — an `Artifact` publish that names its bullet with an `icon` WORD (client 2.1.283,
/// which deprecated the emoji `favicon`) carries the emoji for that word (`Published::icon`). A v37
/// stream has no icon on any of them, so the roster draws those artifacts with no bullet.
///
/// v39: #324 — a pasted image carries where Claude Code saved its original (`Attachment::path`,
/// from the `inlined_image_paths` record of client 2.1.283). A v38 stream has no path on any
/// pasted image, so it offers no reveal and the lightbox opens only the downscaled inline copy.
///
/// v40: the claude-replay queue's #5 — `ultrafast` joins the recorded service-tier vocabulary
/// (`ServiceTier::Ultrafast`, 6x Standard on gpt-6-astra). A v39 fold holds such a request's priced
/// class as `Unknown` — Standard, an estimate — so a cursor resumed across would keep those beside
/// new ones priced at 6x, and its cost blocks were computed that way (v37's rule: the tier
/// vocabulary of a resumed accumulator is fold behavior).
///
/// v41: #s5 — a Claude sub-agent result framed by client 2.1.289 (`[Subagent hand-back]` … `The
/// report follows:`, every line indented) carries the REPORT as its result, not the frame the model
/// was sent. A v40 stream holds the framed text, so its Agent cards keep opening on the client's
/// boilerplate with the report indented under it.
///
/// v42: #s14 — a Codex rate-limit reading carries `observed_at`, the time of the `token_count`
/// event it came from, and a window written with a relative `resets_in_seconds` gets an absolute
/// `resets_at`. A v41 cursor resumes with the reading undated, and a finished session cached at
/// v41 would never date its last reading at all (v37's rule: what a resumed accumulator carries
/// is fold behavior).
///
/// v43: #s16 — a Claude Code `diagnostics` attachment (client 2.1.288: the compiler findings put
/// into the model's context after a tool call) is drawn as a note. A v42 stream has nothing where
/// each one sat, so the reply that acts on the findings keeps reading as if out of nowhere.
///
/// v44: #s17 — a Qwenwork Bash call carries its exit code (`ToolExecution::exit_code`, from the
/// result's `exitCode`), and a killed one is Cancelled. A v43 stream has no execution on any of
/// them, so its heads show no `exit N` and a failed command does not read as one.
///
/// v45: #s20 — a shell command whose result carries an edit diff stands out of the activity run,
/// folded as an edit (open, its diff in view). A v44 stream holds it inside the run's
/// `ran N shell commands` line, so the change it made stays hidden.
///
/// v46: #s21 — a Codex file added or deleted carries its lines (from the change's `content`), a
/// rename says where to, and a patch Codex rejected is a failed edit with its reason. A v45
/// stream has empty cards for the first two and nothing at all for the third.
///
/// v47: #s22 — a Claude edit that failed keeps the client's reason as its output, and one the
/// reader refused is Declined. A v46 stream has no reason on them and calls a refusal Failed.
///
/// v48: #s23 — a change JOINS the activity run it happened in (an Edit, a Write, a shell command
/// with a diff), and the run names it ("edited 2 files, created 1 file"). A v47 stream holds each
/// as a block of its own between the run's halves.
///
/// v49: #s47 — a model priced by prompt length (Claude Haiku 5.5) carries the tokens of its
/// requests over the line in `TokenCounts::long_prompt`. A v48 stream holds them only in the
/// totals, and would price them at the standard rates as if exact.
/// v50: #s64 — a Qwenwork Edit or Write over an existing file carries its `diff` as a patch, with
/// real line numbers, so the Write folds as an edit. A v49 stream holds those calls with no patch:
/// an Edit drawn from its input strings and an overwrite drawn as a new file.
///
/// v51: #s69 — a `TodoWrite` snapshot persists the id of its call, and a new task op, `Retract`,
/// records a refused one, which puts the previous list back. A v50 stream holds a refused list as
/// the session's tasks, and a v50 reader cannot read a `Retract`.
///
/// v52: #s79 — a message from another agent session is a `PeerText` block that opens a turn
/// (it was a note under the previous reply, or a `UserText` when it arrived mid-turn), and pasted
/// text in a prompt is a fence labelled `pasted` (it was the client's raw `<pasted_content>`
/// markers). A v51 stream holds both the old way, and a v51 reader cannot read a `PeerText`.
///
/// v53: #s83 — a `SendMessage` call carries the message it sent (`ToolUse::sent`) and names its
/// summary as the target. A v52 stream holds the call with an empty target and the delivery
/// receipt alone.
///
/// v54: #s92 — a Claude Code `hook_additional_context` attachment (client 2.1.296: what a hook put
/// in the model's context after a tool call) is a note after the call's card. A v53 stream holds
/// nothing there.
///
/// v55: #s114 — a Bash output the client cut and saved whole to a file (Claude Code's
/// `persistedOutputPath`, Qwenwork's `persistedOutput`) opens with a notice of how much of it is
/// shown and where the whole is. A v54 stream holds the first 30,000 bytes as if they were all.
///
/// v56: #s115 — such a block names the saved file (`ToolUse::saved_output`), which a page offers.
/// A v55 stream has the notice and no path to offer.
///
/// v62: exact native quotation replies retain their complete input and neutral reply metadata.
/// Native pasted/reference text stays literal, queue delivery retains matching identity, and
/// Claude reply boundaries follow the existing Markdown grammar. This integrates released v56
/// with the unpublished quotation branch's v55-v61 caches, which must all rebuild.
///
/// v63: #s126 — a Qwenwork Bash exit the client calls no failure (`returnCodeInterpretation`, a
/// grep's exit 1) is Completed beside its exit code, and its output opens with the client's phrase.
/// A v62 stream holds it with no status, drawn failed, and no reason.
///
/// v64: #s135 — a Claude `thinking` block with no text but a signature (the API's `display:
/// "omitted"`, which headless sessions ask for) is a "[thinking not returned]" Thinking block in
/// the work span. A v63 stream dropped it, so the turn showed no reasoning between its calls.
///
/// v65: #s155 — an Artifact publish that removed files from the artifact (Claude Code 2.1.296's
/// `files_removed`) carries them (`Published::removed`), and its card says so. A v64 stream holds
/// the publish with no trace of the removal.
///
/// v66: #s182 — an Artifact publish that edited a file of the artifact in place (Claude Code
/// 2.1.303's `edits: [{old_str, new_str}]`) carries the edit's hunks in its `diffs` and the
/// result's `editsApplied` (`Published::edits_applied`), and its card draws the diff. A v65 stream
/// holds the publish with no diff.
///
/// v67: #s272 — a relayed message from the person (aries-inbox's signed `<aries-inbox v="1">`),
/// verified with this Mac's key, is a `UserInbox` block the first time its id appears, and a record
/// carries the ids committed (`inbox_ids`). A v66 stream holds each as a `UserText` paste.
///
/// v68: #s305 — a Claude reply the person cut off mid-stream (Claude Code 2.1.311's
/// `isAbortedMidStream`) is an `AssistantCutOff` block, drawn with a "cut off" line. A v67 stream
/// holds it as plain `AssistantText`.
///
/// v69: #s355 — a `SendMessage` call carries who it went to (`sent_to`), its `to` named by the
/// sender a peer message from that address arrived under, and a peer message its address
/// (`addr`); a record carries the committed senders (`peer_names`). A v68 stream holds neither.
///
/// v70: #s361 — a Claude call that consulted the advisor credits the advisor's tokens from
/// `usage.iterations` to the advisor's model. A v69 stream holds the call's own tokens alone, so a
/// resumed session would keep its old figure.
///
/// v71: #s359 — a Claude call's tokens carry its 1-hour cache writes (`cache_creation_1h`), priced
/// at their own rate. A v70 stream holds the aggregate alone, every write at the 5-minute rate, so
/// a resumed session would keep its old figure.
///
/// v72: #s378 — the note the client writes after a reply the safety classifier stopped is a
/// `SafetyStop` block (a line naming the classifier and its category, the note folded under it)
/// when the fold met the reply it names. A v71 stream holds it as a plain `ToolResult`.
///
/// v73: #s381 — a Bash call that ran outside the sandbox in a transcript that ran with it on
/// carries `ToolExecution::outside_sandbox`, drawn as a mark on its card; a record carries the
/// sandbox's state as of its resume point (`sandbox_on`). A v72 stream holds neither.
///
/// v74: #s397, bumped late by #s404 — a Qwenwork reply salvaged from a stream that failed partway
/// (its record carries `partialStreamIndex`) is an `AssistantCutOff` block, as #s305's is for Claude
/// Code. 1.483.0 shipped the change at v73, so a Qwenwork session folded before it kept the reply
/// as plain `AssistantText` on a resume; a v73 stream may hold either.
///
/// v75: #s456 — a sub-agent's report that carries the client's notes or tails (Claude Code 2.1.317
/// and later), and a SendMessage that waited for a resumed agent's report (`inlineHandback`), are
/// unframed: the report, then the kept notes and tails behind a rule; the SendMessage's receipt line
/// first. A v74 stream holds the framed text the model was sent.
///
/// v76: #s468 — a session in the Qoder store is decoded with the QoderWork family's lists, as the
/// Qoder desktop app writes the family's records there, so its `api_retry` is a failure note
/// (#s377). A v75 stream of such a session holds none.
///
/// v77: #s469 — the QoderWork family's `hook_output` attachment (the Qoder desktop app, client
/// 1.1.86: a SessionStart hook's output put in the model's context) is a hook note, as #371 draws
/// `hook_success`. A v76 stream of such a session holds nothing there.
///
/// v78: #s484 — an API failure whose record says a retry cannot fix it (Claude Code's
/// `resendCannotCure`, or an `error` of `billing_error`) has its failure note open with "A retry
/// cannot fix this · " ahead of the client's words. A v77 stream holds the client's words alone.
///
/// v79: #s470 — the client's API-error record naming a reply the safety classifier stopped
/// (`refusedMessageId`, Claude Code 2.1.322) is that reply's `SafetyStop` mark when the fold met
/// the reply, as #s378's note is. A v78 stream holds it as a plain `ToolResult`. The stopped
/// replies nothing has named yet ride the stream from here (`refused`), since a resume can begin
/// inside a turn; a v78 stream carries none.
///
/// v80: #s499 — a reply Claude Code wrote in the agent's place (its `<synthetic>` placeholder,
/// "No response requested.") folds to a client note, a `ToolResult`, where a v79 stream holds it
/// as the agent's `AssistantText`.
///
/// v81: #s500 — a reply Claude Code withdrew for a broken tool call (its retry note naming the
/// reply's records in `retractedMessageUuids`, 2.1.325) folds to one `Withdrawn` mark in the
/// note's place, the reply's thinking and text under it. A v80 stream holds the reply where it
/// was and the note as a `ToolResult`.
///
/// v82: !30 — a Qoder-family reply naming the router ("auto") folds under the `runtime-config`
/// head's selection, where a v81 stream holds it under the router. A resumed session would keep
/// its old figure.
///
/// v83: !30 — the usage repeat guard keys on the RECORDED model, so a head rename between two
/// lines of one call adds only growth. A v82 cursor stores the resolved name: restored into
/// this build, a later line of that call recording the router reads as a new call whenever a
/// pick was selected (the stored name is the pick, renamed or not), and still matches when no
/// pick was selected (the stored name is the router itself). No released build carried 82
/// (v1.531.0 is 81, v1.532.0 is 83), so the metrics cursor, the monitor cache, the durable
/// session cache and the cost ledger discard such a cursor anyway.
///
/// v84: #s594 — a Claude call the client refused before it ran (`toolDenialBeforeRun`, or the
/// person's no at the permission prompt) reads Declined, its output the person's reason or none,
/// where a v83 stream holds it Failed with the client's sentence to the model as its output.
///
/// v85: #s607 — a `queued_command` whose prompt is the prompt's own content blocks (a mid-turn
/// message with pasted images) folds to the person's turn and its images, where a v84 stream holds
/// nothing for it at all.
///
/// v86: #s606 — a task carries taskq's two marks (`top_level`, `follows_up`), set by a new
/// task op, `Lineage`, which a v85 stream never recorded.
///
/// v87: #s600 — a Claude call a hook, a permission rule or auto mode stopped before it ran
/// (`toolDenialKind` "permission-rule" or an `automode-*` kind) reads Blocked, a new tool status,
/// its output the client's reason without the "Error: " an edit's join took, where a v86 stream
/// holds it Failed.
///
/// v88: #s608 (its own branch's v86, landed beside #s606 and #s600) — a Claude `enqueue` with no
/// content (an image-only message) holds its place in the queue, so the content-less pop after it
/// no longer takes the prompt queued behind it and suppresses that prompt's marker early; and an
/// image block whose bytes are missing is no attachment. A stream from before it holds the earlier
/// pops, whether it was written at v86 or v87.
///
/// v89: #s617 — a Claude prompt of pictures alone, sent directly or picked up mid-turn, folds to the
/// person's turn with empty words before its images, where a v88 stream holds the images alone in the
/// agent's running turn.
///
/// v90: #s655 — a Claude message from another session whose `origin.body` is one whole signed v1
/// element folds to the person's `UserInbox` the first time its id is met, where a v89 stream holds
/// that session's `PeerText`.
///
/// v91: #s683 — a Claude reply whose `requestSessionId` names another session than its own
/// `sessionId` (a copy a moved or forked session opens with) adds no tokens and times no answer,
/// where a v90 stream's persisted deltas priced it in both sessions.
///
/// v92: #s691 — Claude Code's "[Cross-session delivery notice]" to the model draws no `⧗ queued`
/// marker and no result line, and its pickup takes its queue item by its text; a v91 stream holds
/// the marker and the line, beside the client's own warning about the same outcome, and drew one
/// picked up mid-turn as the person's prompt, a turn of its own.
///
/// v93: #s692 — a bridged peer message's queue key drops the `hop-chain` its enqueue alone
/// carries, so its remove takes it; a v92 stream left it at the queue's front, where the next
/// content-less pop took it in place of a typed prompt, whose `⧗ queued` marker then stayed.
///
/// v94: #s687 — a Claude client tally that began before the session's last copied reply is
/// the tally of the session a move or fork came from, carried over, and is not this session's
/// reported cost; a v93 cursor knows neither the copies' last time nor each epoch's end.
///
/// v95: !31477063 — Antigravity now groups activity spans, matches result rows to the call's
/// step position, shows the tool summary as the fallback target, and includes requested
/// Write and Edit diffs.
///
/// v96: #s688 — a Claude reply with no `requestSessionId` whose `session_id` names another
/// session than its `sessionId` (a copy a fork by clients 2.1.287 to 2.1.310 opens with) adds
/// no tokens and times no answer, where a v95 stream's persisted deltas priced it in both; and
/// such a fork's client tally carried from its parent is left out (#s687).
///
/// v97: #s684 — a question the reader chose to discuss reads `Discussed`, not `Declined`, with the
/// answers and notes its clarify text lists on its questions, and a decline keeps the reader's own
/// words in `Asked::said`; a v96 block has neither.
///
/// v98: #s699 — a message from another session no longer carries the notice Claude Code appends
/// when its sender has handled Artifact content others wrote: a v97 stream's `PeerText` ends with it.
///
/// v99: #s717 — a signed message from the person sent as another session's message whose body ends
/// in that notice is his `UserInbox`, where a v98 stream holds it as the session's `PeerText`; and
/// a `PeerText` whose notice has words after it keeps them, where v98 left them out.
///
/// v100: #s726 — the notice is matched as the client writes it, the tag on a line of its own, so a
/// real `PeerText` leaves it out and a real signed message ending in it is his `UserInbox`, where a
/// v99 stream kept the notice and held that message as the session's `PeerText`; and a
/// `Compaction`'s summary leaves out the notice the client puts at its head, which a v99 one opens
/// with.
///
/// v101: #s739 — an Antigravity step on a model priced by prompt length (Gemini 3.1 Pro, over
/// 200,000 tokens) carries its tokens in `TokenCounts::long_prompt`, as v49 did for Claude Haiku
/// 5.5. A v100 stream holds them only in the totals, and would price them at the standard rates as
/// if exact.
///
/// Any one of these is block output changing; the rule this constant exists for is that such a
/// change must not be resumable across. Pages are not the only readers of a resumed stream: a
/// `--dump --json --cache` entry (#10) holds blocks too, and a collector's script has no way to
/// notice it was handed the previous build's.
/// v102: per-turn and per-model answer speed requires refolding older cached prefixes.
///
/// v103: #s754 — a notice agent-accounts typed, signed with this Mac's notice key, at the start
/// of a turn and the first of its id, is an `AccountNotice` block that opens no turn, where a v102
/// stream holds it as the person's `UserText`, with the turns after it counted one further on;
/// and a record carries the notice ids committed (`notice_ids`).
///
/// v104: #s761 — a Claude Code `max_turns_reached` attachment (a headless run stopped at its
/// `--max-turns`) is a note naming the cap, where a v103 stream holds nothing for it.
///
/// v105: !111 — a `compact_boundary`'s `compactUsage` (the summarization call's real tokens and
/// credits) folds into the session's per-model tokens and `credits_micro`, where a v104 stream
/// omitted every compaction from both the token and the money totals.
///
/// v106: #s798 — a failed slash command's `<local-command-stderr>` is the command's output, on
/// the `Command` block it follows (else a command-less one), where a v105 stream holds it as the
/// person's `UserText`, opening a turn, with the turns after it counted one further on.
///
/// v107: #s805 — a `SendMessage` whose result says `success: false` (its `toolUseResult`, else
/// the receipt JSON its text is) carries `ToolExecution { status: Failed }`, where a v106 stream
/// holds no execution for it, and `--json` gives its block `status: failed` where it gave null.
///
/// v108: #s808 — a Bash command run in the background names the file its output is written into
/// (`ToolUse::background_output`, Claude Code's `backgroundOutputPath`), which a page offers. A
/// v107 stream holds the client's sentence alone, with no path to offer.
///
/// v109: #s814 — an Artifact read of one file names the copy the client saved of it
/// (`ToolUse::saved_copy`, Claude Code's `file_read.saved_to`), which a page offers. A v108 stream
/// holds the client's text alone, with no path to offer.
///
/// v110: #s827 — a Bash call whose output reported a failure its exit code hid carries
/// `ToolExecution::hidden_failure` (Claude Code's `hiddenRunFailure`), which the pages and the TUI
/// mark. A v109 stream holds no execution for such a call, so its card reads as a plain success.
///
/// v111: #s828 — a compaction the client ran while the person was away, or after the prompt cache
/// expired, carries `Block::Compaction::cause`, read from the notice that follows its boundary,
/// which the divider names. A v110 stream holds every such divider as a plain `auto` one.
///
/// v112: #s831 — a compaction's summary leaves out the client's reminder naming the tools used
/// before it (clients 2.1.331 on), as #s726 left out its notice. A v111 stream holds that reminder
/// as text in the divider's summary.
///
/// v113: #s836 — a Claude `file` attachment carries `Attachment::given` where the person's
/// prompt named it after an `@`, and only then is it handed over. A v112 stream holds every such
/// attachment as not given.
///
/// v114: #s838 — only a prompt the person typed gives a file: not an agent's prompt to a
/// sub-agent or a one-shot, a record of another origin, an element another tool typed into the
/// pane, or the passage a reply quotes. A v113 stream may hold a file one of those named as given.
///
/// v115: #s843 — a safety-stop note saying the client kept nothing of the stopped reply
/// (`isVirtual`, Claude Code 2.1.335+) is that reply's `Block::SafetyStop` mark with no category,
/// though no record of the reply exists. A v114 stream holds such a note as a plain result line.
///
/// v116: #s883 — a Claude answer whose usage reports `inference_geo` "us" keeps its tokens in
/// `TokenCounts::us_inference`, which the catalog's data-residency rule prices at 1.1x. A v115
/// stream or cursor holds those tokens with no such subset, priced at the standard rates.
///
/// v117: #s869 — a session that produced an answer naming a model and whose answers reported no
/// usage at all is `cost_partial` (unpriced) rather than a measured zero; `cost_usd` is unchanged
/// everywhere. The fold carries two new facts for it, so a v116 cursor cannot answer the question
/// and is re-folded rather than guessed at.
///
/// v118: #s890 — a Claude prompt that is wholly the envelope `agent-monitor relay` types
/// (`<relayed-session-message from-name=…>`) is that session's message, `Block::PeerText` with
/// `relay` set, never the person's. A v117 stream holds such a prompt as the person's text.
///
/// v119: Antigravity transcripts emit `AnswerTiming` for tool-calling `PLANNER_RESPONSE` steps
/// closed by their immediate `GENERIC` tool step, emit `Block::SubAgent` for `invoke_subagent`
/// calls, report decided `ToolResult.is_error` outcomes (including `run_command` non-zero exit
/// codes, `ERROR`, and `INVALID` steps), and mark `ask_question` as interactive. A v118 stream or
/// cursor holds none of those facts.
///
/// v120: an Antigravity sub-agent whose launch names its child reads `AsyncLaunched` (running)
/// until the parent's `SYSTEM_MESSAGE` reports on it, which folds to an `AgentDone` (completed,
/// failed or killed), and the linker's cursor state carries the children it launched (#s909). A
/// v119 stream reads every launched child as ended at its launch.
///
/// v121: #s912 — a Claude `SendMessage` whose result names the agent it resumed
/// (`resumedAgentId`) carries `ToolUse::resumes`, and the stream records `AgentEvent::Resumed`, so
/// that agent reads as running again until its next report; so does an Antigravity child a
/// `send_message` reached (the result linker's cursor state now names a send among its calls,
/// and which children's rounds have ended), and the CLI's two notices of a child gone idle end
/// a round still open. A v120 stream or cache holds every resumed agent as ended.
///
/// v122: #s918 — a Claude SUB-AGENT's pickup of its tasks' notices (a meta `user` record of
/// origin `task-notification`, or a `queued_command` attachment of that mode, on a sidechain) makes
/// each agent's report it holds a completion. The meta record, between turns, also draws each other
/// notice as its line, the notices it joins apart; the attachment, mid-turn, draws nothing else, as
/// before (#s920). A v121 fold of a sub-agent holds every child it spawned as running and draws the
/// meta record's notices as the client's whole text.
///
/// v123: #s920 — each such notice the attachment holds, mid-turn, that is no agent's report folds
/// to `Block::TaskNotice`, which joins the run of calls it arrived in as a row of it, in its place;
/// with no run open it is its own line. The meta record's, between turns, stay the plain lines
/// they were in v122. A v122 fold draws nothing of a mid-turn notice, and its blocks hold no
/// `TaskNotice`.
///
/// v124: #s922 — a Claude reply flagged `closesQuietTurn` (client 2.1.339) whose only text is the
/// placeholder "No response requested." folds to the client's note (a `Block::ToolResult`), as
/// #s499's placeholder does. A v123 fold holds the model's as prose. (#s924 gave it a note kind of
/// its own, `NoteKind::QuietReply`, which only the state signals read: the blocks are the same.)
///
/// v125: #s925 — a Bash result of `kind` "backgrounded" whose `initialOutput` is not blank (the
/// Qoder CLI, client 1.1.86-hotfix.17) carries that output in its card's text, after the client's
/// notice and under its label. A v124 fold's card holds the notice alone.
///
/// v126: #s917 — a Claude agent's report worded "Agent "…" is waiting on its own background
/// work" (status `completed`) folds to an `AgentDone` of `AgentStatus::Waiting`, its chip and
/// `--json` status `waiting`, and the agent reads waiting, no active agent, until its next report.
/// A v125 fold holds it as `Completed`.
///
/// v127: #s928 — a backgrounded Bash result's absolute `outputFile` (v125's Qoder CLI result, the
/// file in the CLI's temp folder for the project) is the command's `ToolUse::background_output`,
/// as #s808's `backgroundOutputPath` is, which a page offers. A v126 fold has no path to offer.
///
/// v128: #s929 — a report that an agent is waiting on its own background work is the meta
/// stream's `AgentEvent::Waiting`, and the header's child carries `waiting` from it until its next
/// report or a resume, which the agent lists draw. A v127 stream records it as `Finished`, so its
/// header holds the agent ended.
///
/// v129: #s949 — a Claude call whose result record says the person stopped it while it ran
/// (`toolCallEnded` "stopped_during_run", client 2.1.340) folds Cancelled. A v128 fold holds a
/// Bash call stopped that way as Failed, and an edit as Declined.
///
/// v130: #s950 — a Qoder CLI answer's `context_usage_ratio` (client 1.1.102) is the session's
/// `RuntimeInfo::context_used_ratio`, which the context row and the footer read context left
/// from. A v129 fold's metrics hold no context fact for such a session.
///
/// v131: #s956 — an Antigravity step CANCELED folds Cancelled with
/// `ToolExecution::stop_timing_unknown`, since it does not say whether it was stopped before it
/// ran or while it ran. A v130 fold holds it as stopped while it ran.
///
/// v132: #s971 — a Claude native `TaskCreate` result (`toolUseResult` `{"task":{"id","subject"}}`)
/// is not read for `taskq` output, whose create line it matches word for word. A v131 fold holds
/// every native task twice, as `<n>` and as queue task `q<n>`.
///
/// v133: #s997 — a Claude client note (`isMeta`, `turnCompanion`) carrying `ownNoteText`
/// (client 2.1.345), the text the model was sent, draws that text on its result line, and inside
/// a withdrawn or stopped reply's mark, in place of its `content` (Hong's choice on #s998). A v132
/// fold draws `content`, one sentence short on the nudge after a background task's update.
///
/// v134: #s993 — a Claude call carries its time (`ToolExecution::duration`), read from its
/// record's timestamp and its result record's (`Shaping::time_call`). A v133 fold holds no time on
/// any Claude call.
///
/// v135: #s1047 — an answer whose usage carries `context_usage_ratio` (the Qoder CLI, 1.1.102 on),
/// and a compaction's `compactUsage`, count `input_tokens` as the whole prompt: the new input is
/// that less the cache read and the cache write, each where the input holds it. A v134 fold counts
/// the cached part twice, once as input and once as a cache read.
///
/// v136: #s1053 — three `taskq` corrections. A command value the shell rewrote anywhere in it
/// (`"Intro: $D"`, a backtick) is not recorded, so the record's text stands; an `update` record
/// that moves only the text lands it, and a record's cut copy never replaces whole text; and the
/// op log carries what each call expected and heard (`TaskqExpect`, `TaskqHeard`,
/// `TaskqUnheard`), so the task list names the calls whose records were lost. A v135 fold shows
/// `$D` in such a brief, drops a text-only update, and names no lost call.
///
/// v137: #s1064 — only a record a counted `taskq` verb prints (`create`, `update`, `claim`,
/// `unwait`, `wait`, `done`, `run`, `release`, `retire`, `cancel`) answers for a call. A v136
/// fold lets an `evidence`, a `pass`, an `adopt` or an `archive` for the same task clear a
/// mutation whose record was lost.
///
/// v138: #s1051 — a `taskq` call for help (`-h`, `--help`) names no task and expects no record;
/// and a call whose records were lost keeps what it still expected and the times of its call
/// and its result (`TaskList::unheard` holds `LostCall`s, stamped from `TaskqExpect::at` and
/// `TaskqUnheard::at`), which place each journal record in the call that made it. A v137 fold
/// stands up a row named `-h` for `taskq claim -h`, in progress, and names the call lost, and
/// its lost calls carry their ids alone.
///
/// v139: #s1051 round 4 — a lost call carries whether it ran in the background
/// (`LostCall::background`, from `TaskqExpect::background` and `TaskqUnheard::background`), and
/// a Codex command item's call starts its duration before its line. A v138 fold, which only the
/// branch's own builds wrote, marks no call background and starts a Codex item's call at its
/// line, so its lost calls place fewer journal records.
///
/// v140: #s1076 — a lost `taskq` call runs in the background when its job ends with a lone `&`
/// (`& disown` after it, a group or a loop sent there whole), or when the adapter says the
/// client moved it there (`TaskqMoved`: Claude Code's `backgroundTaskId`, the Qoder CLI's `kind`
/// "backgrounded"); and a lost call keeps how many of its creates went unheard (`creates`). A
/// v139 fold read only the line's last `&` and Claude Code's text, so it marks some calls
/// background that are not (`taskq done s5 & sleep 1`, a foreground `taskq` before a job sent
/// there) and misses others (`… & disown`, a moved command), and keeps no count of creates.
///
/// v141: #s1079 — the fold counts the descriptions cut at 8 KB that it took from `taskq` records
/// (`TaskList::cut_heard`), which a kept journal read is set against. A v140 fold counts none, so
/// its kept read stands until it expires.
///
/// v142: #s1068 — the fold keeps when the transcript last heard of each `taskq` task
/// (`TaskList::heard`, from `TaskOp::TaskqSeen`: a heard record's own time, or a state verb's
/// call line), which a shared queue's row sets against the queue's `updated_at` before it takes
/// the queue's status. A v141 fold keeps no such time, so its shared rows never take one.
///
/// v143: #s1097 — the files the Qoder CLI puts back into the context after a compaction
/// (`attachment.type` `post_compact_restored_files`) fold to one File attachment each, a path to
/// reveal where the entry holds no whole text. A v142 fold holds nothing for that record.
///
/// v144: #s1099 — a session whose figure is its credits, and whose every token came from a call
/// that priced itself in them, is no lower bound (Hong's choice on #s1098). The metrics state
/// keeps `uncredited_tokens` for it; a v143 cursor, durable entry or ledger entry would keep the
/// `≥` such a session read, so it is folded again.
///
/// v145: #s1101 — a `call-started` record (Claude Code 2.1.349) is no line time, so a thinking it
/// lands before is timed from the line before it again. A v144 fold holds those thinking blocks
/// with no duration (or one timed from the record), and its saved thinking clock may be one, so
/// it is folded again.
///
/// v146: #s1107 — a call with a `call-started` record carries how long it waited before it ran
/// (`ToolExecution::wait`, Hong's choice on #s1102), which the pages and the TUI note at a second
/// or more and `--json` carries as `wait_ms`. A v145 fold holds no wait, so it is folded again.
/// The call-starts held for calls whose results have not joined ride the stream from here
/// (`started`), since a resume can begin between a call-started and its call's record; a v145
/// stream carries none, and is refolded anyway.
///
/// v147: #s1114 — a Claude Code call whose session ended before its result was recorded
/// (`toolCallEnded` "end_unknown" beside `toolDenialKind` "interrupted", 2.1.352) reads Cancelled
/// with its timing unknown (`ToolExecution::stop_timing_unknown`) where it read Failed. A v146 fold
/// holds it Failed, so it is folded again.
///
/// v148: #s1125 — a Claude Code Bash command the client killed while it shut down
/// (`toolResultForClaude` the one string of its shutdown note, 2.1.352) reads Cancelled, its timing
/// known, where it read Failed. A v147 fold holds it Failed, so it is folded again.
///
/// v149: #s1138 (Hong's choice on #s1137) — a call naming a file the session created whole (a
/// Claude `Write` whose result was no error) carries it (`ToolUse::own_file`), from that call on,
/// and a page hands the file over; a record carries the committed paths (`created_files`). A v148
/// fold marks no call, so it is folded again.
///
/// v150: #s1152 — v148's shutdown note behind two line breaks, after the output the command printed
/// before it was killed (2.1.353), reads Cancelled too, where it read Failed. A v149 fold holds it
/// Failed, so it is folded again.
///
/// v151: #s1139 (Hong's choice on #s1160) — a call naming a file a Codex patch added carries it as
/// a Claude `Write`'s does. A v150 fold marks no Codex call, so it is folded again.
///
/// v152: #s1177 — several relayed messages from the person typed as one paste, each whole and
/// signed on its own, are each a `UserInbox` turn of theirs, where a v151 fold holds the whole paste
/// as one `UserText`, so it is folded again.
///
/// v153: #s1221, #s1222 — a background command's end is a `Block::TaskDelivery` holding the output
/// the client recorded beside its notice (Claude Code 2.1.356): in place of a sub-agent's
/// `TaskNotice` or a line between turns, and where a main session's mid-turn pickup folded to
/// nothing, as it did for a notice that ended a Yield's wait. A v152 fold holds none of them.
///
/// v154: #s1248 — such a command whose non-zero exit the client calls no failure ("completed (exit
/// code 1: No matches found)", 2.1.356) is a row that reads Completed, with its output under that
/// phrase. A v153 fold holds the notice's line alone, so it is folded again.
///
/// v155: #s1274 — an Antigravity command's result is read by the `exit_code` key agy 1.6.4 writes
/// on it, before its header sentence. A v154 fold holds Unknown with no exit code for one whose
/// header it did not recognise, so it is folded again.
///
/// v156: agent-metrics#s2875 — a Claude reply whose client tags the replies it copies (2.1.326 on)
/// and that carries no tag is the session's own, whatever session its `session_id` names, so a
/// session continued from another counts its own calls. A v155 stream's persisted deltas priced
/// them in neither session.
///
/// v157: #s1279 — the end of a command an Antigravity session ran in the background is a
/// `Block::TaskDelivery`: how it ended, its time and what it printed. A v156 fold holds none, and
/// its linker kept no list of the tasks still running.
///
/// v158: #s1337 — the notice an Antigravity client sends once a session goes on after the client went
/// away ends every command then running, each with a `Block::TaskDelivery`, and, where it says so,
/// every sub-agent's open round. A v157 fold holds neither.
///
/// v159: the files a person attached in the Qoder desktop app, which it lists in the prompt's text,
/// are attachments marked as given, and that list leaves the prompt's words. A `file` record whose
/// text is its `content` itself, as the Qoder client writes one, is an attachment where it was
/// nothing, and a file a compaction restored is never given. A v158 fold holds the old of each.
///
/// v160: #s1398 — a call a hook allowed at its permission prompt, in place of the person, says so
/// (`ToolExecution::allowed_by_hook`), which the pages and the TUI note beside its time and `--json`
/// carries as `allowed_by`. A v159 fold holds no such mark, so it is folded again.
///
/// v161: #s1397 — a Claude call the person refused at a permission prompt that showed a warning
/// (`toolDenialNote`) carries that warning (`ToolUse::prompt_warning`). A v160 fold holds the call
/// Declined and nothing of what the prompt said.
///
/// v162: #s1412 — a Claude `Agent` call whose result is an error, with no status word, is Failed,
/// where a v161 fold holds it Running for good.
///
/// v163: #s1410 — a hook's yes whose `reasonCode` begins `hook:PreToolUse`, is missing, empty
/// or no text marks no call. A v162 fold may hold such a mark, though no such record has been seen.
pub const FOLD_VERSION: u16 = 163;

impl Versions {
    /// This build's versions for a presentation whose output has no render parameters (the TUI).
    /// A presentation that has them passes its fingerprint as `flavor`.
    pub fn current(flavor: Option<u64>) -> Self {
        Self {
            format: FORMAT_VERSION,
            fold: FOLD_VERSION,
            flavor,
        }
    }
}

// ── the stream ────────────────────────────────────────────────────────────────────────────

/// Record 0 of the meta stream, written once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamHeader {
    /// CRC32 of the transcript's **first line** — identity, so a stream is never matched
    /// against a different file that happens to sit at the same path.
    pub anchor: u32,
    pub versions: Versions,
    /// The number the session's settled part is served under (#s1444), which a page keeps beside
    /// what it holds: a resume goes on under it. 0 until it is known. A stream from before it was
    /// kept has none, and every session was served as 1 then.
    #[serde(default = "every_session_s_epoch")]
    pub epoch: u64,
}

fn every_session_s_epoch() -> u64 {
    1
}

/// What must match for a cached stream to be reusable at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    pub format: u16,
    /// Fold-logic version: bump when block output changes, or a resume would splice blocks
    /// built by two different folds.
    pub fold: u16,
    /// HTML only: the render fingerprint (`FoldPolicy` + cwd + record schema). `None` for a
    /// presentation whose output has no such parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flavor: Option<u64>,
}

// ── the record ────────────────────────────────────────────────────────────────────────────

/// One committing drain's contribution. Every field is optional: **absent means no update**,
/// and the field's class fixes what an update *is*.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MetaRecord {
    // ── delta, counters: fold across records ──
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<u32>,
    /// Sub-agent lifecycle, **in order** — see [`AgentEvent`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentEvent>,
    /// Timestamps of the turns *this* drain stamped — normally one entry, not the running
    /// vector (that would be O(turns²) over a session).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_times: Vec<Option<EpochSeconds>>,
    /// How long each of those turns took (#257), aligned one-for-one with `user_times`. A turn's
    /// duration always arrives before the NEXT turn's head, so it is set before the turn it
    /// belongs to is committed, and the delta stays append-only like everything else here.
    /// `serde(default)` is what lets a cache written before #257 still load: it reads as no
    /// durations recorded, which is also what 19% of turns genuinely have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_durations: Vec<Option<u64>>,
    /// Frozen readings for the turns committed by this drain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_answers: Vec<Option<AnswerSpeed>>,
    /// Monotone answer counters between successive resume boundaries.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answer_totals: BTreeMap<Model, AnswerTotals>,
    /// Per-model token increments (#104). Summed per key on fold.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: BTreeMap<Model, TokenCounts>,
    /// Agent-specific **counters**; a repeated key ADDS. A gauge must never live here —
    /// summing it would be wrong live as well as cached.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, u64>,
    /// The task op-log — never the task list, which is a full snapshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_ops: Vec<TaskOp>,
    /// The ids of the relayed messages from the person this drain committed (#s272), so a
    /// resumed fold still takes a later copy of one as text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inbox_ids: Vec<String>,
    /// The ids of the agent-accounts notices this drain committed (#s754), so a resumed fold
    /// still takes a later copy of one as text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notice_ids: Vec<String>,
    /// The sessions that wrote to this one in this drain (#s355): each committed peer message's
    /// address and the name it arrived under, in order, so a resumed fold still names the
    /// recipient of a reply to one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peer_names: Vec<(String, String)>,
    /// The files the session created whole that this drain committed first (#s1138), absolute,
    /// in order, so a resumed fold still marks a later call naming one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created_files: Vec<String>,

    // ── delta, gauges: last present value wins ──
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<(EpochSeconds, EpochSeconds)>,
    /// Latest valid closed answer at the resume boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_answer: Option<LastAnswer>,
    /// Whether the open answer at this boundary started before the first turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded_open_answer: Option<bool>,
    /// The transcript ran with the agent's Bash sandbox on, as of this resume point (#s381);
    /// written when it changes. A stream from before it reads as off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_on: Option<bool>,
    /// The replies the safety classifier stopped that nothing had named as of this resume point
    /// (#s470: message id -> category), written whole when they change. A stream from before it
    /// reads as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<BTreeMap<String, Option<String>>>,
    /// The call-starts held for calls whose results had not joined as of this resume point
    /// (#s1107: call id -> its `call-started` time), written whole when they change. A stream
    /// from before it reads as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<BTreeMap<String, EpochSeconds>>,

    // ── resumption: presence IS the resume-point indicator ──
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume>,

    // ── an absolute materialized view as of this record, replacing every delta before it ──
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<MaterializedMeta>,
}

/// What a resume needs beyond the folded facts. Present iff the transcript admits a clean
/// partition at this drain (no line authored blocks on both sides of the frontier).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    /// Committed-block count after this drain. **Not** an index into the record vector — a
    /// multi-turn line commits several blocks under one record, so these jump.
    pub id: usize,
    /// The partition offset: bytes below it authored only committed blocks.
    pub replay_from: ByteOffset,
    /// The thinking clock's zero — a `Thinking`'s duration measures from the previous event
    /// line, so without this the first re-read line renders `None` where a cold fold gives
    /// `Some`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_ts: Option<EpochSeconds>,
    /// Stamps turns authored on the resume's first line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_ts: Option<EpochSeconds>,
    /// Agent-private physical→logical line state at `replay_from`. The engine stores and returns
    /// this opaque value without interpreting it; `Null` is the backward-compatible stateless
    /// default for adapters that need nothing.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub pre: Value,
    /// Agent-private metrics accumulator state at `replay_from`. This complements the shared
    /// materialized totals: cumulative formats need private baselines/model attribution too.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metrics_state: Value,
    /// [`window_at`] of `replay_from` as the transcript stood when this was written (#s1461), which a
    /// resume compares: a file can be written anew under the same first line. The persistence layer
    /// fills it, on the last resume point of each write. A record without one, as every record of a
    /// version before it, is resumed by the first line and the length alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u32>,
}

/// Sub-agent lifecycle. **One ordered list**, because order is load-bearing: for
/// `Spawned(X)`, `Finished(X)`, `Spawned(X)` in one record, block order yields
/// `[finished, running]` while "all spawns then all dones" yields `[finished, finished]`.
/// `SessionMeta` deliberately keeps duplicate ids, so that is reachable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AgentEvent {
    Spawned(Spawn),
    /// Clears **every** spawn with this id — `SessionMeta::push`'s linear scan. By id and not
    /// by ordinal: it can refer to a spawn appended many records earlier, and a delta has no
    /// view of the accumulated list.
    Finished(AgentId),
    /// A finished agent put back to work (#s912, [`Block::resumed_agents`]): sets **every**
    /// spawn with this id running again, as `SessionMeta::push` does, until a later `Finished`.
    Resumed(AgentId),
    /// A report that the agent is waiting on its own background work ([`AgentStatus::Waiting`],
    /// #s917): clears **every** spawn with this id as `Finished` does, and marks it waiting until
    /// its next `Finished`, `Waiting` or `Resumed` (#s929).
    Waiting(AgentId),
}

/// Everything known about one sub-agent at spawn time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spawn {
    /// The key a completion may arrive under, before `agent_id` exists.
    pub tool_use_id: String,
    /// Empty until the spawn's tool result lands.
    pub agent_id: AgentId,
    pub agent_type: String,
    pub description: String,
    /// A spawn can be born terminal (a synchronous `Task` returns done), so `running` is
    /// derived from this and any later `Finished` — never stored.
    pub status: AgentStatus,
}

// ── the materialized view ─────────────────────────────────────────────────────────────────

/// The fold of every record: what a reader reconstructs, and what a checkpoint stores.
///
/// **Iterative, not slice-at-once.** Unlike the committed `BV` vector — resident by definition,
/// being the committed index itself — records are consumed one at a time and never all held.
/// [`push`](Self::push) has no bound check: the *caller* stops at its aligned `n`, which is what
/// lets a metadata reader with no bound at all use the same type.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterializedMeta {
    /// Turns, tools and children — the header both frontends render.
    pub session_meta: SessionMeta,
    /// Spawn identity, under **both** keys per spawn (the id arrives late, and a completion
    /// names whichever the agent emitted).
    pub agent_ids: HashMap<String, (AgentId, String)>,
    pub user_times: Vec<Option<EpochSeconds>>,
    pub turn_durations: Vec<Option<u64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_answers: Vec<Option<AnswerSpeed>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answer_totals: BTreeMap<Model, AnswerTotals>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_answer: Option<LastAnswer>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub excluded_open_answer: bool,
    pub tokens: BTreeMap<Model, TokenCounts>,
    pub extra: BTreeMap<String, u64>,
    /// Ops **applied** as they arrive — carries the list and the unjoined creates, so
    /// `pending` is derived rather than persisted.
    pub tasks: TaskFold,
    pub cwd: String,
    pub span: Option<(EpochSeconds, EpochSeconds)>,
    /// The ids of the relayed messages from the person already committed (#s272).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub inbox_ids: std::collections::BTreeSet<String>,
    /// The ids of the agent-accounts notices already committed (#s754).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub notice_ids: std::collections::BTreeSet<String>,
    /// The committed senders by address (#s355), the latest name winning.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub peer_names: BTreeMap<String, String>,
    /// The files the session created whole, committed (#s1138).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub created_files: std::collections::BTreeSet<String>,
    /// The transcript ran with the agent's Bash sandbox on (#s381).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sandbox_on: bool,
    /// The stopped replies nothing has named yet (#s470).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<String, Option<String>>,
    /// The call-starts held for calls whose results have not joined yet (#s1107).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub started: BTreeMap<String, EpochSeconds>,
}

impl MaterializedMeta {
    /// Fold one record in.
    ///
    /// If `r.checkpoint` is `Some`, **adopt it and discard everything folded so far** — the
    /// checkpoint is the state *as of* this record, so its own delta fields are already
    /// included and must not be applied twice.
    pub fn push(&mut self, r: &MetaRecord) {
        if let Some(c) = &r.checkpoint {
            *self = c.clone();
            return;
        }
        self.push_delta(r);
    }

    /// Fold a record's **deltas only**, ignoring any checkpoint it carries.
    ///
    /// Separate from [`push`](Self::push) so a reader can compute what its running state *would*
    /// be at a checkpointed record and compare — the §6.6 validate-on-pass check, which is what
    /// turns "a resume equals a cold fold" from a property tests assert into one production
    /// verifies on every load.
    pub fn push_delta(&mut self, r: &MetaRecord) {
        // counters
        self.session_meta.turns += r.turns.unwrap_or(0) as usize;
        self.session_meta.tools += r.tools.unwrap_or(0) as usize;
        for e in &r.agents {
            match e {
                AgentEvent::Spawned(s) => {
                    if !s.agent_id.is_empty() {
                        self.session_meta.children.push(ChildMeta {
                            id: s.agent_id.clone(),
                            description: s.description.clone(),
                            agent_type: s.agent_type.clone(),
                            // A Spawn is a transcript-recorded spawn; workflow members reach
                            // the meta through `merged_children`, not through this event (#241).
                            phase: None,
                            running: !s.status.is_terminal(),
                            waiting: s.status == AgentStatus::Waiting,
                        });
                    }
                    for (k, id, ty) in spawn_keys(s) {
                        self.agent_ids.insert(k, (id, ty));
                    }
                }
                AgentEvent::Finished(id) | AgentEvent::Waiting(id) => {
                    let waiting = matches!(e, AgentEvent::Waiting(_));
                    for c in self
                        .session_meta
                        .children
                        .iter_mut()
                        .filter(|c| &c.id == id)
                    {
                        c.running = false;
                        c.waiting = waiting;
                    }
                }
                AgentEvent::Resumed(id) => {
                    for c in self
                        .session_meta
                        .children
                        .iter_mut()
                        .filter(|c| &c.id == id)
                    {
                        c.running = true;
                        c.waiting = false;
                    }
                }
            }
        }
        self.user_times.extend(r.user_times.iter().copied());
        self.turn_durations.extend(r.turn_durations.iter().copied());
        // An older record carries no durations at all; keep the two the same length so the
        // renderer can index either by turn ordinal.
        self.turn_durations.resize(self.user_times.len(), None);
        self.turn_answers.extend(r.turn_answers.iter().cloned());
        self.turn_answers.resize(self.user_times.len(), None);
        for (model, totals) in &r.answer_totals {
            self.answer_totals
                .entry(model.clone())
                .or_default()
                .add(*totals);
        }
        for (m, c) in &r.tokens {
            *self.tokens.entry(m.clone()).or_default() += *c;
        }
        for (k, n) in &r.extra {
            *self.extra.entry(k.clone()).or_default() += n;
        }
        self.inbox_ids.extend(r.inbox_ids.iter().cloned());
        self.notice_ids.extend(r.notice_ids.iter().cloned());
        for (addr, name) in &r.peer_names {
            self.peer_names.insert(addr.clone(), name.clone());
        }
        self.created_files.extend(r.created_files.iter().cloned());
        for op in &r.task_ops {
            self.tasks.apply_recorded(op);
        }
        // gauges
        if let Some(cwd) = &r.cwd {
            self.cwd = cwd.clone();
        }
        if let Some(s) = r.span {
            self.span = Some(s);
        }
        if let Some(last) = &r.last_answer {
            self.last_answer = Some(last.clone());
        }
        if let Some(excluded) = r.excluded_open_answer {
            self.excluded_open_answer = excluded;
        }
        if let Some(on) = r.sandbox_on {
            self.sandbox_on = on;
        }
        if let Some(refused) = &r.refused {
            self.refused = refused.clone();
        }
        if let Some(started) = &r.started {
            self.started = started.clone();
        }
    }
}

/// The `(key, agent_id, agent_type)` identity rows a spawn contributes.
///
/// The **single** definition of that mapping: the replayer's live map and the stream's
/// `Spawned` events both go through it, so they cannot drift. Two keys because the id is
/// discovered late — `tool_use_id` is known when the spawn folds, the real `agent_id` arrives
/// with the tool result, and a later completion may name either.
pub fn spawn_keys(s: &Spawn) -> Vec<(String, AgentId, String)> {
    let mut out = Vec::new();
    if !s.tool_use_id.is_empty() {
        out.push((
            s.tool_use_id.clone(),
            s.agent_id.clone(),
            s.agent_type.clone(),
        ));
    }
    if !s.agent_id.is_empty() {
        out.push((s.agent_id.clone(), s.agent_id.clone(), s.agent_type.clone()));
    }
    out
}

/// The identity rows a committed `Block` contributes — the block-side entry point, kept beside
/// [`spawn_keys`] so the two shapes cannot diverge.
pub fn agent_pairs(b: &Block) -> Vec<(String, AgentId, String)> {
    match b {
        Block::SubAgent(sa) => spawn_keys(&Spawn {
            tool_use_id: sa.tool_use_id.clone(),
            agent_id: sa.agent_id.clone(),
            agent_type: sa.agent_type.clone(),
            description: sa.description.clone(),
            status: sa.status,
        }),
        _ => Vec::new(),
    }
}

/// The files the session created whole that a committed `Block` names (#s1138), wherever a span
/// or a withdrawn reply holds the call: the block-side entry point for `created_files`.
pub fn own_files(b: &Block, out: &mut Vec<String>) {
    match b {
        Block::ToolUse {
            own_file: Some(p), ..
        } => out.push(p.clone()),
        Block::Thinking { tools, .. } => tools.iter().for_each(|t| own_files(t, out)),
        Block::Withdrawn { reply, .. } => reply.iter().for_each(|t| own_files(t, out)),
        _ => {}
    }
}

// ── CRC32 ─────────────────────────────────────────────────────────────────────────────────

/// CRC32 (IEEE), table-free.
///
/// Deliberately **not** a cryptographic digest: this detects *accidental* divergence — a
/// compaction, a truncation, a different file under the same name — never tampering, and it
/// could not be a trust boundary anyway, since anything able to rewrite the transcript can
/// rewrite the cache beside it. Measured 13× cheaper than sha256 over 64 KiB, and it keeps a
/// crypto dependency out of a crate that has three.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            // 0xEDB88320 is the reversed IEEE polynomial.
            crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

// ── alignment ─────────────────────────────────────────────────────────────────────────────

/// What a load recovered: the committed prefix it may keep, the meta folded to the same point,
/// and the resume payload to restart from.
#[derive(Clone, Debug)]
pub struct Aligned {
    /// How many committed blocks survive. The caller truncates its `BV` vector AND the store
    /// backing to this (I6) — orphaned bytes past it are read as garbage by a range-serving
    /// frontend.
    pub committed: usize,
    pub meta: MaterializedMeta,
    pub resume: Resume,
    /// How many records the fold consumed to get here, INCLUDING the resume record.
    ///
    /// The meta stream needs the same cut as the content stream (I6), and for the same reason:
    /// a resumed writer re-folds from `replay_from` and writes records for those commits again,
    /// so records past this point would be **counted twice** — once from the run that wrote
    /// them, once from the run that redid them. Blocks are unaffected (the content stream is
    /// cut), which is exactly why a block-only test cannot see it.
    pub records: usize,
}

/// Align a meta stream against a loaded committed count (#96 §6.2, I1).
///
/// **A pure function of two inputs** — no filesystem, no `BV` decoding — which is what lets the
/// crash cases be tested with hand-built vectors instead of by killing a writer at exactly the
/// right instant.
///
/// The `BV` vector's length is the sole authority; no committed count is persisted separately.
/// Records are folded in order and the last one whose resume payload the content stream
/// corroborates wins. **There is no positional correspondence between the two streams** (I2):
/// `finalize_completed` runs once per *line*, so a multi-turn line commits several blocks under
/// one record and `resume.id` jumps — the link is the id, never an index.
///
/// Returns `None` when no record qualifies: an empty or header-only stream, a torn tail below
/// the first resume point, or a content stream shorter than every recorded commit. The caller
/// then rebuilds cold.
pub fn align(records: &[MetaRecord], committed_len: usize) -> Result<Option<Aligned>, AlignError> {
    let mut mm = MaterializedMeta::default();
    let mut best: Option<Aligned> = None;
    for (folded, r) in records.iter().enumerate() {
        // Stop before folding a record whose commit the content stream cannot corroborate:
        // beyond this point the meta stream describes blocks that are not there.
        if let Some(res) = &r.resume {
            if res.id > committed_len {
                break;
            }
        }
        // §6.6 validate-on-pass: a checkpoint is an absolute claim about the state at its
        // record, so a reader that has folded its way here can check it instead of trusting
        // it. A disagreement means the stream is corrupt or writer and reader have drifted —
        // the false-accept class, which yields wrong output rather than a no-op, so the answer
        // is to reject the whole cache. Skipped for the FIRST record: a compacted stream opens
        // on a checkpoint with nothing before it to compare against.
        if let Some(c) = &r.checkpoint {
            if folded > 0 {
                let mut probe = mm.clone();
                probe.push_delta(r);
                if probe != *c {
                    return Err(AlignError::CheckpointMismatch);
                }
            }
        }
        mm.push(r);
        if let Some(res) = &r.resume {
            best = Some(Aligned {
                committed: res.id,
                meta: mm.clone(),
                resume: res.clone(),
                records: folded + 1,
            });
        }
    }
    Ok(best)
}

/// Why an otherwise-readable stream must be rejected outright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignError {
    /// A checkpoint disagreed with the state folded up to it (§6.6).
    CheckpointMismatch,
}

/// How many bytes below an offset the [`window_at`] CRC covers. Small enough to hash on
/// every admission, large enough that "the same offset in a different file" cannot collide by
/// luck on real transcripts.
pub const WINDOW_BYTES: u64 = 64 * 1024;

/// CRC32 of the (up to) [`WINDOW_BYTES`] ending at `offset` — the identity check a resume runs
/// before trusting bytes it is NOT going to re-read. A short file, or an offset below the window
/// size, hashes what is there; the caller's length check is what catches a truncated source.
///
/// Engine-level because both resumable folds need it: the durable cache's meta stream (which
/// re-exports it from `present`) and the metrics cursor (#14), which pairs it with an offset so
/// a periodic collector can prove the prefix it is skipping is the prefix it already folded.
pub fn window_at(src: &std::path::Path, offset: u64) -> std::io::Result<u32> {
    use std::io::{Read, Seek, SeekFrom};
    // The JSONL's bytes, a compressed rollout's decoded ones (#s383).
    let mut f = crate::source::open(src)?;
    let start = offset.saturating_sub(WINDOW_BYTES);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; (offset - start) as usize];
    let mut filled = 0;
    while filled < buf.len() {
        match f.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    buf.truncate(filled);
    Ok(crc32(&buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn(id: &str, tuid: &str, status: AgentStatus) -> Spawn {
        Spawn {
            tool_use_id: tuid.into(),
            agent_id: id.into(),
            agent_type: "general-purpose".into(),
            description: "child".into(),
            status,
        }
    }
    fn rec_agents(evs: Vec<AgentEvent>) -> MetaRecord {
        MetaRecord {
            agents: evs,
            ..Default::default()
        }
    }

    /// The known IEEE CRC32 of "123456789" — pins the hand-rolled implementation against the
    /// standard rather than against itself.
    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_ne!(crc32(b"a"), crc32(b"b"));
    }

    /// Counters fold; gauges replace. The distinction is the whole format.
    #[test]
    fn counters_fold_and_gauges_replace() {
        let mut mm = MaterializedMeta::default();
        for (turns, cwd) in [(1u32, "/a"), (2, "/b")] {
            mm.push(&MetaRecord {
                turns: Some(turns),
                tokens: BTreeMap::from([(
                    "m".to_string(),
                    TokenCounts {
                        output: 5,
                        ..Default::default()
                    },
                )]),
                extra: BTreeMap::from([("k".to_string(), 3)]),
                cwd: Some(cwd.into()),
                ..Default::default()
            });
        }
        assert_eq!(mm.session_meta.turns, 3, "counters add");
        assert_eq!(mm.tokens["m"].output, 10, "maps sum per key");
        assert_eq!(mm.extra["k"], 6, "a repeated extra key ADDS");
        assert_eq!(mm.cwd, "/b", "gauges take the last value");
    }

    /// Order within `agents` is load-bearing: a done between two spawns of the SAME id must
    /// not clear the later one. Two parallel lists would.
    #[test]
    fn agent_event_order_is_preserved() {
        let mut mm = MaterializedMeta::default();
        mm.push(&rec_agents(vec![
            AgentEvent::Spawned(spawn("a1", "t1", AgentStatus::Running)),
            AgentEvent::Finished("a1".into()),
            AgentEvent::Spawned(spawn("a1", "t2", AgentStatus::Running)),
        ]));
        let c = &mm.session_meta.children;
        assert_eq!(c.len(), 2, "duplicate ids are kept");
        assert!(!c[0].running, "the first was finished");
        assert!(c[1].running, "the second must NOT be");
    }

    /// `Finished` clears every match — `SessionMeta::push`'s linear scan, duplicates included.
    #[test]
    fn finished_clears_every_spawn_with_that_id() {
        let mut mm = MaterializedMeta::default();
        mm.push(&rec_agents(vec![
            AgentEvent::Spawned(spawn("a1", "t1", AgentStatus::Running)),
            AgentEvent::Spawned(spawn("a1", "t2", AgentStatus::Running)),
            AgentEvent::Finished("a1".into()),
        ]));
        assert!(mm.session_meta.children.iter().all(|c| !c.running));
    }

    /// #s912: `Resumed` sets every spawn with that id running again, and the next `Finished`
    /// ends them once more — `SessionMeta::push` over the blocks the events came from. Across two
    /// records, as a resume replays them, and with one that names no child (nothing happens).
    #[test]
    fn resumed_runs_every_spawn_with_that_id_until_the_next_finish() {
        let mut mm = MaterializedMeta::default();
        mm.push(&rec_agents(vec![
            AgentEvent::Spawned(spawn("a1", "t1", AgentStatus::AsyncLaunched)),
            AgentEvent::Spawned(spawn("a1", "t2", AgentStatus::Completed)),
            AgentEvent::Spawned(spawn("a2", "t3", AgentStatus::AsyncLaunched)),
            AgentEvent::Finished("a1".into()),
            AgentEvent::Finished("a2".into()),
        ]));
        mm.push(&rec_agents(vec![
            AgentEvent::Resumed("a1".into()),
            AgentEvent::Resumed("ghost".into()),
        ]));
        let running: Vec<bool> = mm.session_meta.children.iter().map(|c| c.running).collect();
        assert_eq!(running, [true, true, false], "a1 resumed, a2 not");
        mm.push(&rec_agents(vec![AgentEvent::Finished("a1".into())]));
        assert!(mm.session_meta.children.iter().all(|c| !c.running));
    }

    /// #s929: `Waiting` ends every spawn with that id as `Finished` does and marks it waiting;
    /// a resume clears the mark as it sets it running, a later `Waiting` sets it again, and a
    /// `Finished` clears it for good. It is never running and waiting at once. (That the header
    /// `SessionMeta::push` keeps agrees is the agents crate's `waiting_agents.rs`, from every resume
    /// point.)
    #[test]
    fn waiting_marks_every_spawn_with_that_id_until_its_next_report_or_a_resume() {
        let state = |mm: &MaterializedMeta| -> Vec<(bool, bool)> {
            mm.session_meta
                .children
                .iter()
                .map(|c| (c.running, c.waiting))
                .collect()
        };
        let mut mm = MaterializedMeta::default();
        mm.push(&rec_agents(vec![
            AgentEvent::Spawned(spawn("a1", "t1", AgentStatus::AsyncLaunched)),
            AgentEvent::Spawned(spawn("a1", "t2", AgentStatus::AsyncLaunched)),
            AgentEvent::Spawned(spawn("a2", "t3", AgentStatus::AsyncLaunched)),
            AgentEvent::Waiting("a1".into()),
            AgentEvent::Waiting("ghost".into()),
        ]));
        assert_eq!(
            state(&mm),
            [(false, true), (false, true), (true, false)],
            "both a1 spawns wait, a2 still runs"
        );
        mm.push(&rec_agents(vec![AgentEvent::Resumed("a1".into())]));
        assert_eq!(state(&mm), [(true, false), (true, false), (true, false)]);
        mm.push(&rec_agents(vec![
            AgentEvent::Waiting("a1".into()),
            AgentEvent::Finished("a2".into()),
        ]));
        assert_eq!(state(&mm), [(false, true), (false, true), (false, false)]);
        mm.push(&rec_agents(vec![AgentEvent::Finished("a1".into())]));
        assert_eq!(state(&mm), [(false, false), (false, false), (false, false)]);
        // A spawn the fold already holds waiting (its report back-patched onto it) is born so.
        let mut born = MaterializedMeta::default();
        born.push(&rec_agents(vec![AgentEvent::Spawned(spawn(
            "a3",
            "t4",
            AgentStatus::Waiting,
        ))]));
        assert_eq!(state(&born), [(false, true)]);
        // The record round-trips through the cache's encoding.
        let rec = rec_agents(vec![AgentEvent::Waiting("a1".into())]);
        let back: MetaRecord = serde_json::from_slice(&serde_json::to_vec(&rec).unwrap()).unwrap();
        assert_eq!(back, rec);
    }

    /// A spawn registers under BOTH keys, and one whose id has not arrived still registers
    /// under its tool_use_id — a completion may name either.
    #[test]
    fn spawn_registers_under_both_keys() {
        let mut mm = MaterializedMeta::default();
        mm.push(&rec_agents(vec![AgentEvent::Spawned(spawn(
            "a1",
            "t1",
            AgentStatus::Running,
        ))]));
        assert_eq!(mm.agent_ids.len(), 2);
        assert_eq!(mm.agent_ids["t1"].0, "a1");
        assert_eq!(mm.agent_ids["a1"].0, "a1");

        let mut mm2 = MaterializedMeta::default();
        mm2.push(&rec_agents(vec![AgentEvent::Spawned(spawn(
            "",
            "t9",
            AgentStatus::Running,
        ))]));
        assert_eq!(mm2.agent_ids.len(), 1, "no id yet, but still resolvable");
        assert!(mm2.session_meta.children.is_empty(), "not a child yet");
    }

    /// Build a turn-counting record with a resume payload at `id`.
    fn r(id: usize, turns: u32) -> MetaRecord {
        MetaRecord {
            turns: Some(turns),
            resume: Some(Resume {
                id,
                replay_from: id as u64 * 10,
                prev_ts: None,
                pending_ts: None,
                pre: Value::Null,
                metrics_state: Value::Null,
                window: None,
            }),
            ..Default::default()
        }
    }

    /// **I11.** A stream that BEGINS at a checkpointed record and the same stream replayed from
    /// the start must materialize identically — that is what makes compaction sound, and what
    /// lets a reader's work be bounded rather than O(records).
    #[test]
    fn a_compacted_stream_materializes_like_an_uncompacted_one() {
        let mut whole: Vec<MetaRecord> = (1..=6).map(|i| r(i, 1)).collect();
        // Checkpoint at record 4, carrying the state as of it (4 turns folded).
        let mut at4 = MaterializedMeta::default();
        for x in &whole[..4] {
            at4.push(x);
        }
        whole[3].checkpoint = Some(at4);

        let full = align(&whole, 6).unwrap().expect("resumes");
        let compacted = align(&whole[3..], 6).unwrap().expect("resumes");
        assert_eq!(
            full.meta, compacted.meta,
            "a compacted stream is the same view as the whole one"
        );
        assert_eq!(full.committed, compacted.committed);
        assert_eq!(full.resume, compacted.resume);
    }

    /// **Validate on pass** (§6.6). A checkpoint that disagrees with the state folded up to it
    /// means the stream is corrupt or writer and reader have drifted — the false-accept class,
    /// which yields wrong output rather than a no-op. Reject the whole cache.
    #[test]
    fn a_checkpoint_that_disagrees_rejects_the_stream() {
        let mut recs: Vec<MetaRecord> = (1..=5).map(|i| r(i, 1)).collect();
        let mut wrong = MaterializedMeta::default();
        wrong.session_meta.turns = 999; // not what folding 1..=4 yields
        recs[3].checkpoint = Some(wrong);
        assert!(
            matches!(align(&recs, 5), Err(AlignError::CheckpointMismatch)),
            "a disagreeing checkpoint must reject, not resume"
        );
    }

    /// A checkpoint that AGREES is adopted and the fold carries on — the ordinary path, which
    /// must not be collateral damage of the check above.
    #[test]
    fn a_matching_checkpoint_passes_and_the_fold_continues() {
        let mut recs: Vec<MetaRecord> = (1..=5).map(|i| r(i, 1)).collect();
        let mut at4 = MaterializedMeta::default();
        for x in &recs[..4] {
            at4.push(x);
        }
        recs[3].checkpoint = Some(at4);
        let a = align(&recs, 5).unwrap().expect("resumes");
        assert_eq!(a.meta.session_meta.turns, 5);
        assert_eq!(a.committed, 5);
    }

    /// The case §8's review found: a checkpoint as the LAST record must still be resumable —
    /// it rides a record that carries a resume payload, so the stream never holds complete
    /// state with no `replay_from` anywhere.
    #[test]
    fn a_trailing_checkpoint_is_still_a_resume_point() {
        let mut recs: Vec<MetaRecord> = (1..=3).map(|i| r(i, 1)).collect();
        let mut at3 = MaterializedMeta::default();
        for x in &recs[..3] {
            at3.push(x);
        }
        recs[2].checkpoint = Some(at3);
        let a = align(&recs, 3)
            .unwrap()
            .expect("a trailing checkpoint still resumes");
        assert_eq!(a.committed, 3);
        assert_eq!(a.resume.replay_from, 30);
        assert_eq!(a.meta.session_meta.turns, 3);
    }

    /// A checkpoint ABOVE what the content stream corroborates is never reached, so it can
    /// neither be adopted nor trip the mismatch check (I1: content is the authority).
    #[test]
    fn a_checkpoint_above_the_content_stream_is_ignored() {
        let mut recs: Vec<MetaRecord> = (1..=5).map(|i| r(i, 1)).collect();
        let mut wrong = MaterializedMeta::default();
        wrong.session_meta.turns = 999;
        recs[4].checkpoint = Some(wrong); // record 5, beyond a 3-block content stream
        let a = align(&recs, 3).unwrap().expect("resumes at 3");
        assert_eq!(a.committed, 3, "stopped where content stops");
    }

    /// A checkpoint REPLACES the fold so far — its own delta fields are already included in
    /// it, so applying both would double-count. This is what makes compaction sound.
    #[test]
    fn a_checkpoint_replaces_rather_than_adds() {
        let mut folded = MaterializedMeta::default();
        folded.push(&MetaRecord {
            turns: Some(7),
            ..Default::default()
        });

        let mut absolute = MaterializedMeta::default();
        absolute.push(&MetaRecord {
            turns: Some(7),
            ..Default::default()
        });

        // A record carrying that absolute state, plus the delta it already contains.
        let mut seeded = MaterializedMeta::default();
        seeded.push(&MetaRecord {
            turns: Some(7),
            checkpoint: Some(absolute),
            ..Default::default()
        });
        assert_eq!(seeded, folded, "adopt, not add — turns must be 7, never 14");
    }
}
