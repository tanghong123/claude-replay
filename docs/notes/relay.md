# agent-monitor relay

How a message from a session on another account is typed into one of this Mac's sessions. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**`agent-monitor relay` types a message from another session into one of this Mac's** (#s819):
Aries and the box stewards reach an agent on another Claude account by ssh to its Mac, running
`agent-monitor relay --to NAME --from-name … --from-box … --id … --task … --note … --reply …
[--wait S]` there with the body on stdin; agent-monitor never writes across hosts. The session is
the one live Claude whose own process record (believed by pid and start, as `claude_registry`
believes it) gives that `name`, its `nameSource` not `derived` (measured for #s819: a name set by
the person says `user`); none or two fail, and so does a pane linked to another process of the
session than the one whose record gave the name (the session resumed in a second pane). A helper's
record names no session (#s937): Claude Code's pre-warmed `claude bg-spare` starts in the pane's
environment and gives the pane's name under a session of its own, and on diablo it made a relay to
that pane fail as "2 live sessions are named …" while Hong's answer waited. A lookup
whose scan gave up on a probe (`ps` or `lsof` over its 15 s, counted by `probes_given_up`) waits
instead where no session by the name or a pane refusal is what it found, since what it did not see
may be there (a box under load once read "no live session named" for one that was); two by the
name, or the name given in another pane, were seen and keep their answers (`cut_refusal`). Then the
page's own pane decision (`Index::resolve_named_pane`, the same as `resolve_pane_send`), but NOT
its grant (#s823, the owner's choice on s822: "No grant for the relay: it types as the Mac own user
could"; one switch, `relay::RELAY_REQUIRES_PANE_GRANT`, off, while the page's send and its dialog
answers still ask the grant), and the page's herdr or tmux send with `TypeHooks`: at the transport's last look the agent must be idle,
its record's `status` re-read as `idle` or `shell` (measured for #s819 over 18 sessions on
2026-12-03: `shell` is a turn that ended with background shells running, and herdr read each such
pane `done` or `idle`; `busy` read `working`), and in a herdr pane herdr's `idle` or `done`; or it
must stand at its prompt beside a background helper (aries#s8007, below). A tmux
pane in copy mode is left alone, since someone may be reading its scrollback: the relay waits
(`the pane is in copy mode`) and never runs `copy-mode -q`, which the page's send still does
(`TypeHooks::leave_copy_mode`). The message is one envelope, `<relayed-session-message from-name
from-box to via id task note reply>`, its attributes escaped, its body at most 2,000 characters
with every control character but a newline gone and the `<` of the envelope's own tag, opening or
closing, in any case, written `&lt;` (every other `<` as sent), typed as ONE bracketed paste
(herdr: the markers put on after `herdr_text`; tmux: `paste-buffer -p` from a buffer of the send's
own, `agent-monitor-send-<pid>-<n>`, deleted on every path that does not paste it, since a tmux
buffer is the server's and two sends sharing a name could paste each other's text; the page's send
too). Nothing clears a draft, answers a dialog or presses Esc. stdout is ONE line, `delivered` (0),
`waiting:` (75), `failed:` (1) or `unknown:` (4, typed but its `id=\"…\"` not seen in the
transcript's appended bytes within 15 s); a usage error exits 2. After the first byte a HOLD (no
draft showed, so no Enter) is `failed: typed and left in the input, not sent`; a step that FAILED
(the Enter erroring or timing out, a socket error after the paste) may have landed, so the
transcript decides between `delivered` and `unknown` (`after_typing`). Each relay is kept in
`<state dir>/relayed.jsonl` under a lock, keyed by from-box, from-name and id, written before the
first byte (the hook `before_first_byte`, on a herdr server already connected to) and then with
what it came to, so a repeat types nothing and answers from the record, or, where that leaves it
open, from the transcript (**A repeat of a relay that was killed**, below). The ledger fails closed: a
file that cannot be read or is not UTF-8, or a line that does not parse but names the id, answers
`failed` and types nothing; a last line cut short gets its newline before the next record. An id is
forgotten 30 days after its last record (#s1203, `Ledger::trim`), and the same id is then typed as a
new one, unless a line that can't be read still names it: that line stays, so the id answers `failed`
from then on. A relay's last record looks at the ledger's first line (the first not from the future,
which a clock once ahead leaves), and once that is 31 days old and at least 500 ids can go
(`TRIM_LEAST`: a full ledger on a quiet Mac would else be written at every relay) it is written again
with each id's last line, the newest 15,000 ids whatever their age (a clock that jumps ahead can't
empty it: about the 7 days agent mail keeps a wake id, at its estimate) and every line that can't be
read, then renamed over the old one, which stays, with nothing left beside it, if any of that fails. A
per-pane lock holds from the last look through the proof, waited for at most 60 s (then `waiting:
another relay is typing into this pane`). Its index is Claude-only and `without_writes`: no cost
ledger, no agent-state pass, no `started-by.json`, and no root claim beside the live monitor. Over ssh
PATH is `/usr/bin:/bin:…`, where herdr and tmux are not, so a missing one fails by name;
callers run it through a login shell or with `/opt/homebrew/bin` on PATH. Known, so a caller bounds
its own retries: a probe that keeps going over its time, a herdr hold before the first byte (a
draft, a dialog, herdr busy) and a record whose status cannot be read (`waiting: the agent is
unknown`) all answer `waiting` however long they last, the safe side, since nothing was typed. The
cases: `the_envelope_escapes_its_attributes_and_cannot_be_closed_by_its_body`,
`a_body_cannot_open_or_close_the_envelope_and_keeps_its_other_angles`,
`the_agent_is_typed_to_only_while_idle`, `the_grant_switch_asks_the_grant_only_while_on`,
`the_ledger_answers_a_repeat_from_the_last_record_of_its_key`,
`the_ledger_fails_closed_and_mends_a_cut_line`,
`the_ledger_forgets_an_id_thirty_days_after_its_last_record`,
`a_clock_ahead_leaves_the_newest_ids_in_the_ledger`,
`a_first_record_from_the_future_does_not_stop_the_trim`,
`a_ledger_that_cannot_be_replaced_leaves_no_file_beside_it`,
`a_relay_that_ends_trims_the_ledger_or_leaves_it_whole`,
`a_failure_after_the_first_byte_is_proven_by_the_transcript`,
`a_relay_waits_a_bounded_time_for_another_relay_into_its_pane`,
`a_named_session_types_only_into_the_pane_of_the_process_that_gave_the_name`,
`a_cut_scan_waits_only_where_a_missing_source_could_explain_the_refusal`,
`each_tmux_send_has_its_own_buffer_and_drops_it_unpasted`,
`a_relay_leaves_a_pane_in_copy_mode_alone_and_waits`,
`herdr_send_hooks_gate_the_last_look_and_bracket_the_paste`,
`an_index_without_writes_leaves_the_cache_root_as_it_was`, and in `tests/relay.rs` the real binary
in a bare environment, a stand-in herdr on PATH, and a copy of `bash` named `claude`, waiting in
`read` on a FIFO (a copy of a multi-call coreutils' `sleep` refuses a new name), under one named
`herdr`, each signed ad hoc on macOS: `a_relay_to_an_idle_session_is_delivered_once`,
`a_relay_waits_for_a_busy_agent_and_a_draft`, `a_relay_not_seen_in_the_transcript_is_unknown`
(no case grants a pane).

**A session at its prompt beside a background helper is typed to** (aries#s8007). While a helper (the
Agent tool, in the background) runs, a session standing at its empty prompt reads `busy` in its record
and `working` in herdr (sometimes `done`), and a message waited for hours. `idle_verdict` takes a third
fact, `at_prompt`: with it the record's `busy` and herdr's `working` pass, and nothing else changes; no
refusal's words moved. It is asked only where the record reads `busy` or herdr `working`, only of a
Claude session, and it takes both of:
- **The transcript** (`liveness::turn_ended_beside_helpers`): the tail ends with a whole line; its last
  main-chain `turn_duration` counts `pendingBackgroundAgentCount` of 1 or more; and every main-chain line
  after it is one the client writes with no turn running (`WRITTEN_AT_THE_PROMPT`, a `system`
  `informational` or `bridge_status`, queued messages all taken out again). A prompt or a reply, a
  dequeued message, a compaction, a type not on the list or a line that doesn't parse is false.
- **The screen** (`control::claude_prompt_stands`, the last look's in herdr, one captured then in tmux):
  an input box; no `esc to interrupt` in or below it; no spinner line above it (a frame at column 0 and
  `…`, `●` under reduced motion); not a helper's box (`Message @<helper>…`); and, as positive proof of
  the session's own view, `main`'s row filled in the list below the box (`⏺ main`, `●` off macOS, `❯`
  before it in a focused list; a helper's view shows `◯ main`). Seeing no sign of a turn proves nothing of
  a layout nobody measured. The transcript can't stand alone: a compaction writes nothing until it ends.

Every other guard is as it was: a draft, no box, a dialog, a client wait, copy mode, the foreground.

Measured on 2027-01-01, client 2.1.358 and herdr 0.9.5, on scratch sessions in private tmux and
herdr servers (manual and bypass modes, 40 to 160 columns, reduced motion):
- At the prompt with one or two helpers: record `busy`, herdr `working`; above the box
  `✻ Waiting for 1 background agent to finish` (no `…`); no `esc to interrupt`.
- A running turn, a foreground tool and `/compact`: a spinner above the box (`✽ Boondoggling… (5s · ↓ 87
  tokens)`, `● Effecting…` under reduced motion) and `esc to interrupt` in the footer. At 40 columns the
  footer is cut to `esc to i…`, and with the agent list focused it is replaced: the spinner alone shows
  the turn.
- A helper's view (opened from the list below the box): what is typed goes to the helper. Once that
  helper ends while another runs, the screen has no spinner, and record, herdr and transcript all read as
  at the prompt: only `Message @<helper>…` and `◯ main` say otherwise.
- The list below the box, under a one-line status line: `⏺ main` stands in every pane of 16 rows or more
  (40 to 194 columns, manual and bypass modes, one and two helpers; at 16 and 17 rows the helpers' rows
  are cut and `main` stays). At 15 rows and fewer no list is drawn at all (measured at 104 columns).
- The agent list focused, the session's own view shown: a paste returns to the input, and Enter submits
  to the session.
- A helper that ends between the last look and the Enter starts a turn, and the message is queued. Its
  `queue-operation` `enqueue` line holds the text, the whole of a long paste the box shows folded
  (`[Pasted text #1 +7 lines]`), so the proof still finds the id: `delivered`.

**What still reads busy**, and so waits: a turn that ended with no `turn_duration` (interrupted, for
one); after a local command or a compaction, until the next turn ends; background work that no
`pendingBackgroundAgentCount` counts; a pause whose lines outgrow the tail the transcript is read
from (256 KiB, `INFLIGHT_TAIL_BYTES`: measured over 47 transcripts, 2 of 3,505 pauses with a helper
pending), so that the `turn_duration` lies before it; a screen whose list below the box is cut off or
absent (a pane of 15 rows or fewer under a one-line status line, or a layout that draws it otherwise);
a session of another agent. An idle or `shell`
record needs none of this, so it is typed to as before, a finished helper's view still shown
included.

**The ledger marks a delivery made this way** (aries#s8007, Aries' condition on the loosening): where
the last look passed only by these two witnesses (a record `busy`, or herdr `working`, that would else
have waited), every line of that relay carries `"besideHelper": true`, from the `typing` line written
before the first byte, so one that ends `unknown` or `failed`, or whose relay dies, is counted too.
No other line has the key, and nothing else in a line or an answer changes. To count them on a Mac, as
far back as its ledger still remembers:

```
jq -rR 'fromjson? | select(.besideHelper) | [.fromBox, .fromName, .id] | @tsv' <state dir>/relayed.jsonl | sort -u | wc -l
```

An id's last line says how it ended.

The cases: `the_agent_is_typed_to_only_while_idle` (the whole table, with and without `at_prompt`),
`a_turn_ended_beside_a_helper_is_read_from_the_tail` (in core's `liveness.rs`),
`a_claude_prompt_stands_only_with_no_turn_running_and_its_own_view_shown`,
`a_claude_prompt_stands_in_a_tmux_capture`, and in `tests/relay.rs`
`a_relay_is_typed_at_the_prompt_beside_a_background_helper`,
`a_relay_beside_a_background_helper_needs_the_list_s_main_row`,
`a_relay_waits_for_a_turn_running_beside_a_background_helper`,
`a_relay_queued_as_its_helper_finishes_is_delivered`,
`a_relay_typed_beside_a_background_helper_is_marked_in_the_ledger`,
`a_relay_to_a_session_with_a_background_shell_alone_is_delivered` and
`a_relay_beside_a_background_helper_keeps_every_other_guard`.

**Agent mail relies on the relay as it is** (#s1202, the answer of the relay's maintainer to aries#s3485).
Its daemon will wake an agent through `agent-monitor relay` on that agent's own Mac (step 11 of its design,
not built yet), and keeps copies of these rules: the answers' first words and reasons and their exit
statuses; a repeat known by from-box, from-name and id together, never by `--to`, and answered from the
first one's record; an id's 64 characters and which ones it may hold (`id_ok`); what `clean_body` drops and
what `escape_tags` writes; and the 2,000 characters, counted after the first and before the second. Before
you change any of them, say so on agent mail's own task, aries#s1645. Two have changed since: an id is
forgotten 30 days after its last record (#s1203, above; the 30 days are such a rule too), and where a repeat said `unknown` and the message is
in the transcript, it now says `delivered: already, at <time>` (#s1215, below).

**Aries reads `relayed.jsonl`** (aries#s5905, on its main since 2026-12-30). Its facts job looks there on each
Mac for the id of every relayed message a session got, and a message whose id has no line looks made up. So
each line keeps its `id`, `sid`, `fromName` and `at`, and an id's first line (`typing`) is written before
the message is typed. Forgetting an id 30 days after its last record is no trouble there: that job looks
at the last 48 hours. A change to any of this names aries#s5905 and is told to Aries before it ships.
The added `besideHelper` (above, aries#s8007) changes none of them: that job passes over it.

**A repeat of a relay that was killed** (#s1215). A relay killed between its two records leaves the
first, `typing`, and the message may be with the agent, unsent in its input, or nowhere. A repeat of an
id whose record says `typing` or `unknown` looks for the message in the transcript the record's `sid`
names, and only in that one (a session that went on under a new id is not followed). It types nothing.
- **Found:** it keeps a `delivered` record (the last one again, with its new status) and answers
  `delivered: already, at <time>`, exit 0, as any repeat of a delivered id. The next one answers from
  that record.
- **Not found**, or the transcript is gone or can't be read: `unknown: typed before at <time>, not seen
  to start`, exit 4, as before this rule. Stderr adds one line, `agent-monitor relay: the text may still
  stand unsent in the session's input`. Nothing clears such text: while it stands there, the next message
  to the session waits on it (`waiting: the session's input holds an unsent draft`) until someone sends
  or clears it.
- **A `failed` record stays `failed`,** whatever the transcript shows.

Found means the message itself, not a mention of it (`arrived_in`):
- The line is one the fold makes the sender's turn: a typed prompt or a queued one's pickup that is
  wholly the envelope, plain or in the client's paste wrapper (`claude_relay::message_in_record`, the
  reader of `messages-from-others.md`). An agent's text, a tool's output, a sub-agent's prompt and a
  prompt with words around the envelope are not.
- Its id, `from-box` and `from-name` are the key's.
- Its time is the record's `at` or later, to the second: one from before the typing is not this relay's.
  No offset is kept: the time holds for a transcript written again since, and for a record from before
  this rule.
- A message still in the client's queue has not arrived: the person may take it back, or the session end
  first. It answers `unknown` until its pickup or its turn is there.

It reads at most the last 256 MB, a line at a time, and parses only the lines that hold the id. A last
line cut short is not read, so a repeat a moment later may find it. The ledger's lock is not held while it
reads. It is taken again to write, and the last record read again under it: of two repeats at once one
writes, and a relay that settled its own record meanwhile keeps its answer. The first run looks too before
its last record (`Ledger::finish`): a `delivered` that a repeat kept during its proof stands, and it answers
`delivered`. A relay that meets the id's
record only at its first byte (another one typed it while this one waited) answers the same way. The
first run's own proof is looser: any appended line that holds ` id="…"` is enough for it, a queued
message's too.

The cases, in `tests/relay.rs`, where the stand-in herdr or its server kills the relay at the point named:
`a_relay_killed_after_its_enter_is_delivered_when_asked_again`,
`a_relay_killed_before_its_enter_stays_unknown_and_types_nothing`,
`a_message_only_mentioned_or_another_senders_is_not_delivered`,
`a_message_in_another_sessions_transcript_is_not_delivered`,
`a_message_still_queued_is_unknown_until_it_is_picked_up`,
`a_transcript_that_cannot_be_read_leaves_the_relay_unknown`,
`a_failed_relay_stays_failed_whatever_the_transcript_shows`,
`two_repeats_at_once_settle_a_killed_relay_once`,
`a_relay_that_ends_after_its_repeat_lets_the_delivered_stand`,
`a_relay_that_meets_a_killed_ones_record_as_it_types_is_a_repeat`; and beside the code,
`a_repeat_looks_only_for_an_open_record_and_holds_no_lock_as_it_does`,
`a_repeat_finds_its_record_whenever_a_trim_ran`,
`a_relays_last_record_lets_a_delivered_one_stand`,
`a_message_is_looked_for_in_the_look_back_and_since_the_typing` and
`a_transcript_line_records_a_relays_message_only_as_a_prompt`.

**A lock just let go can be held for a moment more** (#s1453). A child process has a copy of every open file
from its fork to its exec, a lock's file too, and the lock is free only once the last copy is closed. The
tests of one binary start children all the time, so one that asked with `try_lock` right after a lock was let
go failed now and then. Such a test asks as the relay does, within a time limit
(`a_child_not_yet_running_holds_a_lock_let_go` holds a child still between the two). A relay by itself hardly
meets it: it waits for each child it starts to be running before it goes on, the ledger's lock is waited for,
and a pane's for 60 s, so the most a person could see is a relay that starts some milliseconds later.
