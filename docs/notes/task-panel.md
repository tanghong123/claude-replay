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
4. **The repository's own queue on disk** (`tasks::enrich_from_queue`): fills empty text, and takes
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
  records in it named. A result that comes back short records `TaskqUnheard`, and the call's id goes
  in `TaskList::unheard`. The usual cause is a pipe or a redirect (`| tail`, `| head`,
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

Agents were told never to pipe a mutation (CLAUDE.md's two taskq habits, which #s1050 drops once
this ships). Hong asked for the fix to live in the tools; di-agentdev's evaluation on agentdev
#s1784 chose this reader-side fallback, which changes no taskq contract.

- **Which records.** The queue's journal keeps every record, and its copy carries `session {id, name,
  link}`. Read are the records whose `session.id` is the transcript's session id
  (`discover::session_id`), made between the transcript's first timestamp and its last write.
  Journals: the repository's `tasks/journal.ndjson`; `taskq history --shared --ndjson --repo
  <folder>` (plain `history` reads the local queue, and printed nothing for a shared one); and the
  person's, `--user` and `--user --local`. A record without `session` (taskq before 2026-10-05)
  never matches.
- **What they may change** (`taskq::recover_from_journal`): the records are replayed into a scratch
  fold. A task the panel lacks is added whole, its status included. A row the panel has gets text it
  lacks, and its status moves to the journal's last only when the journal passed through the status
  the row shows and went on from it. A status the journal never reached stays: the journal may be
  older than the transcript (a box that has not fetched, a transcript copied from elsewhere) and
  has not seen a `done` the transcript heard. Measured on one real session (2026-12-14): 95 rows
  added, 81 of them creates whose records were piped away and 14 tasks the session moved with the
  id in a variable; and of the 163 rows the session's journal covered, 48 showed a status other
  than its last record's, 47 of them claims released since (often by a script whose taskq calls the
  transcript never shows), which the rule moves. A stale journal can still move a task reopened
  since back to what it was before.
- **Cost.** Only a session with an unheard call reads anything. A journal is read again for a
  session only once it has lost another call, or after ten minutes (`KEEP`): the shared journals
  here were 15 MB (a quarter second a read) and 79 MB (1.4 s), and the monitor builds the view on
  every pull. A read takes no lock on the queue and never fetches. A `taskq` that takes over five
  seconds is given up on through `probe::run_bounded_env`, and a read that fails or prints nothing
  keeps what the last one found, so recovered rows never blink out of a live page.
- **Limits.** A queue in another repository the session wrote to (`cd ../x && taskq …`) is not
  read. On another machine (the fleet) a shared queue's records are there if that machine accepted
  the queue, as fresh as its last fetch, and a repository's own queue's are not. A subagent shares
  its parent's session id, so a task a subagent created while the parent's call was lost can show on
  the parent's panel. Text past 8 KB, and notes, outcomes and criteria past 120 characters, stay cut
  unless Hong takes the whole-text journal (#s1052).
- **Hermetic.** `CLAUDE_REPLAY_TASKQ` names the `taskq` to run; `none` reads no journal, the file
  included. `.cargo/config.toml` sets it for every cargo run, and `scripts/gate/gate.sh` for the byte
  gate, whose fixtures are real sessions whose ids sit in this machine's journals. A test that wants
  the fallback passes a stand-in `taskq` to `session_task_view_with`.
