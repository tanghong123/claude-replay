# The task panel

What the task panel shows, and where each row comes from. Written for #s1051 on 2026-12-14; keep it
current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`),
a bare `#…` an earlier task or issue.

**One call builds it** (`discover::session_task_view`): every frontend (the TUI, the offline pages,
the monitor's served page) asks it, so the order of the sources below is decided once.

1. **The fold** (`engine/tasks.rs`, `TaskFold`): the session's own task calls, replayed from the
   transcript. The native tools (`TaskCreate`, `TaskUpdate`, `TodoWrite`) and `taskq` both feed it.
   For `taskq` the record each mutation prints last on stdout (`##taskq/v1 {…}`) is the fact, and
   the command line adds what the record cannot know (`engine/taskq.rs`).
2. **The agent's own task store** (`tasks::merged`): Claude's per-session task files win per id and
   may add rows the transcript lost to pruning.
3. **The queue's journals, for a lost record** (#s1051, `taskq_journal.rs` in core): only when the
   fold named a `taskq` call that lost its records (below).
4. **The shared queue's listing, for a status changed out of sight** (#s1068,
   `tasks::status_from_shared`): a shared queue's row takes the status the queue holds where the
   queue changed the task after the transcript last heard of it (below). It never adds a row.
5. **The repository's own queue on disk** (`tasks::enrich_from_queue`): fills empty text, and takes
   the status, where the subject agrees. It never adds a row: the queue belongs to the repository,
   not to the session.

## `taskq`: what the transcript holds and what it can lose

