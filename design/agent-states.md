# #194 — Agent states: busy / wait / idle, observed, dumped locally

> **BUILT** (v1.77.0): engine `state` module (`derive_state`/`tail_pulse`/`StateEvent`),
> the liveness names upgrade, the `turn_ended`/`ends_with_question` adapter hooks, and
> the monitor's state pass writing `state/events.jsonl` + `state/current.json`.
> Originally a proposal studying `~/personal/claude-toolbox/notifications/` (the prior
> hook-based system); the study and rationale below are kept as written. Companion reading:
> `design/session-liveness-probe.md` (#99 — the verified process/attachment mechanisms
> this builds on) and `design/claude-monitor.md` (the scan cycle and R-rules it must
> respect).

## 1. The three states (the contract)

| State | Meaning | Reader's action |
|---|---|---|
| **busy** | More progress is coming WITHOUT user attention. | None — walk away. |
| **wait** | Blocked by a SIMPLE user action (a modal: permission, a question dialog, plan approval). One tap resumes progress. | Do the tap. |
| **idle** | All work finished — or the session needs human attention to UNBLOCK (turn ended with a question, process died mid-work, stalled). | Read the context, decide. |

The line between **wait** and **idle** is *modality*: wait means the agent is mid-turn
behind a dialog and one action resumes it; idle means the turn (or the process) is over
and whatever happens next starts with the human. A turn that ended with a prose question
is **idle** with context `question` — attention-needing, but not a modal block.

Every state carries **context** (§5) — the old system's `busy: Bash` idea, taken further.

## 2. What the old system taught (and where it broke)

The toolbox pipeline: Claude Code **hooks** write `/tmp/claude-status/<sid>.json`
transitions (`UserPromptSubmit→busy`, `PreToolUse→busy:<tool>`,
`Notification[permission_prompt]→waiting_permission`, `Stop→idle`), an **external
observer** launchd agent reconciles every 45s against the transcript tail
(`tail -400 | jq`: last assistant `stop_reason=end_turn` ⇒ waiting, else busy), and
fan-out layers (ntfy, iCloud, widgets) consume the files.

What it got right — and this proposal keeps:
- **The transcript is ground truth; hooks are hearsay.** Its own README concedes hooks
  drop events; the observer existed because the transcript never lies.
- **Local JSON files as the consumable seam.** CLI, menu bar, phone — all thin readers.
- **Sticky project identity + fresh branch** per event; dedup keyed on file signatures.

Why it broke, mapped to the user-reported failures:

