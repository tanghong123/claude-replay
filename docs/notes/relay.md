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
pane `done` or `idle`; `busy` read `working`), and in a herdr pane herdr's `idle` or `done`. A tmux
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
what it came to, so a repeat types nothing and answers from the record. The ledger fails closed: a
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

**Agent mail relies on the relay as it is** (#s1202, the answer of the relay's maintainer to aries#s3485).
Its daemon will wake an agent through `agent-monitor relay` on that agent's own Mac (step 11 of its design,
not built yet), and keeps copies of these rules: the answers' first words and reasons and their exit
statuses; a repeat known by from-box, from-name and id together, never by `--to`, and answered from the
first one's record; an id's 64 characters and which ones it may hold (`id_ok`); what `clean_body` drops and
what `escape_tags` writes; and the 2,000 characters, counted after the first and before the second. Before
you change any of them, say so on agent mail's own task, aries#s1645. The ledger is never trimmed today, and
bounding it (#s1203) changes how long an id keeps its answer, so that rule is proposed there first.
