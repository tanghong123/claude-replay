# Which process runs which session

How the index links a live process to its session: process records, moved and parked sessions, one-shots, workers, side sessions, forks and branches, the bounded probes, and core's `session_processes`. Which panes may then be typed into is in `sending.md`. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**Which process a session is linked to** (#269, `index.rs` `link()`) decides liveness AND whether
the compose box appears, and Claude Code 2.1.278 changed the shape it has to read: the session's
engine runs detached in a `claude --bg-pty-host … -- … --session-id <uuid>` and what sits in the
tmux pane is a `claude attach <8-char prefix>` CLIENT; `claude daemon run` supervises and INHERITS
the client's `TMUX_PANE`, and `bg-spare` ptys wait pre-warmed. The rules, each measured: a session
is named by a whole argv TOKEN (`--session-id`, `--resume <uuid|path>`, `attach <prefix>` when
exactly one known session starts with it) and never by a substring — a background job's scratchpad
path carries its session's uuid, and `argv.contains(sid)` once "confirmed" a session onto that
`bash`, detached, while the agent sat in a pane; among processes naming one session the
best-HOSTED wins, so the pane's client beats the engine; helpers (`daemon`, `bg-pty-host`,
`bg-spare`, and any `codex app-server`, read after Codex's options, #s1014) are never directory
candidates and read as detached whatever pane they inherited (the app's server sits wherever its daemon first started,
`~/code/codex_test` on two boxes, and on diablo it kept a Codex CLI session a week idle reading
stalled, so lighting "needs you"; a thread it runs links by the rollout it holds open); and
**a lone agent process in a session's directory is paired, confirmed** — the owner's rule
(2026-09-23), amending the probe's "never a cwd guess": with one process there is one pane, and the
label self-corrects on the next append. Two processes in one directory stay a pick (`ambig`). A
process is a candidate only for sessions of its OWN agent (#s59, `serves`): a Claude pane beside a Codex
pane in one repo had the Codex process (the lower pid) linked to the Claude session, unconfirmed and
unwritable; an exe the monitor cannot place (an extra pattern) stays a candidate for any agent. The send
gate's "another live session in this project" counts the same agent only, for the same reason.
**A session its agent's desktop app wrote takes no process from its folder** (#s1296, `app_wrote`): the app's
own processes run it. The Qoder app and the Qoder CLI write into one store, and a `qodercli` started plain
names no session. By the folder alone, and by growth where the app's session was the one seen writing, that
process went to the app's session whenever it was the newer one: that row showed the CLI's pid, and the CLI's
own session read as run by nothing. (No prompt went to the wrong one: nothing is sent to a Qoder session.) So
such a session is no candidate in the directory and proves nothing by growing. Which client wrote last is read
(`written_by`) only for a session whose folder holds a process of its agent, once for each content of the
transcript. One taken up in the CLI is the CLI's from its first prompt there that names its client, and until
then takes no process. A CLI before 1.1.88 names none, so a session of the app's taken up in one stays the
app's by its files: with the app closed, a call open in it says Exited abnormally though that CLI runs it. That
takes a new app and an old CLI, and what is read today doesn't tell it from a turn the app left cut off: the
newest prompt then names no client and is passed over. No such file has been seen, so whether another key would
tell isn't known. A session whose file names no client at all is matched as a CLI's is. A process that names the session in its argv is its
own whoever wrote it. The app's own process is the last a folder's session is matched to: beside a `qodercli`
it had won by its lower pid.
**Two processes that name no session, in one folder** (#s1296, `beside_the_newest`): the newest session takes
one, as above, and each process left over may run one of the others. Which can't be known, so every one of them
that wrote since such a process started is judged by its files (`process_beside`; `session-list.md`, "A desktop
app's session is judged by its files"). A first version gave each process to one session, the newest first, and a
session at work still said Exited abnormally once a newer one had ended its turn. The price: a turn cut off in
that folder says "Last updated …" in place of Exited abnormally, and a question left open says it waits, for as
long as the second process runs. Such a row has no `pid` and no compose box. Before, it read as run by nothing. A
session last written before every process left over started still does. One whose turn ended with a question or a
failure keeps that word until an hour after its last record, though it was quit, where alone in the folder it says
it has exited. This holds for any agent, but a Claude Code or a Codex process says which session it runs, so today
it is Qoder's CLI that it is for. One exception: when the `ps` that verifies Claude Code's records gives no answer
(`claude_registry::scan`), only one whose arguments name a session says so until the next look that works, ten
seconds on at the soonest. A Claude Code session the person stopped is then read as unfinished (`session-list.md`,
the same part). How often a
`qodercli` runs plain beside another isn't measured: none of our machines runs one (2026-12-26).
**A conversation MOVED to a new session keeps its pane** (#s294): Claude Code 2.1.312 moves an idle
interactive session into a daemon background job under a new id with nothing typed, and ends the old
transcript with `continued-in` (`continuedInSessionId`, read by the adapter's `continued_in` when no
`user` or `assistant` record follows it: the move's own `queue-operation` enqueues may, and the index
believes it only when it is dated no later than now and the file's last write). The pane's process
keeps `--resume <old>` in its argv and now shows Claude Code's background-session view (the
`claude agents` list, the new session's job preselected), while the job's engine is a `bg-spare`
whose ARGV names nothing (its own `sessions/<pid>.json`, `kind: bg`, names the new session); the pane
process's own record keeps the old `sessionId` and gains `parkedJobId`, the new session's first eight
characters. So `Moves::chain` gives a process naming the old id to the new session, through a move of
the same agent, only when it started no later than the move (one started after chose the old id
itself) AND its own record, verified against PID and process start, names the old id and the job AND
that job's `<claude home>/jobs/<parkedJobId>/state.json` names the whole new session (`job_hosts`:
the prefix alone links nothing); confirmed but not `named`. An `attach` prefix of the old id follows
the same way. `Moves` is built once per scan (`State::moves`). The old session is finished: out of
the directory rule and the growth proof (`continued-in` is no activity), its row says `continuedIn`,
and its resume is refused (`ContinuedElsewhere`, it would fork the conversation off at the move) —
both read from its OWN `continued-in`, so they hold before the new session is indexed. **A parked pane
is sent to for no session** (#s294 third review, `pid_parked`, `PaneParked`): in that view the reader
can go back to the list and open ANOTHER job, and neither the record (which keeps `parkedJobId`) nor
herdr says which job is open, so while its record verifies a process carrying `parkedJobId` is never
`injectable`, offers no pane send and no dialog, whether or not its chain could be followed (a record
that does not verify is no record, its `parkedJobId` included, and the argv and directory rules apply
as before). **Nor does herdr's status decide any session's state there** (#s349): the new session
keeps the process for liveness alone, and a parked pane's rows are left to the derivation. Measured
on Claude Code 2.1.318 with herdr 0.9.5, the real client in a scratch home and herdr server against
a fake API on the loopback: herdr reads the screen, and the job list draws an input of its own, which
it reads as idle (`live_prompt_box`) with the session working or waiting, so the shipped monitor
showed a busy session as idle by herdr; a job opened from the list shows THAT job, so a dialog of
another job read `blocked` with the session idle. Which id herdr names does not help: its Claude hook
reports a session only when one STARTS, so it keeps the old id, until a restart of the job's engine,
which inherited the pane's markers, reports the new one directly. The session's own wait is in its
engine's record (`kind: bg`, `status: waiting`), which the derivation reads, so a question behind the
list still reads as one; a turn's end reads about a minute late (`GROW_LINGER`), as it does for any
session herdr does not decide. **`parkedJobId` lasts as
long as the process**: Esc back to the conversation (typing there reaches the job's transcript),
opening a job, `/resume` and `/exit` there (each runs in the job's engine) and stopping or deleting
the job all left it set, and only the process's exit removed the record. So such a pane looks like any
other and stays unsendable until then. The client's code also clears the field when `claude agents`
returns as a child process and when the process itself switches session; neither was measured (the
child path sits behind a flag, on in-process by default, that needs a login to change). A record
without the field is an ordinary pane.
Recency and ambiguity are selected per agent and exact cwd (#s250); a configured executable
whose kind is unknown keeps the shared scope. Explicit argv/open-transcript links, retained
growth proofs and time-paired workers do not compete for the newest unnamed session, and
their PIDs are reserved from directory matching. Growth cannot borrow another session's
explicitly owned process. If the only interactive candidate names a different session or
holds its transcript open, the index retains that contradiction and marks that session's link
unconfirmed, withholding both sending and restore-consent following even after growth stops.
The fence clears when that process leaves its cwd or the old session grows again. Like growth
proofs, these observations stay in the monitor's memory from scan to scan and are lost on a
restart: no durable session-identity registry.
**A plain `claude` is linked to its session by the process's own record** (#s258): a `claude`
started with no session flag names nothing in its argv, so when it went back to an older session
(`/resume`) while newer transcripts sat in its directory, the directory rule gave its pid to the
newest one and the session it was really running read as finished, with no compose box — seen on
macOS with Claude Code 2.1.309–2.1.310, beside another live Claude in the same repo. Claude Code
writes `<claude home>/sessions/<pid>.json` for each process (the home as `apply_session_files`
finds it) naming `sessionId`, `pid` and `procStart`, the text of `LC_ALL=C TZ=UTC ps -o lstart=`
(read from the 2.1.312 client's code, which has no platform branch for it; not yet seen on a Linux
host). `claude_registry.rs` (claude-replay-core's since #s889) believes a record only while that pid has that
start (one bounded `ps`, the scan's 15 s), and then its session wins over the argv, a growth proof
and the directory rule, including after a switch; the row says `pidSource: "claude-registry"`. A
growth fence (#s250) is still recorded against the session the argv names while a record names
another, because a scan that cannot read the record (that `ps` over its bound, a file caught
mid-write twice) falls back to the argv; a record naming the fenced session lifts it. A
record that does not verify — a start that differs, a file caught mid-write (read once more), one
over the client's 256 KiB — is no record, and the argv and directory rules apply as before. A
session growing in the directory is not proved onto a process whose record names another one, a
proof is dropped once the record contradicts it, and only a later write proves it again. A process
whose record names a session no row has yet (its transcript not indexed) occupies its project;
helpers (whose record names a session with no transcript) and a process of unknown cwd do not.

**A one-shot (`claude -p`/`--print`) is headless and pairs by TIME** (#s50): knack's coordinator
starts workers from its Bash, all in one repo, each inheriting the coordinator's `TMUX_PANE`, and the
directory rule gave a process to the newest session only — so a worker deep in a long command lost
its process and read "exited with Bash pending" until its next write. A one-shot starts a NEW
session (entrypoint `sdk-cli` in its head) whose first record lands within a second of the process
(measured 0.7–0.9 s; `ps -o etime=` gives the start), so `pair_one_shots` gives each the earliest
unclaimed one-shot session of its cwd that began in its window (3 s before, 60 s after), confirmed
unless another one-shot could have taken it instead; a paired session is neither the directory's
newest nor a sibling, so the coordinator keeps its own pane. A one-shot's prompt is in its argv, so
only `--session-id`/`--resume` name it; and whatever linked it, its terminal is Detached — a send
into the pane it inherited would type into the coordinator. **A `-p` in an interactive launch's
prompt makes no one-shot** (#s301): `ps` joins argv with spaces, so `claude … "… mkdir -p counts …"`
read as one, and its session was never linked (no liveness, no send, no dialog). The process's own
record decides where it exists (`apply_session_files`): Claude Code writes `<claude home>/sessions/
<pid>.json` (the home from the process's `CLAUDE_CONFIG_DIR`, else the one above the projects
store, `~/.claude` unless `CLAUDE_PROJECTS_DIR` moves it) with `entrypoint`
`cli` for an interactive launch and `sdk-cli` for `claude -p` (measured, 2.1.312; both say `kind:
interactive`), believed only when it names the pid and began no earlier than the process. A one-shot
writes it only once under way, so until then the argv decides, the safe way. A Codex process is a
one-shot when its subcommand (the first word that is neither an option nor an option's value) is
`exec`, its alias `e` or `review`, or the word `exec` stands anywhere, and never for a `-p`, which
is its `--profile` (#s326, codex-cli 0.165.0): `codex -p work` read as one was never linked to its
pane, and a `codex exec` an agent's Bash starts inherits that agent's pane as a `claude -p` does.
**A headless worker lives in its starter's Agents pane, not in the session list** (#s53, the owner:
"keep them under agents outline pane, and don't put them on main session list"). Claude Code exports
its own session id into every Bash command (`CLAUDE_CODE_SESSION_ID`, with
`CLAUDE_CODE_CHILD_SESSION=1`), so a worker's ENVIRONMENT (`apply_env`, `ps eww`) names its starter
while it runs. `bank_started_by` (before `assemble`) records the edge for
a ONE-SHOT session only — an interactive session started from an agent's Bash is the owner's own —
and keeps it in `<cache_root>/started-by.json`, so a restart or a finished worker keeps it. Since
Claude Code 2.1.329 the worker's transcript says so too (#s653): its first line, `derived-from`, names
the starter `via: subprocess` (the adapter's `launched_by`), so a one-shot the monitor never saw run
is its starter's as well; and a one-shot session in another session's scratch (#373) is that
session's worker with no sighting at all. A row
carries `startedBy` only when the starter is a row here, and `brief` (the first line of its first
prompt: a worker's own title is its project's). The app shell leaves such rows out of the tree and
its counts, lists them in the starter's Agents pane after its sub-agents (`data-worker-session`, the
same descent, so the parent control leads back; a linked worker falls back to `startedBy`), and the
send gate does not count a session's own worker as "another active session". **A Claude desktop
side session is listed under the session that started it** (#s340, Hong's yes on #s342): the desktop
app shows a session started from another (an agent's `start_session`, or a "btw" side question the
person forks) as its child, and its own store says so, `<store>/<account>/<org>/local_<uuid>.json`
(measured, desktop 4.4212.0 hosting Claude Code 2.1.309: `sessionId` the desktop's id,
`cliSessionId` the transcript's, `spawnedFrom.sessionId` the starter's desktop id), while the
transcript names no starter. `desktop_sessions.rs` reads that store read-only and tolerantly
(`CLAUDE_DESKTOP_SESSIONS_DIR`, else `~/Library/Application Support/Claude/claude-code-sessions` on
macOS; a record re-read only when it changes; anything unreadable skipped; on the process clock),
and a row carries `sideOf` when its starter is a row here and not of its own fork family (a forked
side question already draws under its family, once). Unlike a worker it stays in the list, a session
the person writes to: the app shell draws it right under its starter's family, marked ↳ and indented
by depth, in the tree, the flat list and a phone's drawer (`nestSideSessions` in `session-list.js`),
the group taking its earliest member's place, so an active side session lifts an old starter rather
than sinking behind "Show N more"; a starter the session filter leaves out, or one in another
project, leaves its side session listed on its own
(`the_app_shell_nests_a_desktop_side_session_under_its_starter`). A Claude fork's own `derived-from` names its parent `via: fork` (Claude Code 2.1.329+,
#s653), read by the adapter's `fork_origin`; for an older fork its engine (`--fork-session --resume
<parent.jsonl>`) is the only marker, and `note_forks_from_argv` is how one joins its #142 family.
**A BRANCH joins that family through its copies** (#s854, client 2.1.337's `/branch`): the new
session opens holding copies of the parent's records, each the parent's record whole with its
`sessionId` rewritten and `forkedFrom` (`{sessionId, messageUuid}`) added, and its own
`derived-from` records sit PAST the 64 KB head (the first at byte 414,060 of the one branch session
measured), so `forkedFrom` is the only name of the parent in reach. `fork_origin` asks three
questions of that head, which it reads ONCE since an ordinary session answers `None` to all three:
`forkedFrom` on a copy, then a `derived-from` entry via `fork`, then one via `branch` — in that
order, because a branch OF a fork inherits its parent's `fork` entry, which names the GRANDparent.
A branch's inherited entries are known as a fork's are (#s800): the rule takes the last entry via
`branch` as a second parent beside the last via `fork`, and both read a via and never a position,
since the list grows as the session compacts again (`[compact, branch]`, then `[compact, branch,
fork]`, then those and a second `compact`). The two parents are a UNION, which excuses one chain
more than #s800's wording: a fork OF a branch excuses an entry naming the grandparent its inherited
`branch` entry names, where a fork of a fork still reports it. The copy marker is in the record-key
census under `attachment`, `user`, `system` and, since copied replies were measured carrying it
(#s1005, first met on a record of 2.1.345, though a copy keeps its parent's `version`),
`assistant`, so one on a record type nobody has seen carry it still reports. The record parser
leaves it unread on a reply: the reply's `requestSessionId` already names the parent, where its
cost is counted, and the branch's parent lookup (`forked_from_in`) reads the marker on a record of
any type. The cases are `a_branch_names_its_parent_through_forked_from` (the measured
shape, a carrier past the head, a mention in text),
`a_branch_of_a_fork_takes_its_direct_parent_over_an_inherited_entry` (the order, which both
reorderings fail, plus a copy whose `sessionId` was never rewritten, which still names its
parent, and a marker naming the file itself, which names nothing), `the_2_1_337_branch_entries_are_known` (the inherited entries, the union and its
two branch analogues), `a_branch_copy_marker_is_known`,
`a_claude_branch_joins_its_parents_family` and
`the_session_list_draws_a_branch_in_its_parents_family`. Diagnose against the
machine, not the API: `term`/`injectable` describe the process the row was LINKED to, so a false
link reads exactly like a correct refusal — `tmux -L <sock> list-panes -a` and `ps -axww` first.
**The scan's probes are bounded and read paths whole** (#s266, from collab #s298): each `ps` and
`lsof` gets 15 s (`run_bounded`), after which the scan goes on without that source — `lsof -p` once
sat 210 s in the kernel on Chromium's network service and the page on "Scanning sessions…" — and
while one program's abandoned probe still runs no other starts, since a child stuck in the kernel
cannot die; and `ps` joins argv with spaces, so an absolute first word naming no file is joined
back until it names one (`exe_path`): ChatGPT's `…/Codex Framework.framework/…/Codex (Service)`
had read as `codex`, an agent.

**Which sessions a live process runs now is core's** (#s889, for agent-metrics' badge, agent-metrics
#s1754): `session_processes::SessionProcesses::scan()` looks once, through `probe` (the monitor's
bounded runner and its `ps`/`lsof` parsers, moved here so both share them, its `None` never read as
an empty answer), and `liveness(agent, id)` answers `Alive` (each process's pid and `lstart` start),
`Ended` or `Unknown`. A Claude process is tied by its verified record (`claude_registry`, moved here
from the monitor), a parked pane's record (#s294) to no session, and only while the job's engine is
seen running the session its eight digits begin; a Codex one by the rollout it holds open. A Claude
process is a `claude` in any case but the desktop app's own `…/Claude.app/Contents/MacOS/Claude`,
or an interpreter running a `claude` or Claude Code's `cli.js` (npm). Neither is one whose first
argument is `--chrome-native-host` (#s1159): Chrome keeps it running for the Claude in Chrome
extension, it runs no session and writes no record, and counted as untied it left every session not
found running `Unknown`, so agent-metrics could move no badge off an ended one. `Ended` is earned: only
Claude answers it, and only when every probe answered (a starts `ps` that leaves out the look's own
pid gave no answer) and every Claude process that could run this user's sessions was tied (root's
counts; a look as root ends nothing), since one untied process could be running any session; Codex
is alive or unknown until its processes that run a session without holding its rollout open are
measured. `SessionProcesses::reads_ended(agent)` names the agents a look can end at all (#s898),
so a caller tells a look that could not tell (an untied process, a probe with no answer) from an
agent it never reads ended; a test holds it to what a look that tied everything answers for every
registered agent. `SessionProcesses::current_session()` names the session the calling process runs
in, from the variable its agent puts in every command's environment (`CLAUDE_CODE_SESSION_ID`,
`CODEX_THREAD_ID`, and since #s1276 `ANTIGRAVITY_CONVERSATION_ID`), the nearest of those agents up
the parent chain deciding where more than one is set (one bounded `ps`; no answer is `None`), and `session_of(transcript)` the key a look answers a transcript's
session by: a Claude transcript's name, a Codex rollout's head through the look's own reading, none
for a Claude sub-agent, which runs in its root's process (#s898). Measured: the variable named the
nearest `claude`'s record, and 18 live records named sessions whose transcripts bear their names;
Codex's half is agent-metrics' reading, with no Codex on the machines measured.

**An Antigravity session is named with the one at its top** (#s1276, for the session a commit made
inside one belongs to). `current_session_with_root()` answers what `current_session()` does, and the
root where the agent says it: Antigravity gives a sub-agent's command the sub-agent's own id and the
top conversation's (`ANTIGRAVITY_ROOT_CONVERSATION_ID`), the same one however deep it is. `root` is the
session's own id in a top session and `None` where the agent doesn't say, so `None` is no word that a
session is a top one: Claude Code and Codex never say it. Measured with the command-line program 1.6.4
on macOS, for a session, its sub-agent and that one's own; not with the IDE.
- **One variable set answers with no probe, and Antigravity needs that**: it runs a command in a
  sandbox of its own unless told otherwise, and `ps` can't be run there (it is setuid). So an
  Antigravity started from Claude Code's or Codex's command, which has their variable too, gets `None`
  in its sandbox and its own session outside it. A Claude Code or a Codex started from Antigravity's
  command gets `None` too where it still runs in that sandbox. `sysctl` and `proc_pidpath` do read
  the chain in there; nothing uses them, since a program in that sandbox can't write outside the
  project's folder and the temporary ones either, so agent-metrics' hook could keep no record.
- **Its process is `antigravity`**: Homebrew's `agy` is a script that runs it in its place. The walk up
  the chain knows both names. The look does not: it can tie no Antigravity process to a session, so
  one is passed over, as neither a Codex nor an untied `claude`.
- **An agent on the chain whose variable isn't set is passed over** too, so it passes on its
  starter's, as it does where one variable is set and no probe runs.
