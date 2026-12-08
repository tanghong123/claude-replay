# The compose box

Writing to a session from the page: the dock's compose mode on a phone, the desktop box, the line that says where a message goes, a resume's first seconds, and Codex native mode's composer. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**The compose box is the dock's third mode** (#s39,
`design/phone-landscape.md` §3.5c, the owner approved the mockup): with write mode on and a writable
session, a ✎ circle (`#dockCompose`) joins the dock beside search in place of the floating compose
button; a tap turns the dock into the reply box — the SAME `#composer` and `ControlStore`, restyled on
a phone (its head and foot `display:contents` in a grid: ✕ at the left, the field growing with its
text to five lines with ↑ inside it, a `.compose-note` above with the box's one line) — riding the
keyboard by `--phone-kb` like the find pill, the toolbar, search and the jump stepping aside
(`#sessionView.composing`). Its ✕ keeps the draft and a dot on ✎ says one is waiting; on a wide phone held
sideways it spans the session's column (`a_phone_writes_from_the_dock_and_keeps_the_draft`). Held
sideways in Safari with its tab bar, the 16px the keyboard leaves (#s287) cannot hold the box, which
sits above it under Safari's bars while the keyboard is up (measured #s570, iPhone 17 Pro on iOS
26.4): what is typed still lands, and once the keyboard is down the box is back whole with its
draft, ✕ and send in reach. Upright the box, ✕ and send stay in view with the keyboard up.
**The box says where a message goes in ONE line and stays open after a send** (#s236, Hong: "keep the
entry dialog open", "too much info", and it said tmux for a herdr pane): `composeTargetLine`
(`control-store.js`) gives "Types into herdr" (no pane id, #s297, Hong: "just show herdr is enough"),
"Types into tmux pane %3" or "Resumes this session", the desktop's caption (amber for a live pane, beside the session's name alone) and the
phone's note alike, and the reference shell's "Write to this session ·", static "· writes to live
tmux" and inert "＋" are hidden in `production.css` (the generated files untouched). A send that goes
empties the field and keeps the box (and, on the desktop, the focus); one that is refused keeps the
draft; only ✕ closes it. **A resume is watched as it starts** (#s247, `control::watch_resume`): the
agent's stderr is drained and its first 3 s watched (a session it cannot find fails in 0.7 s for
Claude Code, 2 s for codex, measured), so one that stops is the send's answer, its exit status and
the end of what it said, where the page used to say "Resuming the session"; one still running is
left to run and reaped by a thread of its own, its late failure one stderr line (the status, never
its output); the prompt is never sent twice (`a_resume_that_fails_as_it_starts_tells_the_page_why`,
a fake `claude` on the monitor's PATH).
**On a desktop the open box keeps to the session's reading column** (#s245, Hong: it was centred on the
whole workspace, so with the right pane open it lay over the outline, and stood 169px tall over the
transcript's end): `placeDeskCompose` (`session-view.js`) sets its edges from the transcript's text width inside
its column; it is one caption line (name, target, a pane grant's revoke, ✕; the name gives way first)
over ONE line of field that grows with the draft, at the box's current width, to a cap (a share of the
column) and then scrolls; the transcript's end is padded above it (`--compose-room`), a reader following
the end is kept there (`convergeBottom`) and one scrolled up is not moved, the jump to the end rides
above it. Native mode lays out its own
(`a_desktop_compose_box_keeps_to_the_session_column_and_grows_with_its_draft`).

**Codex native mode's composer is resident** (the owner): once native mode is
enabled, its compact composer stays visible on desktop and phone with no close action;
thread text and image drafts belong to the selected thread. The ordinary writer keeps the
dock's close and reopen, and the generated reference shell is untouched.
