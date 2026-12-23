# Typing into a pane

Which panes may be typed into and when (another session beside it, an agent below another, the terminal's foreground, a dialog open), the tmux and herdr sends and what each reads before typing and before Enter, images through herdr, and answering a dialog from the compose box. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

A send into a pane beside another live session in the project is allowed only for a HERDR pane
whose process's record names the session (the owner's decision s271: herdr checks the pane's session
again before typing; a `claude` started through a pty wrapper in tmux inherits its starter's
`TMUX_PANE`); a tmux pane and background resume keep the one-live-session rule. That check holds
only while one agent reads the pane: a `claude` an agent starts from its Bash through a pty wrapper
inherits the herdr pane as well, and herdr's record of the pane then names the child's session. So
a herdr pane whose process runs below another agent process, or that holds another agent process
that is a `claude` or runs below no other agent (a `codex` the pane's shell runs while its `claude`
is suspended; herdr's record still names the suspended session), is sent to for neither session, in
any directory (`pane_shared`). A `codex exec` or MCP Codex the agent itself starts does not
count: only a `claude` rewrites herdr's record of the pane. Nor does a one-shot an agent starts (a
`claude -p` worker reads no pane, #s332); but one the pane's own shell runs does (a `codex exec`
or a `claude -p`, #s333 review), since what is typed waits in the terminal for that shell to run as
a command, and so does an agent the pane's shell runs in the background, for as long as it runs.
In a tmux pane too, a process that runs below another agent process is never sent to (#s318): a
`claude` or `codex` an agent's Bash starts through a pty wrapper inherits `TMUX_PANE`, and in
another directory, the lone agent there, it was linked to its session and offered the send, which
typed into its starter's input, with no check before typing to stop it. So
`apply_nesting_ttys` reads the parent chain whenever an agent carries a pane marker of either
kind; the starter keeps its send. And a tmux pane that
holds another agent process running below no other agent is sent to for neither session, as a
herdr pane is (#s333): a `claude` suspended with Ctrl-Z while the pane's shell runs `codex` in its
directory, or `claude` in another, would type into the foreground agent, which the
one-live-session rule (same agent, same directory) does not see. Unlike herdr, a `claude` below
another agent is no tmux sibling: the pane's input goes to its starter. **A tmux pane is sent to
only while its agent holds the pane's foreground** (#s335): an agent suspended with Ctrl-Z, or put
in the background, leaves the pane to its shell, which would run the prompt as a command. The scan
reads each agent's `ps -o stat=` (`+` the terminal's
foreground group, `T` stopped; measured in a tmux pane with Claude Code 2.1.314: `S+` at its prompt
and while a Bash call runs, `T` suspended, the shell then `Ss+`; codex-cli 0.166.0 the same), and a
row that has left the foreground is not offered the send (`PaneNotForeground`). Right before typing,
`control::tmux_before_typing` reads the pid's tty and state again and the pane's `#{pane_tty}`: it
types nothing unless the process holds the pane's own terminal in the foreground, and nothing when
either reading fails (a `claude` a pty wrapper started holds a terminal of its own, as does one in
an editor's terminal inside the pane). The scan reads the same mismatch, so such a row is not
offered the send either (#s337, `PaneOtherTerminal`): its parent table carries each process's tty,
and the agent's is compared with the pane shell's, the tmux server's direct child on its chain
(measured: `script -q /dev/null claude` in a pane on ttys022 runs on ttys024).
**Nor is a Claude session in a tmux pane sent to while the
client waits on a dialog** (#s336): a dialog takes the Enter that submits as its first choice.
Measured on Claude Code 2.1.314, the send's own paste and
Enter into an open permission prompt picked "Yes" and ran the command, the text gone (a question
opens with its first option selected). So it holds while the client's own record names a wait
(`client_wait`: `waiting` for input or a permission prompt, a plan's approval included, #s76), with
herdr's words. **And the tmux send reads the pane before it types and before its Enter** (#s338),
as herdr's does: `tmux capture-pane -p -e` shows Claude's input box exactly as herdr's `pane read
--ansi` does (measured, Claude Code 2.1.314: idle and cleared read empty, a draft a draft, a question
and a permission prompt no box), so `herdr_input_line` reads it; Codex's composer is the last line
opening with `›` and a space, a dim placeholder when empty (`codex_input_line`, measured on
codex-cli 0.166.0, whose approval draws its chosen option `› 1. Yes, proceed (y)` and leaves no
record of the wait: its rollout shows only a call still running, and the old send's paste and Enter
approved the command). It types only into an input on screen and empty, so a dialog no record names
(a Codex approval, a kind of wait not known here, one an older client shows only in its transcript)
holds it, and so does a draft the reader left; after the paste it presses Enter only once the input
shows a draft (whether all of it is ours is not read back, as with herdr; read for about two
seconds), else it holds with the text left there. A Codex `›` line going on with a number and a dot
is an approval's option only where it is drawn in reverse video or "Press enter to confirm" follows
(both measured), so a prompt that opens with a numbered list is still a draft. A pane the reader
scrolled back is returned to its agent before the paste (#s339, measured on tmux 3.7c): in copy
mode a paste still reaches the input but the Enter only leaves the mode, so nothing was submitted
and the send said it was; `copy-mode -q` leaves any mode (outside one it does nothing), and a pane
still in a mode after it, or one whose mode cannot be read, holds; the mode is read again with the
screen before the Enter, so a reader who scrolls back meanwhile holds it too. The
send, a grant and a dialog read always rescan the processes rather than use the last tick's, so
each pays a full probe (the bounded `ps` and `lsof` runs and the record reads) for current evidence.

**A session in a herdr pane is sent to through herdr** (#s226, Hong's move from tmux to herdr in
stages, agentdev-setup-hong#s127; herdr 0.9.5 measured on aries-black by its steward). The agent's own
environment names the pane (`HERDR_PANE_ID`, like `w1:p2`) and its server (`HERDR_SOCKET_PATH`, which
herdr sets in every pane; `~/.config/herdr/sessions/<name>/herdr.sock` for a named session). One
multiplexer inside the other's pane hands its children the OUTER pane's markers too, in BOTH
directions (herdr started from a tmux pane gives every herdr pane `TMUX_PANE`; tmux started in a herdr
pane gives every tmux pane `HERDR_PANE_ID`), and typing at the outer pane reaches whatever sits there
now — so a herdr marker is believed only when herdr IS the nearest multiplexer up the agent's parent
chain (`apply_nesting_ttys`, one `ps -axo pid=,ppid=,tty=,ucomm=`
when any agent carries a herdr marker, or
a tmux one since #s318: a pane's shell is the herdr server's direct child, measured; `ucomm` because
`comm` is the start path cut at 16 characters). The tmux server is known by the pid in `TMUX`,
screen or zellij nearer than herdr is a pane we do not drive, and with no answer the agent is in no
pane we may drive. **A tmux marker is believed the same way** (#s334): only with tmux nearest up the
chain, since an agent's own processes carry `TMUX_PANE` outside the pane (Claude Code's
`--bg-pty-host` engine under `claude daemon run` inherits its attach client's, and so does anything
that session's Bash starts), and so does a process that started from a pane and is no longer below
its server (an app opened from it, one whose pane shell exited; an editor still running as the
pane's child reads as the pane, as before). So a scan whose `ps -axo pid=,ppid=,ucomm=` goes over
its bound places no agent in any pane, tmux or herdr, and offers no pane send for that scan (a
finished session's resume and Codex native mode's composer need no pane). The row says
`term: "herdr"`, `target` the pane, `herdrSession` a named session (the attention report reads
`term`, agreed with Aries). The send (`PaneAddr`, `resolve_pane_send`)
requires a proven link and consent keyed to the pane and pid (a herdr key's socket half is
`herdr:<socket>`, so a tmux grant can never count), and the project's only live session, unless
the pane's process's own record names the session (#s258, herdr panes only; a record does not
widen the grant carry below, which reads the argv). The herdr path also has
one rule tmux does not have: **a grant follows a herdr RESTORE of the same session** (#s234, Hong's
option 1 on #s233; herdr starts it again as `claude --resume <id>`, a new pid): `consent::carried`
keeps it when only the pid changed, the server and pane (read from the new process's own
environment, believed only with herdr nearest) and the session id are the same, the process names
the session in its own argv (`names_exactly`: `--resume <id>` or `--session-id <id>`, never a bare
id, an `attach` client, a fork, a one-shot or a directory pairing), and the original expiry has not
passed (never extended). The carry is worked out on every send and never written back, so a send
only reads `consent.json`, and the row's `consented` asks the same (`covers`) — and then
`control::herdr_send` checks more than the tmux send does, for a CLAUDE session only (herdr's hook reports
Claude's session; a Codex row in herdr is not offered the send, `HerdrClaudeOnly`): the pane id must
be herdr's shape and the socket a socket of this user (both come from another process's
environment); every herdr step addresses that one server by `HERDR_SOCKET_PATH` alone (the monitor's
own `HERDR_*` removed), within 5 s; `herdr agent get` must name THIS
session (no hook: the refusal says `herdr integration install claude`); `agent_status: blocked` or
the client's own wait (#s76) holds it; and so does the input box read from `herdr pane read --ansi`
— the LAST pair of `─` rules with `❯`+NO-BREAK SPACE on its first line — unless everything in it after
the prompt is blank or DIM (the suggestion an empty input shows; a draft, its second line included,
is not dim, and a colour is not dim: `sgr_dim` skips `38;2;r;g;b` and its kin whole; a permission
dialog replaces the box, so no box holds too). **Each of the box's marks is read where the client
draws it** (#s867, `herdr_box_body`, the one finder every reader of the box goes through, the image
counter included — it kept a looser copy): the rules at COLUMN 0, each a RUN of 8 or more (the real
rule is the pane's width, measured 119 of 119 columns and tracking the width down to 22), and the
prompt OPENING the line between them. The PAIR is still chosen the old finder's way, the last two
lines whose first visible non-blank character is `─`, and then both must be rules in that strict
sense or there is no box, so every box it accepts the old finder accepted too: choosing by the
strict test stepped over the one indented `─` line the four plan approvals draw, and under a stale
box still on screen above such a dialog paired that box's own rules and read it as a live empty box
(found in review; `a_stale_box_above_a_real_dialog_is_never_read_as_live` puts each of the 18 real
screens that are no box under one). Those marks refuse all 18 of the screens `dialog.rs` is built
on that are no box (the 19th, `no-dialog.txt`, is one), and measurement says which does it: at
least 9 draw two full-width rules at column 0 of their own, so their geometry is accepted and the
PROMPT refuses them — and letting the prompt open any body line rather than the first leaves every
one of those verdicts unchanged, so what keeps them out is carrying no prompt pair at all. The
opening refinement earns its place on the shape this task was filed for, an indented pointed row
drawn between the rules, which the case holds by hand: the client's own indented pointed rows, the
`/` command menu's selected row among them, are drawn above the box's top rule, outside it.
**How far the box sits above the foot decides NOTHING** (#s871, which carries the defect it leaves
open): what sits below a live box is the client's own footer, and its height is the reader's, not the
client's. The status line sets most of it — the box moves up one line per status line, so the gap is
its height plus one for the mode line (measured 2, 3, 4 and 5 for status lines of 1 to 4 lines; the
familiar 2 is one line of `agent-metrics statusline --agent claude`, the status line these machines
configure, so what read as a "usage line" of Claude's own was that tool's output, and a blank line in
its place the same tool printing nothing) — and a session running background AGENTS draws an agent
panel below the mode line: a blank row, `main`, and ONE ROW PER RUNNING AGENT, up to five, the most
measured, with no sign of a cap (#s873, measured on 2.1.337 on a live pane with a 1-line status line:
5, 4, 3, 2 and 1 agents put the bottom rule 9, 8, 7, 6 and 5 lines above the foot, and none 2; a
finished agent's row went within 10 s, an agent whose own command had been moved to the background
kept its row, and a background shell task drew none). So the gap is the status line's height, plus
one for the mode line, plus two and one per agent once any agent runs, and no bound can be trusted to
sit between a footer and a dialog: a 4-line status line and 5 agents give 12 against the 13 or 14
lines measured for dialogs, a sixth agent reaches 13 and an eighth passes 14. A
bound of 4 was wrong already: a 4-line status line and a one-agent panel each put a HEALTHY box at 5,
and a hold there comes AFTER the paste on the send path, answering `failed: typed and left in the
input, not sent`, which an earlier draft of #s867 would have shipped.
No MENU a draft triggers moves the box: the `/`, `/compact` and `@` menus are all drawn ABOVE it. A
long draft does move it, though (measured on 2.1.337 for #s872). Over the COLLAPSE threshold — between
800 and 850 characters, the same at 40, 60, 80 and 100 columns — a paste becomes the one-line
`[Pasted text #1]`, so the relay's 2,000-character envelope leaves a 3-line box at any width. Below it
the draft wraps, and one taller than the box's visible height is SCROLLED: the top rule is drawn as
`─── ↑ N more ───` and the prompt line is hidden with the scrolled-off lines, so the first visible body
line is the draft. **That band is on the relay's own path:** the visible height scales with the pane
(about 21 body lines at 50 rows, between 6 and 9 at 24), so an ordinary 80x24 terminal scrolled at 700
characters where 400 left an 8-line box intact. Until #s874 a body of roughly 500 to 849 characters
into a standard pane landed and then read `Missing`, which after a paste answers `typed and left in the
input, not sent`. **The scroll indicator now reads as a draft** (#s874): the client draws it on the
input box only, when the box holds more than it shows, so it is positive evidence of a draft. The box's
TOP line may be that indicator instead of a strict rule, matched as a WHOLE line (the rule glyph at
column 0, `↑`, a decimal count, `more`, rule glyphs to the end), and the bottom must still be a strict
rule; the screen then reads `Draft` where the body shows text that is not dim. Before typing that holds
as any draft does; after the paste it is the confirmation the one Enter waits for. It is never keyed on
the arrow alone: six of the 19 real dialog screens draw `↑` in a hint line ("↑/↓ to navigate"), none on
a line that opens with the rule glyph, and a reader keyed on the arrow would press Enter into such a
dialog. An indented indicator, one with no count or another arrow, and one as the bottom line are no
box. The image counter counts what a scrolled box shows, which can only come out low and hold
(`a_scrolled_draft_hides_its_prompt_and_reads_as_a_draft`,
`a_paste_that_scrolls_the_box_is_confirmed_and_sends`, `a_tmux_send_reads_a_scrolled_box_as_a_draft`).
The agent AND
the pane are read once more right before typing (#s866: that look read `agent get` alone and passed
an empty input box as a literal, so it declined only what herdr labels `blocked`, while the tmux path
has always read a fresh screen at the same point — and a dialog opening in the gap takes the pasted
text itself, since a leading digit picks a choice with no Enter, after which the read below finds no
draft and calls the send held; the screen is read at the last point before the write, and the gate,
the ledger hook and the image saves remain after it, as they do for tmux). **And the agent must hold
its terminal's foreground, as in a tmux pane** (#s877): Claude's plain renderer, suspended with
Ctrl-Z, leaves its last frame drawn, the input box whole and empty above the shell's job line and
prompt, which the box reader takes for an empty input, and herdr still names the session and says
`idle` (measured on a scratch herdr, herdr 0.9.5 and Claude Code 2.1.337: `T` suspended and after
Ctrl-Z then `bg`, herdr's `live_prompt_box` rule matching the drawn box; `S+` idle and after `fg`;
one started with `&` reads `TN` and herdr names no agent). So the scan refuses `PaneNotForeground` for a
herdr pane too (`pane_process_refusal`), and the last look reads `ps -o stat=` for the pid again
(`agent_holds_foreground`), before the gate and the ledger hook, typing nothing on a state that is
not the foreground or cannot be read: the shell would take the text (the old send pasted it and
pressed no Enter, the drawn box reading empty again; that a shell runs each line but the last of an
unbracketed page send is reasoned, not measured). The other terminal (#s337) stays tmux's: a herdr pane's
shell tty is not read. The cases are `a_herdr_session_whose_agent_left_the_foreground_takes_no_send`,
`a_herdr_send_holds_when_its_agent_left_the_foreground`, `a_relay_waits_while_its_agent_is_stopped`
(the stand-in agent now runs on a pty of `script`'s) and
`real_suspended_and_stale_box_screens_read_as_they_did` (the suspended screens read Empty, the
stale box above a dialog Missing, `tests/fixtures/screens/`). The dialog answer reads it again
too, right before its first key (#s880, `a_herdr_answer_holds_when_its_agent_left_the_foreground`),
and `a_relay_waits_for_an_agent_stopped_after_its_scan` stops the stand-in between the relay's scan
and its paste. Then the
prompt goes over the socket (`pane.send_text`, one JSON line, its reply's id matched: `pane
send-text` takes the text only as an argv), with a CR made a newline and every other control
character dropped (`herdr_text`: tmux's bracketed paste keeps them inert, herdr's was not measured); the pane is read AGAIN (still this session, no dialog,
text in the box, or no Enter — a dialog takes Enter as its first choice); and one `herdr pane
send-keys <pane> enter` submits. Whether every character in the box is ours is not read back (a long
prompt may show as a paste), and a dialog can still open in the moment before typing, as with tmux; a multi-line prompt arrives as one
draft. A held send answers `{"ok": false, "code": "held", "error": <what to do>}`, which the page
shows as is. **Images go to a Claude session in a herdr pane, and nowhere else** (#s237, Hong: "if
agent-monitor detects that the session is managed under herdr, we should also allow sending images
to the session"). herdr carries no image itself (its socket has no image, paste or clipboard
method), so the monitor does what a terminal paste does, measured on herdr 0.9.5 and Claude Code
2.1.310: an image file's path sent as a BRACKETED paste (`ESC[200~<path>ESC[201~` over
`pane.send_text`) becomes `[Image #N]` in Claude's input, and on Enter an image block in the
prompt itself, followed by a meta `[Image: source: <path>]` (a path typed plainly stays text, and
the model can only Read it). The row says `sendsImages` (an injectable herdr pane, so Claude); the
compose box then offers an attach control (inside the field at its left, on a desktop as on a
phone, #s245), a strip of what is attached with a ✕ each, and an image pasted into the field.
Codex native mode, which shares `#composer` and sends its own images, never shows these
(`body[data-shared-codex]`). `/api/send?images=1` takes `{"prompt", "images": [data URL…]}` (PNG,
JPEG, WebP or GIF by their bytes, at most 4 of 4 MiB and 8 MiB in all, Codex native mode's bounds;
the route's body limit is 12 MiB, a prompt alone keeps its 64 KiB plain body), and a resume or a
tmux pane refuses images, the tmux pane before any consent step.
The herdr send saves each image under `<cache root>/sent-images/<session>/` (0600 in 0700; kept,
since the transcript names that file as the image's source) only once every check has passed,
pastes each path, waits for one `[Image #N]` per image (counted over the box's lines joined, since
the box wraps; else it is held, with no Enter), types the text after a space, and goes on as for
text. A step that fails once a paste has gone out is held too, saying what is left, unsent, in the
session's input. A real send was checked by hand through a scratch
monitor into a separate herdr server (`a_herdr_session_takes_images_from_the_compose_box` holds the
page). Unlike tmux's status line, nothing announces the send in the pane: no herdr command for it
was measured, and the typed text sits in the box before it is submitted. Caveat from the trial: herdr
restores a session as `claude --resume <id>`, dropping its start flags, so one started with
`--dangerously-skip-permissions` comes back in `settings.json`'s mode.
**A dialog in a herdr pane is answered from the compose box** (#s298, Hong chose Way 1 on #s299, so
Remote Control is not needed for it): a question (`AskUserQuestion`), a permission prompt or a plan's
approval is drawn in the pane and answered by keys, and the transcript does not carry a question or
a plan while it waits (measured, Claude Code 2.1.312), so the monitor reads the dialog off the screen
(`dialog.rs`, the screens as fixtures in `tests/fixtures/dialogs/`). A row says `dialog`
(`question`, `permission`, `plan`) for a session the page can answer (`sendsImages`) while herdr or
the client saw the wait; `GET /api/dialog` reads it and `POST /api/answer` answers it, both behind
the send's gates and the pane grant (a grant to send now also answers dialogs). The parser takes the
choices only where they are the dialog's own (the review of #s298 found the agent's text read as
one): the last run numbered from 1, the dialog's foot right after it (a narrow pane may wrap the
rest), under a full-width rule outside any `╌` preview box, with no numbered line between but inside
such a box (a command's own, as a commit message's list); a question's ☐ or tabs decide its kind
before a "Do you want …?". An answer names the dialog's fingerprint (what is asked, the note,
the choices and their descriptions, a plan's file and text) and is refused if the pane shows
another; one answer at a time per pane; a digit picks at once and is never followed by Enter (a
stray one is a draft in the input box), ticks are toggled where they differ, seen, then Tab, a
written answer is its choice's digit, the text, and the only Enter once the pane shows it; and the
answer is done once the screen has moved on from the one before its last key (a dialog just like it
may stand in its place), else held after about three seconds; gone, the input box must hold no
draft, which a dialog that closed in the moment before the key would leave there. A permission offers Yes and No only: "don't ask
again" and "switch to auto mode" change settings; a plan never offers to bypass permissions. A
plan's text is read by its file's NAME from the plans of the client home whose `sessions/` records
the session. A layout the parser does not know is no dialog, and the card says to answer it in the
session. The card sits in the compose box above its field (`dialog-card.js`), and held sideways
rises over the top bar with its choices beside what is asked; ✎ and the compose button wear an
amber dot while Claude asks
(`a_herdr_dialog_is_answered_from_the_compose_box`). A question asked right after another is the same
wait to the row, its `stateSince` and often its words too, so the card also reads the pane again when
the row's `activityTs` or `stateDetail` moves (#s1234: the answer between the two is written to the
transcript); a dialog it shows already is left as it is, a person's ticks with it, and so it is while a
read fails or finds a screen it cannot make out (the second such read in a row says so on the card).
Such a read is made again at the next poll, though nothing was written, and one read is out at a time:
overtaken by the next, a read slower than the polls would never land
(`the_answer_card_shows_a_question_asked_right_after_another`, and the card's rows in
`ui_contract.mjs`). Hooks were measured and not used: a question's
PreToolUse hook holds the terminal while it waits.