1. **"Idle" vs "waiting for tools/sub-agents" indistinguishable.** Hooks know a tool
   STARTED (`PreToolUse`) but a missed `PostToolUse`/`Stop` leaves no way to ask "is
   anything still open?". The observer's `stop_reason` read sees only the last assistant
   line — a parent whose sub-agent is running looks identical to a parent that finished.
   *Root cause: no in-flight accounting.* The engine has it: `inflight_tool_in_tail`
   pairs `tool_use` ids with `tool_use_id` results across the tail (sub-agent spawns
   included — a running child's spawning tool is unresolved in the ROOT tail), for both
   Claude and Codex shapes.
2. **Stuck in busy.** Hook state with a missed `Stop` has no self-correction except the
   45s observer, and the observer's age fallback (`waiting_stale` after 900s) fires on
   working sessions too — the #82 lesson: during a long `cargo build`, the whole
   transcript tree sits untouched, so quiet ≠ done. *Root cause: state that is asserted,
   never re-derived.* Here, every state is re-DERIVED from observation each scan tick;
   there is nothing to get stuck.
3. **Waiting for input without AskUserQuestion** (the hard one). No hook fires for a
   prose question; `Notification[idle_prompt]` arrives ~60s late and was disabled as
   noise. The observer's `end_turn` catches "turn over" but cannot tell a completion
   report from a question. *Root cause: the signal is in the CONTENT, and the old reader
   had no parser.* The monitor has the real decoder.

## 3. What the monitor already owns (the unfair advantages)

All of these exist today; the state machine is mostly wiring:

- **The parser.** Bounded tail decode through the adapter seam — not `jq` guesses:
  pending `tool_use` vs joined results, `AskUserQuestion`/`ExitPlanMode` identified by
  `TranscriptAdapter::tool_is_interactive` (#21), tool failures by `is_error` (#23),
  `SubAgent` blocks with running/completed status, `QueueEvent` (a QUEUED user prompt —
  decisive below), compaction markers, task ops.
- **Liveness** (`core::liveness`, per the #99 probe doc): `latest_tree_activity`
  (tree-aware mtime including sub-agent files) and `inflight_tool_in_tail` (256 KiB
  window, lossy-decode on purpose — the #82 hardening).
- **Process attribution** (#99/#145/#146): which LIVE agent process drives which
  session — open-fd links for Codex, env/cwd + growth-proof for Claude-family
  (`ps eww`, `TMUX_PANE`), and the §3 capability matrix for whether input could even be
  injected. The monitor's scan rows already carry `growing` (with a one-minute hold
  against flapping) and terminal attachment.
- **The scan cycle.** A stat-walk over every store already runs per tick; cards already
  do bounded tail reads. R7 allows exactly this shape: bounded tails, never the block
  fold, on the index path.

## 4. The state machine

Per session, per scan tick, derive — never carry — the state from four signals:

| | Signal | Source | Cost |
|---|---|---|---|
| S1 | Growth: transcript tree grew since last tick | scan stat + `latest_tree_activity` | already paid |
| S2 | In-flight tools: unresolved calls in the tail, each with name + `tool_is_interactive` | extended `inflight_tool_in_tail` → `inflight_tools_in_tail() -> Vec<PendingTool>` | one 256 KiB read on changed/undecided sessions |
| S3 | Process: attributed agent process alive; does it have live CHILD processes (a tool executing) | existing attribution + one `ps` children query per tick for pending-tool sessions only | one `ps` per tick, batched |
| S4 | Tail semantics: last conversational record (real user vs assistant end-of-turn), final assistant text, queued prompts, last result's `is_error` | bounded tail decode (the card read, slightly widened) | bounded |

Decision procedure (first match wins):

```
1. process dead (no attributed live process)
     → idle    · context: exited          (+ "mid-work" if S2 pending — needs attention)
       (#s1296: nor is a session dead beside a second process of its folder that names no session and
       that started before it last wrote: it may be that process's, and so may any other such session of
       the folder. It is judged as the app's are, below)
       A process that CAN'T BE KNOWN is not dead (#s1282): the desktop app that wrote the session
       runs, has run since before the session's last record, and its processes serve all its sessions.
       The adapter names the app and says which client wrote a session: the app, a CLI, or not said.
       Rules 1b to 7 judge a session the app wrote by its files alone; "quiet" is then measured from
       the latest dated record of its transcript or its sub-agents', never from a file time. Where the
       transcript doesn't say who wrote it, rule 1 stands and an open call is not reported (never
       "mid-work"). With the app closed, or started after the last record, rule 1 stands
1b. (can't be known) S4 last record is the person's stop
     → idle    · context: exited
2. S2 has a pending INTERACTIVE tool (AskUserQuestion / ExitPlanMode / adapter-declared)
     → wait    · context: question | plan-approval   (+ the question text, first line)
2b. the CLIENT says it waits on the reader, outside the transcript (#s76: Claude Code 2.1.296
    keeps the pending call out of S2 until it resolves; it writes <claude home>/sessions/<pid>.json
    with status "waiting" and waitingFor "input needed" | "permission prompt")
     → wait    · context: question | permission | plan-approval (a permission prompt in plan mode)
2c. (can't be known) quiet for STALL_AFTER (10 min) with a call open, a prompt queued or the turn
    not ended
     → idle    · context: quiet, no detail   (#s1286, the owner's choice on #s1283: it may be working,
              stopped or stuck, and nobody can tell. The row says when it last wrote: "Last updated
              12 min ago". Never `stalled` or `exited-mid-work`, which ask for a person)
3. S4 shows a queued user prompt (QueueEvent unconsumed in tail)
     → busy    · context: queued-prompt   (the user already answered; progress resumes)
4. S1 grew within GROWING_HOLD (60s, the existing hysteresis)
     → busy    · context: tool:<name> if S2 pending, else subagents:<n> if running,
                 else thinking/streaming
                 (a call that only waits on the session's own background work, rule 5a, is named last:
                 any other pending call names the context, and alone it is background-work)
5. S2 has pending NON-interactive tools
     → if the agent process has live child processes → busy · context: tool:<name> running
       else after PERMISSION_QUIET (~20s of no growth)
            → wait · context: permission:<tool> (CONFIDENCE: inferred — see §6)
              (never for a process that can't be known: the guess rests on its children)
       (a call the client wrote as started is past its permission gate: busy, whatever its children,
       until it has been quiet for STALL_AFTER_SECS with no live child; then the stall rule judges it)
5a. S2 has only a call that waits on the session's OWN background work (#s1222: Claude Code's Yield,
    adapter-declared); rule 5 has judged every other pending call before it, as if it were not there
     → busy    · context: background-work, no detail   (#s1226: nobody has to act)
       … until the turn ends, or it has been quiet for BACKGROUND_WAIT_SECS (an hour) with no live
       child: its result is lost then, and the rules below judge the session. Never an inferred
       permission wait
6. S4 last record is an assistant END of turn (no pending tools, no running sub-agents)
     → idle    · context: question  if the final text is interrogative (§6),
                 error     if the last tool result before the end was is_error,
                 done      otherwise
7. S4 last record is a real user prompt, no growth yet
     → busy    · context: starting   (API call in flight)
       … but if it stays this way past STALL_AFTER (10 min) with no children
       → idle · context: stalled     (needs attention to unblock)
```

Rules the old system's failures dictate:

- **Nothing is sticky.** Every tick re-derives from the file + process; "stuck busy"
  requires a stuck DERIVATION, and rule 5's child-process check plus rule 1's process
  check bound every hang: a tool that runs for an hour stays busy (its child is alive —
  correct, the old `waiting_stale` false-positive); a tool whose process DIED goes idle
  with `exited mid-work`. Where neither check can be made (#s1282), rule 2c's ten quiet minutes
  bound it, so there a tool that runs for an hour without writing a line reads as `quiet` (#s1286).
- **Quiet ≠ done** (#82): rule 4's growth window never demotes past rules 5's pending
  accounting — a silent `cargo build` is busy via its live child even when the tree is
  untouched for ten minutes.
- **A queued prompt beats everything below it**: the user has already acted; showing
  wait/idle would send them back to a session that needs nothing.

### Hysteresis

State transitions publish only after the derivation is stable for one tick (except
into `wait`/`idle` from rule 1–2, which are immediate — they are the states someone is
waiting to hear about). A new STATE is stable once two ticks in a row give it, whatever
their reasons, and is published with the newer one: an agent that thinks, runs a tool and
thinks again is busy throughout, and the question it was asked before that is answered
(#s1233). A tick is a poll or a dialog read, so the two can be moments apart. A new reason inside the published state needs the same reason twice. The existing one-minute `growing` hold already absorbs the
model's think-pauses; `PERMISSION_QUIET` absorbs the pre-permission write burst.

## 5. The context payload (the "more context")

```json
{
  "v": 1,
  "ts": "2026-08-14T23:59:59Z",
  "sid": "82c4d0fd-…",
  "agent": "claude",
  "cwd": "/Users/hong/code/agent-metrics",
  "title": "Charge one API call once",
  "state": "wait",
  "prev": "busy",
  "reason": "question",
  "detail": "Should the ledger version include FOLD_VERSION?  (AskUserQuestion, 2 options)",
  "since": "2026-08-14T23:58:41Z",
  "attribution": { "pid": 81719, "tmux": "%3", "controllable": true },
  "extra": { "pending_tools": ["AskUserQuestion"], "subagents_running": 0 }
}
```

`detail` is the human line the old phone pushes wanted: the question's first line, the
pending tool + target, the final prose sentence for `idle·question`, the error text for
`idle·error`. `attribution` comes from the #99 probe and tells a consumer whether a
"jump to tmux pane" affordance is even possible — the safety boundary of §4 of the
probe doc still applies to anyone acting on it.

## 6. The two honest heuristics (flagged as such)

- **`wait · permission`** (rule 5): a pending non-interactive tool + no child process +
  quiet. Claude Code's permission dialog writes NOTHING to the transcript, so this is
  inference, not observation. The payload carries `"confidence": "inferred"`; consumers
  can render it softer. **Resolved (owner):** no CPU-delta hardening for now — an
  in-process MCP tool (never a child) may misread as `wait · permission` while it runs;
  the confidence flag is the mitigation, simplicity wins. Adapters declaring
  never-prompting tools stays available as a later refinement.
- **`idle · question`** (rule 6): interrogative-final-text detection — ends with `?`, or
  a last-paragraph match on offer/confirm shapes ("let me know", "shall I", "want me
  to", "which of"). Cheap, language-dependent (CJK question marks included), and
  honest: it only refines idle's CONTEXT, never flips busy/wait, so a miss costs a
  softer notification, not a wrong state. **Resolved (owner):** this IS an adapter
  hook from day one, in the #21 mold — a defaulted
  `TranscriptAdapter::ends_with_question(final_text)` whose default is the generic
  heuristic above; agents with distinctive turn-closing formats override.

## 7. The dump: files other tools consume

Everything lands under the monitor's own root (R5): `~/.cache/claude-monitor/state/`.

- **`events.jsonl`** — append-only state TRANSITIONS, one JSON object (§5 schema) per
  line. No heartbeats, no repeats: a session that stays busy for an hour writes
  nothing. Rotation: at 4 MiB rename to `events.jsonl.1` (one generation kept) —
  consumers that tail get a clean break, and a day of heavy multi-agent work measures
  in tens of KiB.
- **`current.json`** — the full snapshot `{ "scanned_at": …, "sessions": [ … ] }`,
  atomically replaced when anything changed, `scanned_at` refreshed every tick either
  way — the monitor's own heartbeat, so a consumer can tell "all quiet" from "monitor
  gone".

Consumers replace the ENTIRE hook stack of the old system: the desktop notifier, the
ntfy push, the SwiftBar plugin and the phone widget become `tail -f events.jsonl` (or
an `fswatch` one-liner) plus their existing render code — no hooks in
`~/.claude/settings.json`, no launchd observer, no per-session `/tmp` files, and every
agent the monitor understands (claude, codex, qoder, qoderwork) is covered by the same
stream, not just the one with hooks. `/api/fleet`-style aggregation across machines
stays out of scope here; monitor-fleet can proxy `current.json` later if wanted.

## 7.5 Where the code lives

The monitor owns the loop and the files; the general crates expose exactly four things,
split by the #21/#22/#23 rule — agent vocabulary behind the adapter seam, agent-free
machinery in the engine, OS probing never below the monitor:

| Piece | Crate | Shape |
|---|---|---|
| `AgentState`/`StateReason`/`StateSignals` + `derive_state()` (the §4 table, pure) + hysteresis constants | engine | new `state` module — unit-testable with no OS, no store; reusable by other consumers (e.g. agent-metrics over historical transcripts) |
| `StateEvent` (the §5 schema, serde) | engine | beside the vocabulary, so every consumer deserializes against the type the monitor serializes |
| `inflight_tools_in_tail(path) -> Vec<InflightTool{id, name}>` | core `liveness` | upgrade of the bool (which stays as a wrapper); the name rides the same field-level scan. The monitor joins names against the EXISTING `tool_is_interactive` (#21) |
| `tail_pulse(adapter, path) -> TailPulse` + defaulted `TranscriptAdapter::turn_ended(raw_line) -> Option<bool>` | engine (+ two one-field overrides in agents) | the generic pulse runs the adapter's own `line_preprocessor`/`decode_line` over a bounded tail — last-record kind, final text, queued prompts, `is_error` (#23) all fall out; only END-OF-TURN is agent vocabulary (Claude `stop_reason`, Codex `task_complete`), hence the hook. `None` default keeps third-party adapters compiling and degrades rule 6 to the growth/inflight signals |

Monitor-only, deliberately: growth clocks (already per-row), process attribution (#99's
`ps eww`/fd machinery in `index.rs` — machine-level, not transcript-level), the rule-5
children probe (pure `ps`), hysteresis STAGING (state held across ticks is scan-loop
state), and all writing (append, rotation, `current.json` atomicity). Net new code in
the `agents` crate: the two `turn_ended` overrides — the seam audit stays happy.

## 8. What this deliberately is not

- **Not a supervisor** (§7 of the monitor doc): it never starts, stops, or nudges a
  session. `wait` is a fact, not a trigger.
- **Not hook-based**: zero writes into agent configs; sessions on this machine are
  covered the moment they write a transcript.
- **Not an injection surface**: `attribution.controllable` reports the §3 capability;
  acting on it is a different feature behind the §4 safety boundary.

## 9. Open questions

1. ~~In-process MCP tools and the CPU-delta hardening~~ — **resolved: skip it** (§6);
   the confidence flag carries the ambiguity.
2. ~~Should `idle · question` be an adapter hook~~ — **resolved: yes** (§6), shipped as
   a defaulted `ends_with_question` with the generic heuristic as the default body.
3. Event retention: is one 4 MiB generation enough, or should events also fold into a
   daily file for history? (The consumer that wants history can also just keep its own.)
4. Codex parity: rules 2 and 5 need Codex's interactive-tool vocabulary (none declared
   today — #21 left it `false`) and its permission model mapped; until then Codex
   sessions get busy/idle with full fidelity and `wait` only via queued-prompt absence.

## 10. The three buckets a reader filters by (#202)

The owner asked what "needs attention" means, having seen the app shell's count read 0 for
days. The answer is a partition of §1's vocabulary, written once in
`claude-replay-html/src/html/shared/state-labels.js` (`REASON_BUCKETS`, `sessionBucket`) and
held to the Rust enum by the monitor's `every_tracker_reason_has_a_label` test — every row is
in exactly one bucket, keyed by the reason it displays:

| Bucket | Tracker vocabulary | Reader's action |
|---|---|---|
| **active** | busy: `thinking`, `tool`, `background-work`, `starting`, `queued-prompt` | None. |
| **blocked** (= needs attention) | a `wait` state — `permission`, `question`, `plan-approval` — or an idle reason that cut the agent's work short: `ended-question`, `error`, `failed`, `stalled`, `exited-mid-work` | Act: answer, grant, approve, read the failure. |
| **idle** | `done` (the turn ended with an answer), `exited` (no process), `quiet` (an unfinished turn that stopped writing, and nobody can tell whether it runs) | Nothing owed. |

**`failed` vs `error` (#249).** Two failures that mean different things, so they are two
reasons and two words. `error` is a turn that ran a TOOL that failed and then ended anyway —
"Tool failed". `failed` is a turn that DIED: the API errored, or the agent reported the turn
itself failed, and it stopped there — "Turn failed". The distinction matters because before it
existed there was no signal for the second at all: `last_tool_error` reads a failed tool result,
an API error is not one, and the verdict fell through to `done`. A session that had been killed
mid-work reported that it had finished cleanly, in the IDLE bucket. Measured over 50 real
sessions on 2026-09-19: 21 contain an API-error message and 2 END on one. The carrier is
`Message::SystemNote`'s `NoteKind` — the notes all render through one path and read as one blob
of injected text, so anything that must treat one differently needs the kind rather than a guess
at its wording. Codex's `task_complete`-with-error takes the same kind and so gets the same
verdict.

Note the kind rides the MESSAGE layer, which is the streaming path's; `parse_main` builds
`Block::ToolResult` directly and both paths still produce the same block, which is why the
equivalence pin stays green. It also means the RENDERER cannot yet tell one note from another —
that wants a block-level carrier, and is the #236 follow-up rather than this.

`needsPerson(row)` is `sessionBucket(row) === "blocked"` and nothing else; the app shell's
attention count is the number of blocked rows that are not hidden, and both of its tooltips
(the nav button's and the collapsed rail's) show `BLOCKED_SUMMARY`, the predicate in words.

**What the 0 meant.** Measured on the owner's own tracker files (counts only) on 2026-09-13:
the snapshot held 123 sessions — 112 `idle · exited`, 10 `idle · done`, 1 `busy · thinking` —
so the count was 0 because no session was blocked; the ten that had just finished a turn were
idle by the table above, their agents waiting for the next prompt, which is the reader's move
and not the agent's need (`denoteState` marks such a row "New result" until it is opened). The
event log over the three days before held 81 blocked transitions (41 `ended-question`, 31
`stalled`, 9 `wait · question`) among 5 317, so the count is non-zero regularly and briefly:
a blocked session stays blocked only until the owner answers it. The count was correct; the
words around it were not, and a session that finished its turn is not in it by design.

**Held by** `the_app_shell_counts_the_blocked_sessions` (browser_follow.rs, port 2916): a
hermetic world with one session per state — a pending AskUserQuestion under a live agent
process (`wait · question`), a turn ended with a question under a live process
(`idle · ended-question`), an open Bash call with no process (`idle · exited-mid-work`), a
finished session (`idle · exited`), a growing one under a live process (`busy`); the "live
process" is a shell whose argv[0] is `claude` and whose argv carries the session id, which is
what the probe's `link` rule 1 keys on. The count reads 3, the attention filter shows exactly
those three rows, and the tooltip is the predicate's own sentence. The node contract's #202
block holds the partition (every reason in exactly one bucket, blocked = the wait reasons and
the cut-short idles, idle = `done` and `exited`) and the tree's bucket filter.


**The filter's three checkboxes are a COVER of the rows, not the partition above** (owner,
2026-09-13): *Active recently* is any activity in the last six hours (`activityTs` within
`RECENT_SECS` = 6 × 3600; an hour until #s253, the owner: "make it 6 hours", after an idle
session an hour and five minutes old dropped out of view) and every session busy now; *Blocked* is `needsPerson`; *Idle* is
neither. A fresh wait is in two of them by design — the owner's "Active recently" is everything
with recent activity, a blocked session among them — so unchecking Blocked alone
changes nothing while Active recently still covers those rows, and Blocked alone is the old
attention filter. `sessionFilterBuckets(row, now)` in the shared table is the one definition;
the state partition (`sessionBucket`) stays for the chip and the table above.

**The control** (the owner's design, 2026-09-12, reshaped 2026-09-13): a filter glyph in the
sidebar's head-actions row — between *Expand every group* and the sidebar collapse, an
`iconbtn` like its neighbours, lit while the set leaves a bucket out — opening a sheet under
the sidebar's head in the shared popover chrome with those three checkboxes and *Include
hidden*, a count beside each (the buckets' over the rows in view, the hidden count for Include
hidden); *Everything* in the sheet's head checks the three and leaves Include hidden alone (there
is no All checkbox). The set is `indexState.buckets`, remembered (`am-prod-session-filter`) like the other
view choices and starting as *Active recently* and *Blocked* — the owner's default, so an idle
session is out of the tree until Idle is checked or Everything pressed; every bucket is no
filter; the set is never empty (unchecking the last bucket puts every bucket back). The demo's
*Needs attention* button and the *Show Hidden* control are gone — the sheet's Blocked and Include
hidden checkboxes are those two by name — and the collapsed rail's bell with them; the rail gets
a filter glyph that opens the sidebar and the sheet. Include hidden stays a view state, as on the
classic page, whose All / Active / Idle pills on the legacy `state` are untouched — the reference
is not changed by the shell that is held to it. Held by
`the_app_shell_filters_the_sessions_by_bucket` (port 2917) against the bucket world with its
clock set minutes ago: the order of the head-actions buttons, the two controls gone, no All,
the counts (recent 4 / blocked 3 / idle 1 over five rows), the overlap, the never-empty rule,
the reload, Everything beside a hidden row, Include hidden, Escape;
`the_app_shell_counts_the_blocked_sessions` (2916) for the Blocked count and Blocked alone;
`the_app_shell_include_hidden_reads_as_a_checked_box` (#163's claim, moved) for the checkbox's
paint; and the node contract's pins on the wiring.