- **The record and the command.** A create's record names its task; the command has the subject
  and description as typed. taskq rev 5 prints a create's or an update's description whole up to
  8 KB, other text (`-m`, `--outcome`, `--accept`) cut at 120 characters with `…`. A value the
  shell rewrote anywhere in it (`"Intro: $D"`, a backtick, `$(…)`) is not the text taskq received,
  so the command's copy is not recorded and the record's stands (#s1053). A record's cut copy never
  replaces the whole text a command gave (`cut_of`, by those two lengths only).
- **What a call expected and heard** (#s1053). At the call, `TaskqExpect` says which tasks it names
  and how many creates or id-less calls it holds; at the result, `TaskqHeard` says which tasks the
  records in it named. A result that comes back short records `TaskqUnheard`, and the call goes in
  `TaskList::unheard` as a `LostCall`: the tasks and the creates it still expected, and the times
  of its call's line and its result's, which the accumulator stamps on both ops (#s1051). The usual
  cause is a pipe or a redirect (`| tail`, `| head`,
  `> /dev/null`), a call run in the background, or a chain that stopped; but a call taskq refused
  (a claim of a blocked task, a title too long) lands there too, since it prints no record. So
  `unheard` is a trigger to look, not a list of losses, and the panel draws no mark for it. A dry
  run and a call for help (`-h`, `--help`) expect nothing and name no task (a `taskq claim -h` once
  stood up a row named `-h`); a call still running is not yet unheard. On a Codex command item the
  command and its output come together, and an item with no output says itself what it lost.
- **Before #s1053** a lost create left no row at all, a lost `claim --next` no status, and a lost
  `update --description "$D"` nothing. A lost `done s5` or `claim s5` was and is recovered from the
  command line, which names the task and the verb (v1.128.0).

## The journal fallback (#s1051)

Agents here were told never to pipe or redirect a mutation, and never to pass `--description "$D"`
(CLAUDE.md's two taskq habits). Hong asked for the fix to live in the tools; di-agentdev's
evaluation on agentdev #s1784 chose this reader-side fallback, which changes no taskq contract.
With it released (v1.664.0), #s1050 dropped both habits from CLAUDE.md: a create piped away and a
`"Intro: $D"` description come back whole from the journal
(`a_session_whose_taskq_output_was_piped_away_gets_its_rows_from_the_journals`). What it cannot
bring back is a record whose journal line carries no `session` (taskq before 2026-10-05) or that
the box's journals lack.

- **Which records.** The queue's journal keeps every record, and its copy carries `session {id, name,
  link}`. Read are the records whose `session.id` is the transcript's session id
  (`discover::session_id`), made between the transcript's first timestamp and its last write.
  Journals: the repository's `tasks/journal.ndjson`; `taskq history --shared --ndjson --repo
  <folder>` (plain `history` reads the local queue, and printed nothing for a shared one); and the
  person's, `--user` and `--user --local`. A record without `session` (taskq before 2026-10-05)
  never matches.
- **Placed by call** (`taskq::placed`, review rounds 2 and 3, as the task's design said). Each
  record is placed in the lost call that made it, by time and task, and only placed records count:
  a record no lost call made (a script's, or a subagent's, which carries the parent's session id
  and sits inside its span) changes nothing, so the panel never turns on whether some other call
  lost its output. A call's records are those made while it ran, from its start to its result's
  line, two seconds spare at either end: for each task it named, and, for a call that left room
  for some (creates, id-less claims), as many records of other tasks as it left room for, the
  earliest first among those no call has taken: every call's named tasks are placed first, so two
  creates sent together, or two seconds apart, take one record each. A call starts at its line;
  a Codex command item is written when the command finished, with how long it ran, so its call
  starts that long before the line (round 4: the line's time alone left a window of four
  seconds, and `taskq claim s5 > /dev/null && cargo test` had its record half a minute before
  it). A call run in the background prints its record after its result came back, so a named task
  with no record while it ran takes the first one after, and a create it left unheard takes the
  earliest create record no call has taken from its start on, for a task the panel lacks, once
  every call has taken what it made while it ran (#s1076). Only a create's record, only a new
  task's, and only one made within five minutes of the call's result (`BACKGROUND_WRITE_SECS`):
  the session hears other records while the create runs, the create's own may be heard through
  another call (the agent read its output file), and a refused create made none, so the next
  record after it may be anyone's (a subagent's claim, or its create half an hour on). A call ran
  in the background when its result says so (Claude Code's `Command running in background with
  ID:`), or the adapter says the client moved it there (`TaskqMoved`: Claude Code's
  `backgroundTaskId` beside the text, the Qoder CLI's `kind` "backgrounded"), or the job the
  `taskq` call is in ends with a lone `&` (`& disown` after it, a group or a loop sent there
  whole, but not `2>&1`, `&>` or another job's `&`; a reserved word counts only where a command
  starts, so `taskq done` closes no loop; `taskq::jobs`, #s1076). A call run in the foreground
  that has none made none (taskq refused it) and takes nothing, so a
  subagent's or a script's record minutes later stays theirs (round 4; round 3 took the first
  record after any call). A call whose lines carry no time takes its named tasks' last records.
  Nothing else is placed. A task is matched by number, whichever queue it is in, so two queues'
  tasks of one number within one call's run are not told apart.
- **What they may change** (`taskq::recover_from_journal`): the placed records are replayed into a
  scratch fold. A task the panel lacks is added whole, its status included, and the list stays in
  id order. A row the panel has gets text it lacks, and its status moves to a placed record's only
  when that record is the session's last word on the task and the session's records reached the
  row's status before it. A later record stands instead: heard, the row already shows it; made out
  of the transcript's sight, it is not taken. A status the journal never reached stays: the journal
  may be older than the transcript (a box that has not fetched, a transcript copied from elsewhere)
  and has not seen a `done` the transcript heard. Measured on one real session (2026-12-15, at round
  3, before a foreground call stopped taking records made after it): the
  panel goes from 164 rows to 242, the 78 added being 70 creates whose records were piped away and
  8 tasks a lost call named; and of the 241 rows the session's journal covers, the panel shows the
  session's last status on 213, against 115 without the fallback. Of the 28 left, 24 are claims
  the session released outside any lost call, out of the transcript's sight: review round 1 took
  every record of the session (which also added 17 rows no lost call made), and round 2 a named
  task's records from the call on, and both moved them. The shared queue's listing now gives
  those statuses (#s1068, below), as the repository queue's files do (`enrich_from_queue`).
- **Whole text** (#s1058, Hong's choice on #s1052). A mutation prints its record with a
  description past 8 KB, and a subject or active form past 120 characters, cut with `…`, and that
  is the copy a transcript hears; the journal's copy keeps every text whole since taskq 0.83.2
  (agentdev#s1791; `history --ndjson` prints the journal's lines as they are). A row holding a
  description cut at 8 KB (`taskq::cut_briefs`) makes the panel read the journals, whether or not a
  call was lost, and whenever they are read, every row holding a cut text (`tasks::cut_head`, by
  the two lengths only) takes the latest text of the same field that the session's records of the
  same task give and that runs on past the cut (`taskq::whole_text_from_journal`). A text cut at
  120 characters reads nothing of its own: taskq before rev 5 cut every description there, and
  those journals hold only the cut copy. A journal written before 0.83.2 holds only the cut copy,
  and the row keeps it. The row keeps no record id, so the latest such text wins even when the
  transcript did not see it (a subagent's or a script's later edit of the same task). A cut copy
  heard from another session's record (an echoed journal line) is never filled, since only this
  session's records are read. Notes, outcomes and criteria are not on the panel's rows. No journal
  here held a text past the cut when this was written (2026-12-15: none of about 114k records in
  four journals), so what the panel shows today is unchanged.
- **Cost.** Only a transcript with an unheard call, or a row holding a description cut at 8 KB,
  reads anything: once per queue per load, as the design set. A journal is read again for a
  transcript only once it has lost another call or heard another record cutting a description at
  8 KB (the two counted apart; `TaskList::cut_heard`, #s1079), or after ten minutes (`KEEP`), kept
  by the journal and the transcript's path, so a subagent's losses read for themselves: the shared
  journals here were 15 MB (a quarter second a read) and 79 MB (1.4 s), and the monitor builds the
  view on every pull. The cut records are counted, not the rows holding a cut: counting rows kept
  a stale read for up to ten minutes when a description was replaced by one that differs only past
  the cut (the same cut copy, so the old whole text showed) or when the cut moved to another row
  (as many rows cut, so the new one stayed cut). A row whose whole text no journal holds (one
  written before taskq 0.83.2, an echoed record) stays cut, and reads the journals again every ten
  minutes while it is viewed, as a lost call does. A read takes no lock on the queue and never
  fetches. A `taskq` that takes over five seconds is given up on through `probe::run_bounded_env`,
  and every later read while it still runs gets no answer at once, so a hung queue holds a view up
  once. A read that fails or prints nothing keeps what the last one found, and one that printed
  part keeps it besides, so recovered rows never blink out of a live page. One read per journal
  for every transcript was weighed and left: it would hold the journal's whole text (79 MB) in the
  monitor to save reads that only a transcript with a lost call makes.
- **Limits.** A queue in another repository the session wrote to (`cd ../x && taskq …`) is not
  read. On another machine (the fleet) a shared queue's records are there if that machine accepted
  the queue, as fresh as its last fetch, and a repository's own queue's are not. A create run in
  the background that taskq refused takes the next new task's create record within five minutes
  of its result (a subagent's create), since a create names no task to follow. One whose record
  came later than that is not placed, a create chained after a long job in the same background
  command included (`(cargo test; taskq create …) &`). That is a choice (#s1082): a create's
  record names no task of the call's, so a wider window would take more subagents' creates for
  the call, and such a chain is rare (judged, not measured); the session may still hear the
  record when it reads the job's output (the case:
  `a_background_create_takes_no_create_record_written_long_after_its_result`). A task a
  background call named takes the first record of that task from the call's start on, however
  much later. That is a choice too (#s1082): `cargo test && taskq done s5 &` may run for an
  hour, and the record names the task, so what can be mistaken for the call's is only a later
  record of the same task under this session's id (a subagent's or a script's, after taskq
  refused the call), and the row then moves only to the session's last word on that task (the
  case: `a_record_made_after_a_lost_call_returned_is_its_own_only_when_it_ran_in_the_background`,
  a record twenty minutes on). Reading a command line for a job sent to the background is a
  scan, not a shell: an `&` inside a group or loop that is not itself sent there (`( taskq done
  s5 & )`, `{ taskq done s5 & }`) is missed, as before #s1076; `taskq done s5 & wait`, an `&` in
  a comment and a heredoc's line are taken for one; and it holds for the whole line, so a
  refused create in the foreground beside a background job is read as run in the background,
  and takes a new task's create record made after its result (the cases:
  `a_taskq_call_runs_in_the_background_only_in_a_job_the_shell_sends_there`, and for the whole
  line `a_foreground_create_beside_a_background_job_is_read_as_run_in_the_background`). A
  `$'…'` string holding `\'` hides the `&` after it, so a create sent to the background there is
  read as refused and takes no record (the case:
  `a_dollar_quote_holding_an_escaped_quote_hides_a_background_create_s_ampersand`); where that
  `\'` is the line's only one, the line is not read at all. A cut text whose
  whole copy is in no journal this machine reads (a journal written before taskq 0.83.2, a queue
  in another repository) stays cut.
- **Hermetic.** `CLAUDE_REPLAY_TASKQ` names the `taskq` to run; `none` reads no journal, the file
  included. `.cargo/config.toml` forces it for every cargo run, and `scripts/gate/gate-dir.sh`'s
  `render()` sets it for the byte gate, whose fixtures are real sessions whose ids sit in this
  machine's journals. A test that wants the fallback passes a stand-in `taskq` to
  `session_task_view_with`, which answers by verb (`history --shared`, `list --shared`).

## The shared queue's status (#s1068)

A repository's own queue gives its rows their status outright (`enrich_from_queue`): its files are
where a task's current state lives. A shared queue has no files to read: it is a git notes ref in a
store repository, and only taskq reads it. A shared row kept what the transcript last heard, so a
claim the session released out of sight (a script's `taskq release`) showed in progress for good.

- **What is read** (`taskq_journal::shared_tasks`): `taskq list --shared --all --json
  --repo=<the repository>`, every task of the queue as this machine last fetched it, kept to its
  id, subject, status and `updated_at`. Only for a session with a shared row (`s` and a number),
  with a `taskq` named.
- **When it is taken** (`tasks::status_from_shared`). A shared copy is only as fresh as its last
  fetch, so taking it outright would undo a `done` the transcript heard, viewed on a machine that
  has not fetched it. The fold keeps when the transcript last heard of each task
  (`TaskList::heard`, `TaskOp::TaskqSeen`, which moved `FOLD_VERSION`): a heard record's own time
  (taskq's clock, which `updated_at` carries for the same change), or the call line of a state
  verb whose command gave the status, where its record was lost; a record the journal fallback
  placed counts at its own time. The queue's status is taken where its `updated_at` is at or after
  that time, in whole seconds, and where the subjects agree. Whole seconds because taskq's times
  carry no fraction and a call line carries milliseconds: compared exactly, a recurring task's
  `done` (a `run` record, back to pending) read completed when taskq wrote it in the call line's
  own second and pending in the next (round 2); in seconds it reads pending, as a repository row
  does. The cost is that a stale copy changed in that same second is taken too, which taskq's
  times cannot tell apart. A row with no such time, or no subject (a stub a lost
  `cd ../x && taskq done s8 > /dev/null` can leave, from another repository's queue), takes
  nothing; `enrich_from_queue` lets a stub match a repository task on its id. Only the status is
  taken, never a row. A cancelled task reads as pending, as its heard record does
  (`TaskStatus::parse`). `--dump` and `--dump --json` carry no task panel; the TUI and the pages
  do.
- **Cost.** 0.25 s and 11 MB for this repository's 1,076 tasks (taskq 0.83.11, 2026-12-15). What
  a read found is kept for ten minutes (`KEEP`) by the queue (its repository root), so every
  transcript of one queue shares it: at most one read per queue per ten minutes in a process (the
  monitor, the TUI, `--dump-html`). A read that fails, prints nothing, prints what is not a
  listing (a repository whose shared queue this machine never accepted) or lists no task (the
  probe takes a failed `taskq`'s output too) gives what the last one found, or nothing, and waits
  the same ten minutes. Only line 1 is read, where taskq's help puts `--json`'s result. A status
  changed out of sight shows within those ten minutes; what the transcript hears shows at once.
  A worktree is a repository of its own here, so each reads its own listing; what no transcript
  asked about in ten `KEEP`s is let go at the next read. Two pulls at the end of a keep time can
  each read once, and the probe gives up on a `taskq` whose last call hung until it is reaped, a
  `history` read and a listing alike (`probe::run_bounded_env`): both were judged not worth the
  machinery in round 2.
- **Limits.** `taskq list` has no filter by id, so a read is the whole listing; asking taskq for
  one would be a contract change for its owner. A command that taskq refused still gives its
  status (as before) and, at its call's time, outranks an older listing. A task renamed out of
  the transcript's sight no longer agrees with its row, which then takes no status from the
  queue. Every record moves `updated_at` to its own `ts`, a `log` too (checked on taskq 0.83.11,
  and again on 0.83.16), so a log the transcript heard after a release it did not counts the
  release. taskq does not document that: a listing whose `updated_at` is missing or not a string
  gives that task no entry, and one that stopped moving gives no status, so either way a row falls
  back to what the transcript heard. A lock such as `#s73` the session claimed and released shows
  in progress while another agent holds it, as a repository queue's row does. The cases:
  `a_shared_row_takes_the_queue_s_status_where_the_queue_changed_it_after_the_transcript`,
  `a_recurring_task_s_done_reads_pending_whatever_second_taskq_wrote_it_in` and
  `a_shared_listing_is_kept_and_a_failed_read_gives_the_last` (`taskq_journal.rs`), and
  `a_shared_row_sets_the_heard_time_against_the_queue_s_in_whole_seconds` (`tasks.rs`).
