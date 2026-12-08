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
plan's approval. **herdr's own status decides where herdr can see** (#s238, Hong: "herdr's status is very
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
while a tick has wanted that server in the last 30 s, an answer standing for 10 s), so a tick never
waits on herdr and an answer is never a page poll old; an answer asked BEFORE the transcript's last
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
