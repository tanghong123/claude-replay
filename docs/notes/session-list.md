# The session list

The three buckets a session sorts into, waits read from the client and from herdr, the session filter, and one list over several machines. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**Sessions sort into three buckets** (#202, `design/agent-states.md` §10): active (busy),
blocked (a wait, or an idle reason that cut the work short — this is what "needs attention"
means and counts) and idle (`done`, `exited`); `sessionBucket` in `shared/state-labels.js` is
the one definition, held to the tracker's enum by a test, and a turn that ended with an answer
is idle, not blocked. **A wait the transcript cannot show is read from the client** (#s76): Claude Code
2.1.296 keeps a pending call — a question, a command awaiting permission, a plan awaiting approval —
out of the transcript until it resolves, so the pending-tool rules read such a session as Thinking;
it records the wait in `<claude home>/sessions/<pid>.json` (`status: waiting`, `waitingFor`: `input
needed` or `permission prompt`), which `client_wait` reads for a session with a live process, found
by the `sessionId` it names (the newest file speaks), a permission prompt in plan mode being the
plan's approval. A row that waits on a question says the question (#s1231): the open call's own first
one, which `tail_pulse` reads by the adapter's `tool_question` and `derive_state` finds by the call's id. A
question whose result was lost is over with its turn: the tail holds its call unanswered for good. The published row takes each
tick's detail while its state and reason stand, so a question asked right after another is the one it
says; `events.jsonl` gets no line for that. An answered question leaves the row at the second tick in a
row that finds the agent at work, whatever work each finds (#s1233: both had to find the same, and a row
waited on through thinking, a tool and thinking again); a new reason inside the published state still
needs the same one twice. While the client keeps the call out of
the transcript it has only the agent's last words, which may be an earlier turn's; with neither, it
says nothing more, never the tool's name. **herdr's own status decides where herdr can see** (#s238, Hong: "herdr's status is very
reliable, since the agent's process runs inside it"): herdr reads each pane's agent off the screen
it draws, by the rules of its detection manifest (the title's spinner is `working`, a dialog's form
`blocked`; `herdr agent explain <pane>` names the rule that matched), and its Claude hook only names
the session, at SessionStart. For a live session in a herdr pane that `herdr agent list` names as that pane's
session, unless the pane is parked (#s349, in `sessions-and-processes.md`), its status sets the STATE over the derivation's inferences, and the derivation keeps only
the reason and detail that agree (`herdr_decides` in `state.rs`: a tool stays a tool; a derived
stall under herdr's idle is done; a workflow fleet stays busy, since its members run off herdr's
screen). A wait the derivation OBSERVED (a pending question or plan, the client's own wait, #s76)
stands whatever herdr says, so a dialog herdr's rules miss never hides a session that needs a
person; `unknown`, no entry, or another session named there leaves the derivation alone. herdr is
asked on a clock of its own (`HerdrReader`: one asker thread per server, an `agent list` every 2 s
while a tick has looked in the last 30 s and every 4 s for an hour after, an answer standing for
10 s), so a tick never waits on herdr and an answer is never a page poll old. The hour is for a
program that reads the list every couple of minutes with no page open: at 30 s the asker was gone
by its next read, and a session herdr read working showed as stalled until someone opened the page
(#s1266). A stall or an inferred permission wait is not published before herdr's first word on a
server the monitor has just met; an ask that failed counts as one. Until then such a session reads idle (inferred),
which with a read every couple of minutes is one or two reads after a restart; and a list read less often than once
an hour meets the server anew at every read, so there a session keeps the state it last had. Also, an answer asked BEFORE the transcript's last
write is not used, since the newer evidence wins (a question answered, a prompt submitted after
herdr looked). A wait herdr saw publishes at once, and the row's `stateSource` says `herdr` or
`derived`. The app shell's session filter (a glyph in the sidebar's head-actions row,
between Expand every group and the sidebar collapse, opening Active recently / Blocked / Idle /
Include hidden checkboxes; Active recently and Blocked by default, remembered, never an empty
set; "Everything" checks the three and leaves Include hidden alone; over several machines a Group
by machine box sits between Idle and Include hidden, #s561, below) filters by a COVER of that partition: Active recently is six hours of
activity or busy now (`RECENT_SECS`; #202 set an hour, and #s253, the owner, "make it 6 hours", after
an idle session an hour and five minutes old dropped out of view; the checkbox reads "Active in the
last 6 hours") and overlaps Blocked by design (`sessionFilterBuckets`). It replaced the
Needs attention and Show Hidden controls.

**A started call reads as that tool running** (#s1101). Claude Code 2.1.349 writes a
`call-started` record when a call starts, past the permission gate, before the assistant record
that carries the call (`format-watch.md`), so while the call runs it may be the only sign of it in
the tail. The in-flight scan (`inflight_tools_in_tail` in core's `liveness.rs`) reads it as the
call, its id from `toolUseId` and its tool from `name`, never anything inside its `input`, until
the call's result closes it, and marks it `started` (`InflightTool`, then `PendingTool`). The
derivation then reads `busy · tool · <tool>`: a started call is past its gate, so rule 5's
inference that a quiet call with no child waits on a permission never fires for it (an Edit or a
TaskStop runs inside the client's own process); a real prompt still reads from the client's own
word (#s76), and a dead process with one exited mid-work, as with any call
(`a_started_call_reads_as_that_tool_running` in `state.rs`, `a_started_call_is_inflight_until_its_result`
and `a_started_call_is_never_read_as_a_permission_wait`). That rests on the record never being on
disk while a prompt is up. That is measured for a message with one call: in a message whose first
call has started while the next call's prompt is up (unmeasured), the started call would be on disk
during the prompt, and only rule 2b, the client's status file, would keep the session from reading
busy. #s1104 measured it with a person answering (client 2.1.352,
interactive, 2026-12-17: Bash answered Yes twice and No twice, Write answered Yes once, each the
only call of its message). The call-started was written at the answer, within about 20 ms of the
key, and a No wrote none. So in those cases a session waiting on a person never read busy from
one; an Edit, a TaskStop and a message with two calls are unmeasured. Throughout each prompt the
client's status file read `waiting`, `permission prompt`, and it read `busy` again from the
answer. One thing 2.1.352 does differently from what #s76 measured on 2.1.296: a Bash call's
assistant record was already on disk while its prompt was up (the one Write's was not), so the tail
ends on a call with no result and no call-started. Rule 2b, the client's own word, comes before
rules 3 to 5 in `derive_state`, so it answers first; `a_started_call_is_never_read_as_a_permission_wait`
holds that for a pending Bash with no call-started beside a started call. The live monitor itself
was not read during the probe. **What bounds a started call that never
gets its result** (the review of #s1101: the process killed and resumed into the same file, a call
retried under a new id; every one measured had its result). Two things, besides the 256 KiB window
the scan reads. A turn END after it ends it in the scan: an answer whose own `stop_reason` is
`end_turn` or `stop_sequence`, parsed (`claude_turn_end`), never the call's own record, which is
written after the `call-started` and stops for `tool_use`; a call record with no `call-started` is
left as it was, but for a Yield (below) (`a_turn_end_after_a_started_call_ends_it`,
`a_started_call_with_a_turn_end_after_it_is_done`: `idle · done` at the prompt). And rule 5 reads a
started call running only while the stall rule would not fire: quiet for `STALL_AFTER_SECS` with no
live child, it gives way and the session reads `idle · stalled`, never an inferred permission wait; a
live child keeps it busy at any age, as with any call
(`a_started_call_quiet_past_the_stall_window_with_no_child_is_a_stall`).

**A session waiting in Yield reads busy** (#s1222). Claude Code 2.1.356 has a tool, Yield: the agent
calls it with an empty input to wait until its own background work reports. Nobody has to act. No
`call-started` is written for it and it starts no child, so rule 5 took a Yield quiet for 20 seconds
for a permission wait, wherever herdr was not there to say otherwise. The adapter now names such a
call (`tool_waits_on_background`, true for Claude's `Yield` alone), `PendingTool` carries it, and rule
5a of `derive_state` reads it `busy · background-work`, whatever the child probe says. A question, the
client's own wait and a queued prompt still answer first, and a dead process with one exited mid-work.
A Yield says nothing about the call beside it, so the other calls are judged first, as if it were not
there: a Bash that waits on a permission is still that wait, by its own name, and a started call is
that tool running. While the transcript grows, rule 4 names that other call too, and gives the wait's
own reason when nothing else is open. Measured on denali
over 2,453 finished Yields: half lasted over 2 minutes, 93 over
600 seconds, the longest 1,882; in 261 of the 729 in main sessions another call of the same reply was
still open when the Yield was made; and in 12 live waits the client's status file said `busy`, never
`waiting`. So the stall window is too short for it, and it has a bound of its own,
`BACKGROUND_WAIT_SECS`, an hour. Its result can be lost, as a started call's can, and two things
bound it then. A turn end after it ends it, at the same point of the in-flight scan and by the same
rule as a started call: a wait cannot outlast the turn it was made in, so a session back at its
prompt reads `idle · done`, and a new turn is judged by its own calls
(`a_turn_end_after_a_yield_ends_it`, `a_yield_with_a_turn_end_after_it_is_done`,
`a_new_turn_after_a_lost_yield_is_judged_alone`). In a turn that never ended, an hour's quiet with no
live child gives way to the rules below, never to an inferred permission wait
(`a_session_waiting_in_a_yield_reads_busy` in the monitor's `state.rs`, and the cases named for a
background wait in the engine's).

**The list says such a session is waiting on background work** (#s1226). With #s1222 alone it read
"Running a tool", and "Yield" on hover, which sounds like progress. Asked on #s1225, Hong chose on
2026-12-23: Say "Waiting on background work". It tells the reader that nobody has to act.
So the wait has a reason word of its own, `background-work`, in the row's `stateReason`, in
`events.jsonl` and in `current.json`; it is a busy reason, in the active bucket, and its detail is
empty. The words are in the row's hover, in the chip over the open session and its hover, and on a
worker's row in the Agents pane. The row's dot still says "Running", as every busy row's does
(`the_app_shell_says_a_session_waits_on_its_background_work`). herdr's `working` keeps the reason;
its `blocked` over it is a permission that names no tool, since a Yield is never what waits on a
person; its `idle` and `done` read as done, as over any busy tool
(`herdrs_status_over_a_session_waiting_in_a_yield`). A Yield after a running tool is now a change of
reason, so it writes one event and the row's `stateSince` starts again at the wait
(`a_yield_after_a_running_tool_publishes_the_wait_and_drops_the_tools_name`). A page older than the
word reads such a row as "Running", still active. The monitor never reads its state files back; a
program that parses them with an older `StateEvent` cannot read a line that carries the word.

**A row says when such a wait last moved** (#s1269). A session that hangs inside its Yield went on
reading `background-work`, and so did not look frozen to a program that restarts frozen sessions. Two
things keep the wait said:
- A child younger than the session's quiet and three minutes more (`CHILD_AGE_SLACK_SECS`), as a watch
  armed just before the Yield is. The wait is then said for as long as that child lives, whatever it does.
- A file time. `grew_lately` in `index.rs` calls a session with an open call growing for half an hour
  after its file's time moves (`INFLIGHT_WINDOW`), and a hung session's file time was reported to move
  about once an hour with nothing written (the task's report; not measured again here).

When the wait is said, and for how long, is as it was. The row has a field beside it,
`backgroundMovedAt`: when something was last written, by the session (a dated record), by a helper (a
dated record) or by a background command (its output file grew). What counts is in
`docs/backend-contract.md`; the looking is `claude-monitor/src/background.rs`. The row's other clocks
don't say this. `activityTs` is the last dated record of the session's own transcript, so a moved file
time leaves it alone, but it knows nothing of the helpers and the outputs, and falls back to the file
time where there is no dated record. `stateSince` starts again whenever the wait is said anew,
which a session that hangs does each time its file time moves after more than half an hour.

- **Where the files are is the adapter's to say** (`TranscriptAdapter::background_work`, empty by
  default). Claude Code's are the transcripts under the session's `subagents/`, each workflow run's
  among them, and `<scratch>/<project>/<session>/tasks/<id>.output`. In 24 such folders (2026-12-24)
  there were 5,429 entries, up to 703 in one. The 317 that were links all led to a helper's transcript,
  so a link is left out: that transcript's records say more than its size.
- **What a look costs.** Only a row that says `background-work` is looked at. A look lists the folders
  and takes a `stat` of each file: about 1.7 ms for 500 output files, and 2.1 ms with 500 helpers'
  transcripts beside them (a debug build on Linux; `what_a_look_costs` in `background.rs`). A
  transcript's tail (32 KiB, or 256 KiB where that holds no date) is read only when its length changed
  and its file was written after the time already known. A record is never later than its file's time,
  so a folder of old helpers is never read.
- **How long a healthy wait is silent.** Of 8,352 finished Yields in six days (2.1.356 to 2.1.358,
  2026-12-24, by their records' times alone), 99 in 100 had a record in the session's own transcript
  within 15 minutes, the longest silence was 28 minutes and the longest wait 31. A wait that hung has no
  end, so it isn't among them. A reader's limit has to be longer than that.
- **What it can't tell.** A background command that prints for ever keeps the time moving while the
  session hangs. And a forked session's commands can print under the id of the session it was forked
  from, where they aren't looked for: 7 of 10 forks on one Mac did (client 2.1.346, 2026-12-24), for up
  to 18 hours after the fork. Its own records still move the time, so the limit above holds for it too.
  That folder isn't read for the fork, since the other session's commands would then move its time.
- **The memory** (sizes, and the lengths already read) is the monitor's own and is lost when it
  restarts. The first look then takes each output file's time once.
- **The cases.** Over `GET /api/sessions`, in `routes.rs`:
  `a_session_that_hangs_in_its_wait_shows_no_move_when_its_file_time_does`,
  `a_child_that_only_lives_shows_no_move`, `a_healthy_wait_moves_with_what_is_written`,
  `a_session_not_in_the_wait_has_no_time` and `a_rows_time_goes_with_the_reason_it_gives`. In
  `background.rs`, with the clock passed in, a file that goes, one cut short that grows again, a
  folder that can't be read, a time in the future and a clock set back.
  `a_session_s_background_work_is_its_own_outputs_and_helpers` in the adapter's `discover.rs`.

**A quiet turn leaves the card as it was** (#s924, after Hong's choice on #s927 to draw it as a
quiet note). Claude Code 2.1.339 flags `closesQuietTurn` on the reply that closes a turn it opened
by itself, mostly for a background job's notice, when the agent had nothing to say ("No response
requested."). The decoder gives it `NoteKind::QuietReply`, and `tail_pulse` reads it as ending the
turn and changing nothing else: the card's line and its question (`EndedQuestion`) stay those of
the last real answer, and the failure flags go back to what they were when the quiet turn opened
(where it opened is read from the raw lines' `turn_ended`, since the notice decodes to a plain
note): an API error the client retried inside it, or a tool that failed there, went no further,
while a failure that ended the person's own turn stays. Claude's `turn_ended` reads an interrupt,
and a notice after one, as inside the turn, so the flags are also read at each of the person's
words, an interrupt among them. A person's word after the last answer answered it or asked
something new, so a quiet closer after it leaves the card no line, never the answered question
(#s924 review: an interrupted turn, or one that ended in thinking alone, then a quiet turn read
`EndedQuestion`). The person's words are what they typed, a reply, one relayed from them, a
command and an interrupt; another session's message and an agent-accounts notice are not, so a
quiet turn one of them opens keeps the person's question. A run of quiet turns can put the answer far back (on denali up
to 305 KB, 67 of 191 closers more than the first 64 KB window), so a window whose turn has ended
on a quiet closer, with no answer and no person's word before it, is widened like one with no
opinion, up to the 4 MiB cap. A turn still in progress, whose card shows no line, is not widened
for it.
#s499's placeholder, the client answering a resumed conversation in the agent's place, is
`NoteKind::ClientReply` and stays the turn's last word.

**The one list by activity goes by recency, and by name only to break a tie** (Hong, 2027-01-01,
agent-monitor-app#s495: "Why the sessions on the left rail are not sorted by recency?", then "build by
recency first. Only use name to break a tie (e.g. both are “just now” or one minute old, etc)"). It
replaces, for this list, his ruling of 2026-08-08, by which every session active in the last ten
minutes was tied and stood by name so that bursts of writing moved no row: with a screen full of busy
sessions the whole list read as sorted by name. Don't put that window back here. `flatFamilies`
(`session-list.js`) orders by the age each row PRINTS (`shownAge`, the one place the row and the order
take it from; `ageMinutes` reads the server's words), at any age, never by `activityTs` against the
page's clock: the server writes the words as it scans, each machine of a merged list by its own clock,
so an order of the page's own would now and then put a row that says 2m above one that says 1m. So a
row moves only when an age it shows does, at most once a minute unless a session writes again. The
words the page knows are held to `human_age`'s by a table in `index.rs` that the node contract reads
(`AGES`); a host's other words, or none, are placed by their time in the same steps. Every list that
is drawn flat goes by it: the sidebar's, each machine's under Group by machine, the collapsed rail's
flyout, and "Not in …" under another app's list. A fork family stands by its newest member, whose age
its row prints, and a side session still lifts its starter (`nestSideSessions`). The tree by project
keeps the calm order of 2026-08-08, in `index.rs` and `calmOrder`. A mouse holds nothing (the list is
redrawn under it, as before, and a press that straddles the redraw opens no other row); a finger holds
the list until its tap is over (#s1105). On a list over several machines, one that stops answering keeps
its last rows, and their ages go on growing (`olderAge`, in `mergedBackend`, by how long ago it last
answered), so they sink; its "just now" would otherwise hold them at the top for as long as it is gone
(#s1497). Cases:
`the_list_by_activity_goes_by_the_age_it_prints_and_by_name_only_within_one`,
`a_session_that_grows_older_drops_below_a_newer_one_in_an_open_list_by_activity`.

**One list over several machines can be arranged machine first** (#s561, Hong on the iOS app:
"extend the filter menu to have another check box to group agents by machine (right above include
idle)"; "When group agents by machine is unchecked, need to show the host the agent is running on
(limit to the first dot component maybe)"). A merged source's list (#s541) names each project's head
and each row of the list by activity with its machine, as its host name's first label
(`machineShortLabel` in `session-list.js`: an address in numbers, or a name with no dot, shown
whole). The filter's sheet then offers Group by machine, drawn with the states and shown only while
the list holds more than one machine; ticked (remembered, `am-prod-by-machine`), the list is a head
per machine (`.tree-machine-group`, its state beside it while it does not answer, folding under
`m:<machine>`) over that machine's own tree or list by activity (`machineSections`), whose project
heads and rows do not repeat the machine, and the heads over the list give way to them
(`a_list_over_two_machines_groups_by_machine_from_the_filter`, and its phone twin). Unticked, a
folder several machines hold is one project (#s738, Hong: "we did not combine agents working on the
same project"): `oneHeadPerProject` folds an agent's projects at the same `path` (each server writes
its own home as `~`) into one head, which names no one machine, its rows merged in the server's row
order and each wearing its machine; its hide sends each machine's own key. A desktop agent's
sessions (no folder) stay per machine, and ticked, each machine keeps its own
(`one_list_over_two_machines_labels_routes_and_greys_each_machine`).

**The first scan says how far it has got** (#s939). A monitor just started answers its first
`/api/sessions` only after a scan of every session, tens of seconds for a few hundred. `Index::scan`
lists every store first, then counts each transcript it goes through, in atomics kept outside the
state lock (`ScanCount`, read by `Index::scan_progress`), so the count is read while the scan holds
the lock; the rows, their order and what is registered are as before. In the terminal, the first
scan (no snapshot yet) runs a heartbeat beside it: once it has run 2 s, a line every 5 s on stderr
(`agent-monitor: indexing sessions: 120 of 468 (12 s)`), and if it said anything, `agent-monitor:
indexed 468 sessions in 31 s` as it ends; a quicker first scan, and every later one, says nothing
(`with_scan_heartbeat` sets the sink and the times, for tests). On the page, `GET /api/scan`
(optional in `docs/backend-contract.md`) answers the count, and until the first rows are drawn the
list's placeholder reads `Scanning sessions… 120 of 468`, asked about once a second (`watchScan` in
`session-list.js`, written only when the words change). A 404 or a failed ask (a host that does not
serve it, the merged source) keeps the plain `Scanning sessions…`, and the first rows or the unmount
stop the asking for good.

**Each head says how many of its sessions need a person** (#s940, option B of the ruling: a row
says it only with its dot's colour and, on hover, its words, so someone scanning the list, or who
cannot tell the colours apart, could not see who waits; the rows and the dot stay as they were).
An agent's head, a project's (the rail's flyout's too), a machine's (Group by machine) and an arranged
section's, its sub-heads and its "Not in …" head end with a red dot named `3 needs you`, counted by `needsPerson`
(`needsYou` in `session-list.js`), the Blocked filter's own test, never a second count; nothing at 0.
It counts the rows the head groups as the list shows them: under the filter and the hides, folded or
not, behind "Show more" or a fork's chip or not, so a row the filter leaves out counts under no head
(a head with no row in view is not drawn at all, so counting those would cover some and miss others).
Where the filter governs the rows under a head the count is a button (`data-needs-person`, named
`3 needs you — show the Blocked sessions`, so a voice user who reads its title says it) that sets the Blocked filter alone through `setBuckets`, the
path the sheet's checkboxes take (remembered, the sheet and the glyph painted from it), answered in
`tree.onclick` before the head's own toggle, so the head neither folds nor opens; Enter keeps the
focus on it. An arranged section lists what the app lists whatever the filter says (#s387), so there
it is an image (`role="img"`) of the same dot, and so it is for a host that switched the filter off. Grouped by state, a
sub-head carries none: Blocked's would repeat its name, and no top-level row under Active or Idle
needs a person (a side session nested under one is grouped with its starter, uncounted there; the
section's head counts it). The
flat list by activity has no heads, so no count. It is written in the head's markup, so the tree's
one compare keeps a refresh whose count did not change from writing anything. It never shrinks: the
head's name gives way first (an agent's name is a span, `.agent-label-name`, for it), and on a touch
screen it is a 44px target around the dot
(`each_head_counts_its_sessions_that_need_you_and_its_count_shows_them`). The list's words are
English, with no i18n.

**The count is a red dot, not words** (#s1015, Hong, 2026-12-12: "I don't think we need a verbose
'xx needs you' badge, I am thinking just showing a red-dot on the parent folders (the agent name,
and the folder)"). The dot is 7px in an 18px box, the red of a row's own alert dot (`--state-error`).
Its words, "3 needs you", stay as its name and its hover title, so a screen reader and a pointer
still hear how many. The kit case reads the count from the name and fails on any words drawn.

**The dot counts only waits Hong has not seen** (#s1018, Hong on #s1016, 2026-12-12: "first
options 1 and 2 are needed; secondly, it would be great if we could auto-clear the flag without me
having to open the session. I think herdr already does this"). Only a wait on the person lights a
head (`waitsOnPerson` in `session-list.js`: a permission, a question, a plan's approval, a turn that
ended with a question). A failure, a stall or an exit mid-work keeps its red on its own row, and the
Blocked filter still lists it. A wait he has seen lights no head (`waitSeen`), and its row keeps its
dot. It counts as seen when the session is open now, or he opened it since the wait began, or herdr
reads its pane as seen. A wait began at the later of the row's `stateSince` and its last activity
(`waitBegan`): the verdict alone misses a next turn that ended on another question with no new
verdict published, and a write inside a wait (a quiet turn's notice) lights the heads again too.
Choosing a session reads it up to that moment, and a wait that begins while the session is open is
read there, so its heads stay dark when he moves on. A new wait begins later and lights them again
(`a_seen_wait_lights_no_head_and_a_new_wait_lights_it_again`). The read mark lives in this
browser's storage, so opening a session on the phone does not clear the desktop's dot. The dot's
button still shows the whole Blocked filter, so the list it opens holds the failures and the seen
waits too. herdr reports a finished agent `done` until its pane is focused, then `idle`
(`herdr --skill`: "explicit focus commands mark the target seen"). The tracker keeps that bit for a
finished turn herdr decided (`StateTracker::herdr_seen`), and the row carries it as `herdrSeen`,
absent for a wait and for a session herdr did not decide; the page never lets it clear a wait. A
turn that finishes in the pane herdr has focused reads `idle` at once, whether or not anyone is
looking, so `idle` there is not seen until the focus moves away (`HerdrPane::focused`).
Measured on denali on 2026-12-12: 8 panes read `done` and 4 `idle` after a completion. herdr's own
TUI keeps its Done badge per client, so its badge and the CLI's answer can differ.

**A hide that no row stands for is restored from the list's foot** (#s1414). The switch that takes
an entry off the hide list stands on the row of its project or session, and a hide can outlive both:
a repository inside another one is hidden, then loses its `.git`, and its sessions are filed under
the outer one; a hidden session's transcript is deleted; or a hidden project keeps only headless
workers, which the list draws no row for (#s53). The entry stays, since undoing a hide is the
person's, and other tools that read the list go on leaving that work out. So the index names the
entries that no row of the list carries, nor any project with such a row (`hidden_unlisted` in
`index.rs`, `hiddenUnlisted` in `/api/sessions`).

The native Codex threads change the rows: a native group goes by its thread's own folder, where the
server files the thread under its repository. So `nativeSessionGroups` marks a native group or
thread hidden by an entry that has its key, and names each hide the server gave a row, since the
threads may file a hidden project's sessions elsewhere or leave a hidden session out (an archived
one). The page leaves out any entry that a hidden row it holds does carry (`unlistedHides` in
`session-list.js`; a row not marked hidden offers Hide, and gives no way back). Include hidden
counts the rest with the hidden rows the page holds (`hiddenTotal`: the server's `ignoredCount`
counts workers, and doesn't know the native rows), and they open it alone. They are drawn while it
is on under the head "Hidden, no sessions listed", in every arrangement, the first five and a Show
more. The merged source passes each machine's on with its key and its name. Nothing drops an entry
by itself: a folder that is missing today may be a disk that is not mounted. Held by
`the_index_names_each_hide_that_no_row_stands_for` and
`a_worker_is_banked_under_its_starter_and_kept_across_a_restart` (the workers) in `index.rs`, the
#s1414 cases of `codex_monitor.test.mjs` and `ui_contract.mjs`, and
`the_app_shell_restores_a_hide_that_no_row_stands_for` and
`a_phone_restores_a_hide_that_no_row_stands_for` (`browser_follow.rs`, ports 9553–9554).

**A hide never saves over a list the monitor couldn't read** (#s1423). The hide list is a person's
own choices, so a hide or a restore reads `ignored.json` again first and, when it can't, changes
nothing and says why; a save also keeps what another monitor or a person put there. A change that
can't be saved is not made either, so the page never says "Hidden" of one the file lacks. A list
unreadable at the start is tried at each scan until it reads, and a save writes a new file and moves
it into place, through a link where there is one. Cases:
`the_app_shell_says_why_a_hide_over_an_unreadable_list_was_not_made` and
`a_phone_says_why_a_restore_over_an_unreadable_list_was_not_made` (`browser_follow.rs`, ports
9555–9556); a phone's reader has no Hide to press (#s644), so there it is the Restore. A list kept
in the cache folder by an older version is moved to the state folder at the start; a move that fails
is tried again at each scan and before each hide or restore, and until it goes through the list
counts as not read (#s1426). When nothing needed moving, the older place is not looked at again until
the next start, so a list that is moved away while the monitor runs does not come back.

**An agent read with no session is named at the list's foot** (#s1059): an agent with nothing
listed has no group in the tree, which reads the same as an agent the monitor does not read, and a
tester whose help listed Antigravity took its absence as "not supported". Each scan records the
agents whose stores listed nothing (`State::empty_agents` in `index.rs`; a folder that is there but
holds nothing this version reads counts as none, and a host that chose its stores names only the
agents it chose), `/api/sessions` carries their ids as `emptyAgents` when there are any, and the
tree ends with one plain line, "No sessions found for Antigravity" (`emptyAgentsLine` in
`session-list.js`). It names no folder and opens nothing, and it says only that this scan found
none: sessions the agent does keep may be in another folder (the README's table names each agent's
setting) or in a form this version does not read. The kit's merged source (`merged-source.js`),
which shows several machines in one list, rebuilds the reply without `emptyAgents`, so a list of
several machines draws no such line rather than one that would have to say which machine read
nothing. Only that line follows the browser's
language: Chinese ("未找到 Antigravity 的会话") when its first language is Chinese
(`noteLanguage`), English otherwise; the rest of the page is English. It stays through the tree's
rewrites (`the_session_list_says_which_agents_it_read_without_a_session` and
`a_phone_in_chinese_says_which_agents_have_no_session_in_chinese` in `browser_follow.rs`, ports
3491–3492; `the_index_names_each_agent_it_read_without_a_session` in `index.rs`). `agent-replay
--agent` and `agent-monitor --agents` name all six agents, held to the adapter registry by
`tests/agent_help.rs` and `the_help_names_every_agent_the_monitor_reads`.

**The list is not drawn under a finger** (#s1105): a refresh that rewrote the tree just after a tap
cost an iPad that tap's click. `page-performance.md` has the hold, its window and cap, and its cases.

**A desktop app's session is judged by its files while the app runs** (#s1282). The Qoder desktop app runs
all its sessions in processes they share, so the scan matches none to a session, and "none matched" read as
"none runs": a session at work said Done or Exited abnormally. The process is now one of three
(`SessionProcess` in the engine's `state.rs`): alive, gone, or not to be known. The third holds in two cases.
One is a session beside a second process of its folder that names no session (#s1296, any agent's, with no
app: `sessions-and-processes.md`, "Two processes that name no session, in one folder"). The other holds while
the app runs, by its program's path (`desktop_app`), and only for a session the app wrote (`written_by`) and
has written since it started: the Qoder CLI writes into the same store and has a process for each session,
so its sessions keep rule 1 beside the running app. The newest prompt's `businessIdentity.product` tells
them apart, "app" or "cli" (counted over 72 sessions of both, 2026-12-26: 15 carry it, and it is right in
all 15). Clients before 1.1.86 (the app's) and 1.1.88 (the CLI's) write none, so nothing says whose those
sessions are (`SessionWriter::NotSaid`). They keep rule 1, and while the app runs a call left open in one is
not reported: at work or cut off, nobody can tell, and "Exited abnormally" would ask for a person all
through its work. The app's own process, when a session's folder happens to match it,
counts as no match, but for a session that doesn't say whose it is, which reads on as it did.
For such a session `derive_state` has three rules of its own: the person's stop ends the turn
(`turn_stopped`; a live session reads it as a new word), a quiet call is never guessed to wait for a
permission, and after ten quiet minutes an open call or an unfinished turn is `quiet` (#s1286, below), never
stalled or `exited-mid-work`, which ask for a person. Quiet is measured by
records' own dates, the sub-agents' included (`StateTracker::unmatched`, reading them as a background wait's
are read, #s1269), whether or not a call is open (#s1300): with a sub-agent at work the session's own
transcript was still for 13 and 19 minutes. An
open question is still read after an hour, where any other session with no process is not read at all. What
it can't tell: a command that runs for more than ten minutes and writes nothing reads as quiet until its
result comes. Nor does it know every stop: only Qoder's adapter reads the person's (`turn_stopped`). So a
Claude Code session the person stopped, beside a left-over process that doesn't say which session it runs,
counts as unfinished. It says `thinking` for the first minute, `starting` until ten have passed, and then
`quiet`, where `docs/backend-contract.md` says `exited` at once. While a sub-agent of it, or a command it left
in the background, still writes, it goes on saying `starting` past those ten minutes (since #s1300). Reading
Claude Code's stop as Qoder's is read would mend both: the two write the same words.
The app keeps a table of its running turns in a database of its own; it is not read (#s1281).
A Qoder call is read whatever form its id has (`calls_have_any_id`, `calls_of_another_form` in
`liveness.rs`): the scan knew only Anthropic's `toolu_…`, and all but 44 of 17,370 calls in Qoder's store
are `call_…` or `fc_…`, so no Qoder session, the CLI's included, had an open call, question or plan.
QoderWork and Qwenwork are not switched on: their stores hold such ids too (one Qwenwork store has 2,833
`msg_…` and 8 `fc_…`, and no other), and a session of theirs at work that is matched to no process would say
Exited abnormally. A Qoder API error ends its turn whatever its `stop_reason` says, for the CLI's sessions
too: clients 1.1.86 and 1.1.87 write null there, and the turn read as starting.

**What such a session says once it is quiet** (#s1286, Hong's choice on #s1283: "Say "Last updated 12 min
ago", as idle"). It may be working, stopped or stuck, and nobody can tell, so it has a reason of its own,
`quiet`, and its row says when it last wrote. The words count from `lastRecordAt`, the last dated record of
the transcript or a sub-agent's (the read of #s1269, `StateTracker::last_record`), never from a file time.
The page works out the minutes at each poll, so no event is written as they pass; a row with no such time
says "a while ago". It holds past the hour after which any other session with no process is `exited` and
not read, as long as the app, or the process beside it (#s1296), that may run it does: Done is the word he
chose against. The row has no mark:
the green "New result" would promise one. Its `state` is never `growing`, whatever its files' times say, so
its group doesn't count it at work and its family isn't said to have a running fork (`still_quiet_rows`: the
scan calls any row with an open call `growing` for half an hour by those times).
(`the_app_shell_says_when_a_quiet_session_last_wrote` holds the page's half in Chrome.)

**A desktop app started again does not take its old sessions up** (#s1282), as far as the list knows: a
session whose last dated record is older than the app's first process (`Proc::started`) is gone by rule 1,
and its file is not read. Whether a question left open when the app was closed can still be answered after
it is opened again is not known. One machine was looked at (2026-12-27, types and times of records alone):
the four questions in its Qoder store were answered within 34 minutes, in October and November, before the
first of the app's starts that its log folder still names; and over those 14 starts, 2026-11-19 to 12-24, no
call of the app's 19 sessions stayed open. So nothing there says either way.

**A rail flyout the reader shut stays shut while the pointer rests on its mark** (#s1321). The rail's marks
are written again when they read differently (the selection moves, an agent comes or goes), and the browser
then reports a still pointer entering the new mark, a hover like any other: it opened the flyout again after
an Escape, or after the click that shut a pinned one. So `shutRailFlyout` keeps the agent of the mark the
pointer is on (`railAt`, then `railShut`: the mark itself may be gone), and that agent's mark opens nothing on
hover until the pointer has left it. It is the mark under the pointer, not the one whose flyout was shut: with
the pointer between two marks nothing is kept, or the next hover would do nothing, and a flyout opened from the
keyboard and shut leaves the mark under the pointer, another agent's, as it was
(`a_rail_flyout_the_reader_shut_stays_shut_when_its_marks_are_drawn_again_under_the_pointer`).
A mouse that rests on the rail is no hover (#s1338): the browser reports it entering whatever is drawn anew under it, at
the very point where it was, and `railRests` knows it by that. So what is open stays open: another agent's flyout,
opened from the keyboard, was taken over by the mark under the pointer. And what is shut stays shut: a session chosen
with Enter had the flyout back over it, and agents that changed places after an Escape opened the one that came under
the pointer. A flyout that a hover had just asked for when the marks were drawn anew still comes. The point is compared
exactly: within a pixel, a hover in steps of 0.4 px was taken for a rest and opened nothing. A rail taken away from
under a still mouse, as when the list is unfolded from the keyboard, is left like any other: Chrome reports a leave at
the point where the mouse rests, and nothing as the rail comes back, so the mouse's next move there is a new hover. Marks
that only move, as when one is added above them, are left at that point too, so the one that comes under a still
mouse counts as a hover, as it did before.
A host that places the flyout in its own page keeps it out of the page's flow: in the flow it made the test's
page scroll, the scrollbar moved the marks off the pointer, and the flyout opened and shut every 430 ms, which
is what made the Escape case fail now and then.
