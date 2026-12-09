# The QoderWork family and Qwenwork

One family of adapters for QoderWork, Qwenwork and Qoder, and Qwenwork's opencode chats mirrored as transcripts. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**The QoderWork family serves an agent DERIVED from
it** (#358): Qwenwork (QwenWorkCN, `~/.qwenworkcn`) writes the same store layout, sidecars and
title database under its own names, so `agents/qoderwork/discover.rs` takes a `Home` (agent,
dot-dir, App Support name, `*_PROJECTS_DIR`/`*_DB` overrides) and one macro defines both
adapters. The family's `runtime-config` head is QoderWork's alone at the sniff level, so
Qwenwork is Qwenwork only by provenance (a file under its store; one outside reads as
QoderWork), and its own head rows (`runtime-config`, `workspace-directories`,
`worktree-state`, `active-leaf`) are known to the family's adapters only (`decode_line_known`,
#359), and to the Qoder adapter's, since the Qoder desktop app writes the family's records into
the Qoder store (#s468). A hermetic test points `QWENWORK_PROJECTS_DIR` (and `QWENWORK_DB`) at its scratch like
every other store, or it reads this machine's real sessions.
**Qwenwork's opencode chats are MIRRORED** (#s657): Qwenwork picks an engine per chat, and a chat
on its bundled opencode engine writes no JSONL, only SQLite (`~/.qwenworkcn/.harness/flash-cli/
qwenwork/qwenwork.db`, an append-only `event` log in opencode's schema). `agents/qoderwork/
opencode.rs` writes each such chat out in the family's own record shapes, at `<cache home>/
qwenwork-opencode/projects/<slug>/<chat uuid>.jsonl` (0600; the cache home is the engine's
`cache_home`, the one rule), so every reader, and every tool that reads a row's `path`, takes it
as any other transcript. A chat is read through its current binding (`current_binding`, #s942):
the bound engine session (`engineSessionBindingV1`), or the generation a turn runs in before the
app binds it (`engineSessionCandidateV1.binding`, the same keys) when nothing is bound or it is a
later generation. Measured on denali, a new chat whose first turn never ended had a candidate
alone and no mirror, and a chat's newest and largest generation sat in a candidate beside its
binding. While the candidate is pending, the session its binding names is still the chat's own
(`Chat::bound`, #s945): counted as a known generation, never a neighbour's spare. That chat's folder
held its generations 2 and 3 and not 1, so with no joins (a fresh mirror cache) 1.634.0 mirrored the
candidate alone and the bound generation was counted nowhere (agent-metrics #s1830).
The family's listing brings the mirrors up to date (at most every 2 s)
and lists them beside the store; the projection only grows as the log does, and a removal builds
it again under a new first line. A chat's engine sessions are joined only where the folder or
the app's binding says whose they are. With `QWENWORK_PROJECTS_DIR` moved (every test), the
engine database and the mirrors are found beside it; `QWENWORK_ENGINE_DB` and
`QWENWORK_MIRROR_DIR` move each alone (a folder that variable names is written in only if it was
new or empty, and is marked so, since prune deletes by name).
**A task call's child session is a sub-agent** (#s659): mirrored in the family's layout,
`<chat stem>/subagents/agent-<child id>.jsonl` on the sidechain, with `agent-<id>.meta.json`
naming the call (`toolUseId`), so a call still running links to its child in the Agents pane and
the sweeps and the monitor's cost read it with the store's sub-agents; a child the chat no longer
has loses its files. A chat deleted in the app (its `sub_chats` row gone) or moved to another
folder loses its mirror at the next refresh, judged on a second, whole read of every chat id
(one that fails or misses a chat the first read had removes nothing). A chat that grew is read
past its last position only and its mirrors appended to, from projectors this process keeps;
the whole log is read again where only it can say (an earlier generation moved, a removal, a
call naming its child only now, a position that went back, a session's version changed, a file
this process did not leave, a failed write), and a new process reads each chat whole once, as
nothing of it is written down. The projector takes a log in pieces as it takes it whole, and
`a_log_taken_in_pieces_writes_what_it_writes_taken_whole` holds it.
