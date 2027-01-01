# Debugging the virtual window

The viewport trace, the viewport history and the sandbox that replays it, the framework document, and what a renderer stall looks like. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**A scroll or viewport change to `export.js` or `codex-ui/` extends the scenarios**
(`claude-replay-browser-tests/tests/scenarios.rs`): each is written once and run against both pages,
the classic page as the reference and the app shell held to the same assertions
(`browser-tests.md`).

**The viewport trace (#192)** is how a scroll/blank-space report carries its own geometry:
open either page with `?trace=viewport` (or set `localStorage.viewportTrace = "1"` to keep it
across reloads) and the shared engine records every decision it makes — one entry per
TRANSACTION under its cause (`update`, `records`, `converge`, `measure`, `displaced`, `grown`,
`estimates`, `remeasure`, `render`, `top` (the rows near the session's top measured ahead, #s1361), and
the moves the reader asked for — `jump`, `move`, `reveal`,
`hold`, each carrying whether the page stamped intent and whether it was smooth: the position it
started from, whether and how it placed, the range it mounted and how it chose it; #196) and the
seams inside them: each `reconciled` mount, every `place` (the source it wrote from, the offset,
the correction, the reader's drift, and `smooth` for the browser's own animation) or
`place:unmounted`, the scroll verdict (`scroll`, and `scroll:own` for the engine's own write coming
back as an event — every event of a smooth write until `arrived`, or until `flight:stopped`, the reader's wheel
or finger that ended it on its way, #s1411, #s1415;
`flight:over` is the one frame more of a step an instant write ended, #s1455), estimate application (`estimates:pending` / `estimates:applied` — the sums take
a new estimate only at rest, #194, and never inside a size report, #s1345: it moves the pads, and Safari then raises a
`ResizeObserver loop` error at the window, as it reads every watched size before it reports any), a tail placement waiting for rest (`tail:deferred`) and the
`rest` that runs what waited, `reshaped` and `measured`, `anchor:passed` (a measure held the record the
reader had scrolled down to, not the one `P` named, #s1369), and a `violation` for an invariant the
check mode (framework §4.12; always on, `window.__viewportViolations`) found broken — with the
geometry it saw: the mounted
range and count, scrollTop and scrollHeight, both pad heights, the stored position and what is
pending, the applied and live estimate, and the ms since the reader's last input. It lands in a 500-entry ring at `window.__viewportTrace`
(`copy(window.__viewportTrace)` in the console pastes it into a bug) and as one `console.debug`
line per entry under the `[viewport]` prefix (filter the console on it). Off, no entry is
built — `trace()` returns on one boolean — though each seam still evaluates the fields it
passes (an object literal and a few rounded reads; negligible beside the reconcile that called
it, not zero). `scenario_the_trace_records_what_the_engine_did` holds it on both surfaces.
**The viewport history (#197)** is what the engine keeps WITHOUT being asked: the last hour of
three streams, always on, in `window.__viewportHistory` — `actions` (what the reader did: each
wheel gesture with its summed deltaY, each key, a drag, every commanded move with its target,
and what only the page knows through `noteAction` — a fold by key, a control by id), `states`
(the engine after every transaction: the trace's summary plus the window, the count, the pads
and sums it wrote, its estimates, its BELIEF of the offset — `P`'s own, or what it last wrote,
or what its scroll handler last read, never a fresh layout read — and the turn under `P`) and
`deltas` (the shape of every records change: the count before and after, the first rewritten
index, the kinds it brought in, the last record before and after with its measured height).
`window.__viewportHistory.export()` — the ⧗ button on the classic top bar, "Viewport history —
Save" in the shell's Reading popover — is the bug report: the frame's parameters (with how the
scroller stands sideways, `scrollLeft`, `scrollWidth` and `clientWidth`, #s1186), the session's
SHAPE (each engine item's kind, measured height, turn and record range, and the record-level
kinds where a shell unit spans records), the three streams and the violations; kinds, heights,
indices, turns and timings, never content. Bounded by time (`historyMs`, an hour; `?historyMs=<n>`
for a case) with a count cap per stream as the backstop. `design/viewport-history.md` is the
design; `scenario_the_history_records_what_happened` holds it on both surfaces. **The standing
discipline** (owner, #197): a viewport bug is reproduced from the SHORTEST synthetic transcript
that shows it before it is fixed — an export names the height profile and the sequence of
events to rebuild it from, and the harness's builders (`long_session`, `user_at`,
`tool_result_lines`, …) are what the repro is written in. **The sandbox** (#197 stage B,
`claude-replay-browser-tests/tests/harness/history.rs`, cases in `tests/sandbox.rs`) is that path
made mechanical: `Export::load` a saved history, `calibrate` the surface (prose models, folded
heights and the pasted-image scale measured through the page's own export), `synthetic` writes a
transcript with the same record kinds and heights (each kind maps to a builder whose tool NAME
the engine shapes into the same kind — Bash/Read/thinking coalesce into `act`, Edit/Write/Skill
stand alone, WebFetch is `tool`; an assistant's `commentary` phase is in its kind), `growth`
replays the deltas, `steps` replays the actions (a wheel by the offset the states saw, not its
`dy`) and the diff names the first step whose turn under `P` left the recording's by more than
the tolerance. The synthetic session is surface-neutral, so an export recorded on one page replays
on the other: `sandbox_walk_classic_export_replays_on_the_shell` is the parity instrument (after
a commanded move both pages show the same turn; over the same wheels the shell runs ahead by a
measured, pinned number, because its rows are shorter). To reproduce a report: save the history
from the page, put the JSON under `tests/fixtures/history/` (kinds, heights, indices, turns and
timings — `history_fixtures_carry_no_content` refuses a uuid, a path or prose), and write a case
like `sandbox_walk_classic_replays` (or `sandbox_runaway_classic_live_replays` for a tail that
grew while the reader moved: the deltas replay as timed appends; a records-by-turn open, #s277, opens
records by turn and lets in a piece of the head per recorded fill: `sandbox_fill_walk_app_replays`).
**A touch glide absorbs the engine's corrections into the top pad from the finger's first move**
(#372, #s943), settled with one write once the view is still: under a moving finger iOS's pan sets
the offset from where the drag began at its next move, so a write there is lost just as one into
the momentum is. `harness::touch_drag_on` runs a pan that way on either page, and
`a_phone_slow_drag_into_estimated_units_moves_the_page_by_the_finger_alone` holds it. While the glide
lasts a scroll update keeps the window's edge the reader heads toward (`keepLeadingEdge`, #s961):
units mounted at the edge at the estimate and measured taller used to be trimmed by the next update
and mounted again by the glide, the window's first unit stepping back by one or two in an upward
drag. Its heading is the glide's own (#s978): taken once the glide has gone `GLIDE_TURN_PX` from where
it began, then measured from the furthest it went and turned only past that distance, and until it
has one neither edge is trimmed; taken from the last move, a 3px read against a downward fling let
the last unit go (`classic_page_a_downward_glide_keeps_its_last_unit`,
`…_a_glide_s_first_step_back_keeps_its_last_unit` and their app-shell twins in `scenarios.rs`,
which drive the glide by hand through `window.__s978`). A records change
during the glide keeps the edge as well, for an append or a run rewritten in place
(`…_a_record_in_a_downward_glide_keeps_its_last_unit`); a prepend, a rewrite inside the window, a
command's landing and a remeasure take the plain window (the framework doc says why). The glide's end
mounts nothing by itself: the window stays as it left it until the next transaction that chooses a range.
**Near the session's top the rows are measured before a glide can reach them** (#s1361). There the
top pad has little left to take a correction from, so a row far taller than its estimate made the rows on
screen jump by the difference: 333px in one frame on an iPhone, the first time a reader flicked up to a top
they had not been to since the page was loaded. So once the view is still, where a write sticks, the
engine mounts and measures what is unmeasured within `TOP_REACH` overscans above the window, an
overscan at a time (`topRowsFrom`, `awaitTopRows`, the `top` transaction). It does so only where a write can be
lost (`losesWrites`: a touch screen, or a wheel in WebKit), once for each row as it stands, and never for a
placeholder. What was measured (`measuredNow`) is forgotten where every height may be another: a turn of the
phone, a size, a wrap, another session, and a redraw of rows out of sight (`rerender({ every: true })`: all
folds at once, the raw view). A new control that changes rows out of sight has to say so too. When records
arrive, only a row whose records changed size is forgotten (`resizedKeys`): each tool's result sends the whole
open turn anew, and most of it is as it was. One glide longer than that can still meet a row it has not
measured, and yields as before.
`…_flicks_up_to_the_top_leap_nowhere` holds it on both pages, upright and turned: no row moves by more
than the scroll at any frame, nor at the rests in between.
`…_flicks_up_after_all_is_expanded_leap_nowhere` holds it after every fold is opened, and
`app_shell_flicks_up_to_the_top_of_the_next_session_leap_nowhere` after a switch. The classic page
has had the same glide since #s947, from the shared engine (`touchGlide`, `listenForGlides`), and the
app shell has asked the engine for it too since #s984, in place of its own copy in `Viewport`:
`a_phone_slow_drag_into_estimated_units_moves_the_classic_page_by_the_finger_alone`
holds it there (6 of 60 drags hopped before, by a whole measure). Its first-unit check, that the
window's first unit never comes back down during an upward drag, is held apart on the same drags by
`a_phone_slow_drag_keeps_the_classic_page_first_unit` (#s961): with the transcript a phone's
width (#s957), drag 17 stepped it back by one (101→98→99) in every run until `keepLeadingEdge`. The classic page hears touches at
the window, so `touchGlide` is its test of a touch's target, `pansDocument` (#s955): does the pan
move the document? Where the side list and the task panel are columns of the page they are no
scroll boxes, so a drag on the side list's head, usage lines or legend pans the document and glides
(`a_document_pan_from_the_classic_side_lists_usage_line_moves_the_page_by_the_finger_alone`, at an
iPad's 820×1180, since a phone has no column; 8 of 60 hopped without it). A finger on a box that
really scrolls (`overflow-y` auto or scroll, with more to show than its height) moves that box alone
and starts no glide: the turn list, the task panel's list or a menu, the image view, and on a phone
the side list's open layer (#s957), which scrolls as a whole while its turn list inside does not
(`a_finger_held_on_the_classic_side_list_does_not_hold_the_tail`,
`a_finger_scrolling_the_classic_phone_side_list_layer_does_not_hold_the_tail`). Where unsure it
glides: a glide the document did not need only makes the tail wait for the lift. The glide counts
only the fingers that test lets pan, each judged once where it lands (#s960): it used to count every
finger on the glass, so one resting on the turn list held a glide another finger had begun on the
transcript until it lifted too
(`a_finger_resting_on_the_classic_turn_list_does_not_hold_a_transcript_glide`, whose drag carries the
resting finger in every event's `touches` through `window.__heldTouches`). The app shell's frame is
the transcript, so its test is only whether a finger landed in it (#s984): its own copy of the glide
counted every finger, and a thumb resting on the session list held a glide the transcript's finger
had begun (`a_finger_resting_on_the_app_shell_session_list_does_not_hold_a_transcript_glide`, on an
iPad sideways, where the list is a column). That thumb's lift is still heard at the window (#s431),
though it no longer counts. The drag helper's
finger lands on the unit it measures, since the window's middle can fall on the side list (it did
upright on a phone, before #s957). Both
glides time stillness with the engine's `GLIDE_STILL_MS` and `GLIDE_STILL_READ_MS`. Reproducing a
measure that misses its estimate takes two things a headless Chrome does not give by itself: its
fonts make a run of ordinary prose measure exactly what the per-kind means learned, so the case
alternates answers of narrow and of wide letters; and the open's first window is sized by the seed
estimates (`ESTIMATES`), so it measures some fifty units above the end, more than 60 slow drags pass,
so the case lands halfway up first (through `harness::wheel_scroll`: a bare scroll write is the
renderer's own, and the follow mode pins the tail again).
**In a glide a remeasure leaves the top pad as tall as it was** (#s1379). The heights are scaled to a
column's new width, or cleared, so the sums above the window change by thousands of pixels. The pad used
to be written to them first, and the placement took the difference back a moment later. Near the end
that made the page shorter than where the reader was for one layout, and the browser pulled the offset
back. The placement still kept the rows still, but iOS's glide goes on from its own offset: in Safari
the rows were thousands of pixels away and back in three frames. The difference is debt before the pad
is written now, as the placement would have made it. Near the session's top a step that clears the
heights (wrapping, a text size, a tool filter) can ask for more than the pad holds: there the placement
yields, and gives this debt back first, or the rows would jump by it.
`…_a_column_that_widens_in_a_glide_near_the_end_leaves_the_offset`, on both pages, and
`app_shell_wrapping_in_a_glide_near_the_top_moves_the_rows_no_further_than_they_grew`.
**A correction absorbed inside a size report leaves the content as high as it was read** (#s1351). In
a glide a row above the view that grows is put right in the top pad, and that can't wait: a task later
the reader would have seen one frame moved (#132). But the browser had already read the content's
height with the growth in it. The pad's loss made that height out of date, and the window heard
`ResizeObserver loop completed with undelivered notifications`, one a growth, which a host page takes
for an error of its own. For a row that grows, that needs a browser that reads every watched size
before it reports any, as Safari does (#s1345). Chrome tells of it by itself where the space above
every row grows, a header say. To stop watching the content for a moment is not enough: the app shell
watches it too, for its width (`deskObserver`), and so may a host, and each still told of it. So the
bottom pad takes what the top one gives (`padHeld`, `holdHeight`), and the content's height does not
change. The next task gives it back (`applyAfterReport`), or the next scroll event where that comes
first (`giveBackHeight`, #s1367). The reader sees neither, since the bottom pad is below everything
drawn. The amount is a whole number of quarter pixels: the browser cuts each pad to its smallest unit
(1/64px, or 1/60 in Firefox) by itself, and a correction of any other fraction, as after a width
change, left the two together a unit off, and the notice came all the same (#s1367), on the offline page: the
app scales its heights in the observer of a box further out, so the browser reads the content again in
the same frame. It costs two writes a growth in a glide, and nothing in ordinary reading, where a
correction is a scroll write and no pad's. One case is left: a row that shrinks takes from the
bottom pad, and near the session's end that may be too short, so the error still comes there.
`…_a_row_that_grows_above_a_glide_raises_no_loop_notice` (both pages) holds it. It reads the row under
the finger with an IntersectionObserver a frame, which tells where the row was as the frame was drawn.
**A size report holds the reader by the record they are on, not by the one they have scrolled past**
(#s1369). The reader's place (`P`) is read in a task after a scroll event, so the observer's report can
come first, with `P` a frame old, or many frames old on a busy page. Held by that record, the reader was
moved by whatever grew between it and them: a row whose foot had just gone out of view moved the screen
by its whole growth, and nothing put it back. Both pages did it with their timers on time: 86px at each
of three growths, in Chrome. Where the records stood is noted as the place is read. The measure takes from
that note the first one that ends in view after the reader's move (`passedAnchor`), and holds it where it
stood. It asks neither the page nor the sums. The sums count a record's margins, and by them a reader in the gap under a record was still on it,
which left the offline page wrong at two growths of three. The page has the growth in it already: told apart
by what the sums had changed by, a growth that another update had put right before the report was put right a
second time (the review of 13143b16), and with room growing above the transcript in the same frame the wrong
record was picked. What is left: a row inside the very record the reader is in; a reader held while the
browser echoes a write; one who went more than a view further. The framework says so where it tells of `P`.
`…_a_row_that_just_left_the_view_grows_in_a_glide` (both pages, timers on
time and 250ms late, each with and without 30px more above the transcript) holds it, and the node
contract says for whom it is asked. `…_a_growth_put_right_before_its_report_is_put_right_once` (both pages)
holds the second growth, and `classic_page_a_code_size_step_right_after_the_end_is_reached_follows` that a
move the reader made just before a code-size step stays theirs.
**The offline page scales its heights a task after its column changed, not in the observer's report**
(#s1364). The column changes its width with no `resize` where the page's scrollbar comes or goes, wide
mode is switched, or a host moves its box, and the page hears it from an observer of its own (#s492).
Scaling every remembered height there changed the content's height, so the window heard the same error,
one a change. The reader sees nothing of the wait: the engine's observer has measured the mounted
records in that same report and kept their place, and the pads are out of sight. The app raises none:
its view waits for its own layout to settle (`paneLayoutChanged`).
`…_a_column_that_changes_its_width_raises_no_loop_notice` (both pages) holds it, and that the first whole
row in view stays where it stood in every frame drawn. It finds that row by its key each frame: the
scaling draws every mounted record again.
**The reader's wheel ends a smooth step where it meets it (#s1411).** `j` and `k` scroll smoothly to the next head.
Chrome goes on with such a scroll over a real wheel: the wheel moved nothing and the view ran on to the step's end, by
1,006 to 1,727px of 1,730 on a bare page. So the engine writes the offset the view stands at (`stopFlight`;
`flight:stopped` in the trace), and the reader's next tick moves it. A key that scrolls ends it in Chrome by itself. In
WebKit a write under a wheel is lost, so there the step keeps its way. A finger is another gesture (below).
Not every wheel is the reader asking the page to move. One that goes as far sideways as up or down, one over what the
page doesn't scroll (`glidesFrom`), and what is left of a flick made before the key leave the step alone, and the
engine keeps its write, or the reader's own wheel after them would find no step to end. A trackpad's momentum goes on for
a second or so, and nothing tells its wheels from fresh ones but that they only slow down (`oldWheel`): a run goes on
until 200ms without a wheel, a turn the other way, or a wheel both larger and more than twice as fast as the run has got
since the step. So a mouse wheel turned on without a pause through the key counts as the old run too, until it rests.
The time of such a wheel is kept all the same: a browser that moves the view for it takes it off the step's path, and
that move is the reader's.
A step to the session's end takes following as it is asked for. Ended short of the end it drops it, or the next turn
would take the reader there after all.
`…_a_smooth_step_yields_to_the_readers_wheel` compares the record at the top of the view, as the offset moves by itself
where an estimate is applied above; `…_a_wheel_that_ends_a_step_to_the_end_ends_following` and
`…_a_flicks_last_wheels_leave_a_step_alone` hold the other two. The contract alone holds that such a step drops
following: in the browser case the reader's own scroll turns it off as well. The line is for a wheel the page
doesn't move by, over a box in a record. No real trackpad was played, nor Chrome on a Mac.
**So does a finger that drags (#s1415).** Chrome runs the step on over a finger too: on both pages, a phone emulated, the
view went to the step's end and what the finger moved meanwhile was lost. At the first move that asks for something
(`gestureAsks`), up or down, the engine writes the offset the view stands at, once in a gesture (`dragMeets`), and the
view goes with the finger from there. A finger laid down, a tap, one that goes sideways or that a box takes, and a second
finger leave the step alone, as they did. WebKit loses a write under a finger, so there nothing changed. The test is
`wheelGlides`, not `losesWrites`, which is true of every touch screen, Chrome's too.
`…_a_smooth_step_yields_to_the_readers_finger` holds it on both pages against the same drag with no step under it, and
the contract holds the rest, WebKit by four user agents. A finger whose first move asks nothing yet has begun its glide
before the stop; Chrome kept the write there too (measured with the case changed, not held by it). One limit is left: on the app shell Chrome takes a drag that begins more sideways than down as sideways and moves
nothing for it, while the engine reads the whole drag, so one that then goes down ends the step where it stands. Not shown: a
real Android phone, nor anything on WebKit itself. On the app shell a step comes from a key alone, so a phone hardly meets it
there.
**A change that takes the rows from under a smooth step ends the step at its place (#s1432).** A column that narrows while
`j` or `k` is on its way makes the page much taller, the step's place moves far down, and the window is mounted there.
The step kept its way all the same. To the session's end it went on to where the end had been, over nothing: 5 to 17
frames in headless Chrome with no row in view at all (680 to 757px), until the view was still. To a head it met the rows
there, took one of them for its place, and left the reader 21,000 to 57,000px above the head they had stepped to. So
where some of the view is left with no row the placement is an instant one, and the tail doesn't wait for it as it waits
under a reader's hand (`stranded`). Where the rows stay, a column that widens or an answer that grows, the step goes on, smooth,
to where its place is now. `…_a_column_that_narrows_under_a_step_leaves_it_at_its_place` plays both, on both pages, and
counts the frames as drawn; the contract plays them on a page made up for the engine (`madeUpPage`), and a row that grows.
**The write that ends such a step has the step's next frame added to it in Chrome (#s1455).** The one scroll event that
follows stands past the place, the way the step was going: by 2 to 4px where the step had hardly begun, by 65 to 260px at
its fastest. It was taken for the reader's own scroll, so the head `k` went to was left at 95 on the classic page and at
-110 to 141 on the app's, not on its line at 160. No clock is needed to know it (`runsOver`): no event has told of the
write yet, no input has come since it, and the event is no further past it than the step still had to go. The place is
written again, once (`flight:over` in the trace). A second write before that event, as when the page changes twice in one
frame, keeps what the first knew of the step. In WebKit nothing is: a flick that coasts sends such events of its own,
and a write on one stops it. `…_a_step_cut_short_by_a_row_that_grows_rests_on_its_line` holds it on both pages; the
contract holds the rest, WebKit's silence by two user agents. A step that ends where no row is mounted, in a measure,
has them mounted there: seen on the made-up page alone, 9 of 1,650 steps to the end.
**A step sent on to a new place draws one more frame of its first way (#s1465).** Measured in Chrome on a bare page, sent
on from a timer: to any place but where the view stands, the glide starts anew from that frame and ends where it should,
945 times of 945. To the very offset the view stands at, Chrome starts no glide and fires no `scrollend`: that frame is
where the view stays, 2 to 70px past the place, 135 times of 135. On the app's page the estimates taken at rest do it:
`k` was sent on to 29344 with the view at 29344, the next event said 29338, that was taken for the reader's, and the head
stayed at 166. So such a write is made an instant one, and `runsOver` puts it right. A write to any other place keeps what
the first way still had to go (`over`), and its first event may be that way's frame (`walks`): it stood past a nearer place
or on the far side of one behind, was taken for the reader's too, and let go of the landing, so a row that grew after it
moved the head off. Two writes before any event keep what the first knew. And `k` pressed before `j`'s glide had moved the
view found its head on its line already, so nothing was written and the glide took the head away, by 599 to 1,500px: 2 of 40
plays of the case on the classic page, 8 of 40 on the app's. A landing asked for with a step still being drawn is written now,
which ends that step before its first px too. In WebKit all of it stays as it was: nothing is written on an event a flick may
have sent, nor where the view is at its place. The contract holds all of it (`sentOn`), and
`…_steps_pressed_close_together` asks for the line to a pixel.
**A step to a row the window doesn't reach is there at once (#s1456).** `k` with no head in focus goes to the last
head mounted, up to 5,600px below. A step is placed with the window round its row, so the view had none; the window
was then mounted round the view, and the row went out of it. The page moved by nothing, and the head that was in focus
was gone: from 2,270px on, on both pages. So where the view is left bare and the row lies outside the window round the
view (`withinReach`), the placement is an instant one. A row inside it is still there after that second mount, and the
step to it glides as before, 3,200px in one play. Under a finger, in WebKit too, it is one write, as it was when it
was smooth. A key makes the engine forget the step on its way (`markIntent`), but not the browser, and Chrome adds
that step's next frame to the write that ends it (#s1455): asked for 60ms into another step, the head stood 23 to 55px
short of its line. So what the browser is still drawing is kept apart (`sent`), until an event says it has arrived or
left its way. `…_a_step_to_a_head_far_off_gets_there` holds the step on both pages; the contract holds the rest,
WebKit by two user agents.
**`j` and `k` go on past the heads mounted (#s1456).** The pages chose the next head among those mounted, so where it
lay further off than the window goes, 1,500px past the view, a press kept the focus where it was and moved nothing.
Now the engine goes through the items that way (`stepBeyond`), asks the page whether one has a head that shows
(`hasHead`: a fold on the classic page, a section that isn't shut on the app's), mounts it and puts its nearest head
on the line, all in the key's own task. So nothing is on its way that a record landing, a second press or the reader's
wheel could meet. A row the filter hides is passed over. A turn that isn't loaded ends the search, since a head in it
would be missed: `k` stays where it is there, as it did, and `[` is the key that has such a turn read. At the first
and the last head a press still moves nothing. A head in view stays where it is, but for one asked for while a step
before still moves the view (`travels`): `j` and then `k` left the focus on a head the glide took out of view. That
one is brought back by a second glide, to its line (#s1465).
`…_j_and_k_reach_every_head` and `…_steps_pressed_close_together` hold it on both pages, and
`…_j_and_k_know_a_row_with_a_head_unseen` what each says of every kind of row; the contract holds the hidden rows, the
turns not loaded and the ends.

**In WebKit a wheel glides too** (#s1131). The owner's export from the app ("scrolling up feels
sluggish") read it: over two long wheels up, each of 15 units mounted above the reader came in 55 to
176px under its estimate, the engine wrote the offset up by that, and two updates later the browser
reported the offset the wheel alone had reached. So the reader stepped back by each correction, about
a quarter of the wheel, and the anchor's step back let the window's first unit go to be mounted again.
WebKit (Safari, the app's web view, every browser on iOS) scrolls a trackpad's wheel on a thread of
its own, as iOS pans a finger, and Chrome keeps the write (#180, #194; every Chrome case is green on
it, a compositor-driven `Input.synthesizeScrollGesture` included). Where the user agent is WebKit's
(`wheelKeepsWrites`), a wheel on what the frame scrolls starts a glide of its own (`wheelGlide`): its
corrections are absorbed and settled at rest, and the leading edge is kept, as for a finger.
`gliding()` is the one test for either glide. The export says which path ran (`frame.wheelGlides`):
the page names no browser. Its `version` is the server's, which the native app's handles do not
carry, so the app shell's export also names the release the page's own code is, `pageVersion`
(#s1135): the kit's in the native app, the page's on the monitor's, from `mountApp`'s `version`
through the view's withheld option of that name. A detached tab (`mountDetached`) passes none, so
its `pageVersion` is null; its `version` is still the server's. A headless Chrome cannot lose the
write, so `…_a_wheel_up_in_webkit_follows_the_wheel` (both pages, `scenarios.rs`) loads the page
under WebKit's user agent and stands the lost write in: each frame sets the offset to the wheel's
own last one less its step, whatever the engine wrote since. After a rest it goes on from where the
view is, since a write at rest stays, and the wheel of the case rests three times (#s1389). That proves
the stand-in; the fix is the app's to confirm, with a fresh export.
**A follower's scroll to the top with no input is healed, iOS's status-bar tap on the classic page
included; each page has a control to the top instead** (#s967; the owner kept the heal and asked
for the control, decision s969). The follow rule (framework §1.6, #103 as #s542 amends it) heals a
scroll with no input behind it that leaves the tail, and a tap on the status bar is one: measured on
the classic page on the iPhone 17 Pro Simulator in Safari (walk967's `probe967b.py`, again in
`walk967w.py`'s `statusbar2`: following, one scroll 3,900px up, `scroll` verdict `heal`, `place`,
`converge`, back at the end), the page hears no touch, pointer or key, only
scroll events, the first already 2,000 to 3,100px up, then an ease-out run of some 55 to the top
over 1.2s and a `scrollend`. Not following, the page rests at the top. Following, the first event
reads `user: false`, `classifyScroll` answers `heal` and `convergeBottom` writes the end, which ends
Safari's animation there. A script's `scrollTo(0, 0)` and a smooth one in headless Chrome go the
same way on both pages (a smooth one is cut off at its first event past the 80px slack), and
`…_a_scroll_to_the_top_with_no_input_while_following_is_healed` holds that, follow kept and the
growth after it followed. The control is the reader's own press, so it may let go of the end: the
classic page's top bar has ⤒ (`#btn-top`, beside ☰), and the app shell's session menu, which its
title opens (on a phone the title and its subtitle are one target, phone.md), has "Go to the top"
as its first row (`goToTop`). Each is a commanded jump through the engine, never a `scrollTop`
write: the session's first unit landed at `contentTop()`, which is offset 0 (the classic masthead
above it), with `pin: "drop"`, because a move with no pin keeps follow when it lands within the
hold slack of the end, which a session no taller than the view does. On the app shell it goes
through `jumpOrFetch` as a turn tap does (`reveal` "top"): with the head out it lands at once on the
first unit's placeholder, which keeps its top while it fills, and reads that turn first; behind the
stage-1 loading card it is held until the head lands. The classic page never opens tail-first.
`…_the_control_to_the_top_reaches_the_first_record_on_a_{desktop,phone}` (following and not, upright
and sideways), `the_control_to_the_top_lands_on_the_first_record_while_the_head_is_out` and
`app_shell_the_control_to_the_top_waits_for_the_head_and_lands_on_the_first_record` hold it.
On the app shell the status-bar tap never reaches the transcript, following or not: its scroller is
an element (`.transcript`), and iOS's tap scrolls only the document's. The same walk measured no
scroll event and no trace row there, the page left where it was. So on the app shell the control is
the only way to the top on iOS, not only while following.
On the rig's iPhone 17 Pro a tap at (201, 15), the middle of the screen's top edge where
the Dynamic Island sits, delivered nothing, following or not, from the Safari driver and from a
SpringBoard-targeted one (`TEST_RUNNER_APP=com.apple.springboard`); a tap on the clock at (70, 22)
from the SpringBoard driver is a status-bar tap (the Safari driver was not tried there). walk957's
"after a drag the status-bar tap reached the top" was its third try, a script's scroll.
**Zoomed in on iOS, a spread at the end does not follow (#s989).** The document's offset passes the
box's end by the visual viewport's `offsetTop` (119 at 1.79, 196 at 3.69 on an iPhone 17 Pro), so a
non-follower's acquire reads the furthest end (framework §1.6). Headless Chrome cannot show it:
`Input.synthesizePinchGesture` on a phone-emulated classic page left the scale at 1 and fired no
visual viewport event (upright and sideways, 2 and 3), so the node contract holds it with the
iPhone's numbers and the Simulator walk accepts it. In the same walk the page held the hit's mark
to a pixel while a read of the visual viewport (`offsetTop`, `height`) said it had left it, and the
screenshots showed it where it was: read the shots before taking that read as the reader's view.
The Simulator walk of that rule (hd-replay, 2026-12-11, traces in `~/.local/state/claude-replay/walk989/`
on hong-devserver) found where the furthest end does not suffice: a spread with the fingers at the
foot of the screen keeps the zoomed view on the document's end, and its first scroll read 1px short
of it (run fz3-p5: scale 1.0573, `innerHeight` 675, box 714, offset 56687, gap -38). So the engine
tells a pinch by its fingers and a reader not following acquires nothing during one (`pinchAfter`,
framework §1.6). The trace's `scroll` row says `pinch` and the `reach` it was judged by. Headless
Chrome cannot zoom, but it delivers the fingers: `scenarios.rs`'s pinch cases scroll to the end
inside the pinch's first two-finger `touchmove`, so the scroll is read against that input on any
runner. Two walk lessons: a rig's spread can keep its first finger's stale `timeStamp`, so the page
does not count it as the reader's (10 of 21 there); and rects are relative to the visual viewport,
so a pinch's focal point can leave a hit off screen while the page holds it exactly.
**A clamp a relayout made is no follow (#s1004).** Every input, a key or a tap that moves nothing
included, makes the next 300ms of scroll events the reader's (`markIntent`, `userIntentMs`), and a
reader not following who reaches the end by their own scroll acquires it. A code-size minus near
the end shrinks a pane below the reader by more than lies below the view, so the browser pulls the
offset onto the end. The transaction already takes that pull as none of the reader's (`relaid`,
#s982), but the scroll event reporting it came after, inside the key's window, with reach 0, and it
switched following on (headless Chrome, the classic page: a 396px pane, 20px below the view, two
steps; the page lost 31px). Where the placement leaves the offset at such a clamp, the transaction
takes it as an offset the engine wrote (`ownOffset`), so its event is heard as the engine's own
(`ownScroll`). `classic_page_a_code_size_steps_clamp_onto_the_end_is_no_follow` holds it, and its
app-shell twin, where the lines keep their pitch, holds following off across the same steps.
On the app shell a block's own A− A+ re-rendered the window inside the transaction (#s1011), so the
clamp came after the transaction had read the offset and `ownOffset` never ran: with wrapping on, a
pane of long lines 20px short of the end lost a row or two at each A− clicked with a real mouse, and
following came on every time. A size step alone is now written on the mounted block
(`setCodeOverride`, as `codeRows` writes it) and heard through `sizeStepped`, as the classic page's
`stepBlockSize` is; a wrap toggle still re-renders. The page-wide keys still remeasure, which left
following off there already. `…_a_blocks_own_size_step_onto_the_end_is_no_follow` holds the key and
two clicks, on both pages, each step asserted to take more off the page than lay below the view.
On an iPhone the clamp's own event is not the last (#s1013, the walk of land21 in Safari): after a
tap on a block's A−, the engine heard the clamp as its own, then one more event 16ms later read the
offset from before the clamp, 16px past the new end as the page sprang back, and the next was at the
clamp again, 5 of 5. Read as the reader's inside the tap's window, it acquired the end. The size keys
showed no such event. `ownOffset` keeps where the offset stood before the clamp, and an event there,
within `ECHO_MS` of the clamp and before any input, is an echo (`clampEcho`, trace `scroll:echo` with
`clamp`), as is the offset a transaction reads then (`readTop`). It is matched only while the
engine's write is an instant one: a smooth write the engine starts inside the window forgets it, and
`readTop` once returned that write's range there (#s1020). An instant write keeps it, as it keeps
the writes before it. Chrome does not sit past the end,
so `…_a_late_event_at_the_offset_before_a_clamp_is_no_follow` reports that event as iOS did: on the
clamp's own scroll event a listener makes the scroller's `scrollTop` read the old offset for one
event, then the real one again, and the case asserts from the trace that the engine heard it as an
echo (`scroll:echo`). Following staying off no longer says so by itself: since #s1387 the event is
refused as a follow without `clampEcho` too. The late event goes out in a microtask, not 16ms on as on
the device, and the case checks on the trace's clock that it came well inside the 120ms window: a timer
a slow runner delayed failed it as if the fix were missing (#s1020). A runner that holds the page
longer than that all the same proves nothing by the try, so the step is done again, five times at most,
and the case fails for lateness only when no try was in time (#s1468). It stands in for the device; the
walk is the check.
**A pull that leaves the view on the end is the browser's, whatever the reader did just before (#s1387).** A column that
widens near the end (a pane hidden, the list folded) makes the page shorter by more than lies below
the view, and the browser pulls the offset onto the new end. #s1004 took that as the engine's own for
a reader at rest; within the 300ms of a wheel, or in a touch glide, `movedByReader` counted it as
theirs. Two things went wrong, both in headless Chrome on both pages. A wheel in the same task as the
widening had its scroll event read the shorter page: reach 0, inside the window, so following came on.
And up to 300ms after a wheel or a finger the whole pull was added to their move: a reader 46px above
the end was held three records further up (326px on the classic page). So a reader not following
acquires nothing by an event that meets the page laid out again since `P` was read (`relaid` in the
trace's `scroll`), and a transaction takes the part of a move up across a relayout that lies past the page's new
end as the browser's (`pulled`), for a glide too, not under a held thumb. Held at their row they
still stand on the end, and each height that comes in as the page settles moves the offset once more,
inside the window of the input before the widening: with the first half alone the row was kept and
following came on all the same. So from a pull on, only an input that comes after it and moves the view,
a Tab too, acquires the end (`pulledAt`). In a glide the correction goes into the top pad, and on the
end the pad gives only what the end allows (`pulledNow`): it gave the whole shift, the page got shorter
by as much, the browser pulled the offset again, and I7 found the row 30 and 49px off its line. A view
stretched past the end by a finger still keeps its rows, with the whole shift. The cost is the one #s1004 has: a reader whose own scroll
reached the end in the very frame of the widening, or whose fling was still travelling there, does not
follow until their next move. And a move down from there moves nothing, since they stand on the end, so no
scroll event says it, and at first they could push at the end and never follow (found in review). So a push
down on the end a widening left them on (`leftOnEnd`: by such a pull, or by a scroll that took nothing there)
is heard from the input itself (`takeEnd`: a key, or a wheel or a finger by `pushedDown`; `follow:pushed` in
the trace), until a scroll of their own that leaves the end, on a page not laid out anew, ends that. A jump or
a search's step leaves it: where that lands off the end nothing can be pushed there, and at the end a push is a push.
What scrolls something else is no push at the page (found in the second review: the next turn then carried off
what they were reading). So the whole gesture is asked, and what it does first decides it. One that goes as far
sideways as down scrolls a code block, and carries a little down with it; but a push may start askew, so that is
said only once it has gone 12px, or a finger 32 (the third review: a swipe whose first wheel leaned took nothing,
nor did the swipes after it). One over a box with more below (`boxTakesPush`: a turn's raw text, 70vh high) is
the box's, past the box's end too, until a wheel after a pause or another finger: they asked for the text in it.
The first pixels of a push that leans say nothing yet and may be what brings the box to its end, so the box is asked at
each event until the gesture has said what it asks (#s1433): asked only then, it had nothing left, and the page followed.
Chrome moves the box before the page hears of the wheel, so a lean whose first event alone takes all that is left still
finds the box at its end and is the page's, as is a wheel straight down that does (seen, not mended).
A key with the focus in such a box is the box's as well, but each press is asked by itself, so the next one at the
box's end is the page's. Whether the browser gives the rest of a real flick to the box or
to the page was not seen: over CDP, where each wheel seems to be a gesture of its own, Chrome handed the rest to
the page. A finger on the glass at the widening starts anew from there. Neither a real trackpad nor a finger on
glass was measured. The pull may also leave a pixel below them, and such a gesture then takes the page down it:
seen on CI, where the page followed after a sideways wheel. So a reader who stood on the end before a scroll and
does after it asks for it by a push alone. A wheel that a smooth step goes on through (#s1411) is not asked
either: `k` at the end goes up, and what is left of the flick before it would turn following on in the step's
first frame. The two read a wheel's gesture by pauses of their own: 200ms for whether it is older than the step
(`WHEEL_RUN_MS`), 500ms for whether it goes on with a push that was none (`WHEEL_GESTURE_MS`). Arrow Down that
pans a zoomed image on the offline page still counts as a push; it was only read, not played.
`…_a_column_that_widens_just_after_a_move_keeps_the_readers_row`
plays a wheel in the same task, 60 and 200ms before, and a finger, each against a reader at rest;
`…_a_push_at_the_end_after_a_widening_follows` wheels down, up and sideways and a key at the end after it;
`…_a_wheel_in_a_raw_turn_after_a_widening_reads_on_in_the_turn` the box, a push that leans over it too (the
contract also plays a wheel up and then down, and a finger).
**A move up right after the pull counts from where the pull left the offset (#s1408).** Where something reads the page's
height in the widening's own task, the browser pulls the offset there and then, and the reader may move up before the
next transaction. The view was off the end again by then, so the whole pull counted as theirs: 6px up took their row 112
to 285px further down in headless Chrome, on both pages, by a wheel and by a finger. Neither page's own controls read it
so. Now `P`'s offset says how far the pull went (`past`: how far past the new end it lies), and only the rest of the move
is theirs. They count as left on the end all the same (`leaveOnEnd`), since held at their row they mostly stand on it
again, where a push makes no scroll event. The offset doesn't say which came first. A reader who moved up by more than
`past` in that frame before the page got shorter was never pulled, and is held short of their own move by `past`: less
than they moved, and the row after it is held. To tell the two apart by where the offset stands as the input is heard was
tried and dropped: a real wheel has moved the view by then. The case above plays the move after the pull by 6, 30 and
300px too, reading the height in the widening's task, and the contract's rows on `madeUpPage` hold what `transact` makes
of a pull, that cost included, by what the page does.
**An input heard late still owns the scroll it makes (#s1030).** The 300ms window runs from the
input's stamp or from when the page heard it, whichever is later (`markIntent`). Behind a busy main
thread an input is heard well after its stamp, and what it scrolls once heard (a key's own scroll, a
page's handler) is stamped then. On CI the pinch case's first step, a scroll up from the followed end
made in the touch's handler, came more than 300ms past the touch's stamp: it read as no move of the
reader's (`heal`), the tail waited for rest, and the reader was put back at the end. The scroll
event's own stamp is still what is read against the window (#156: a scroll handler that runs late),
and the window now opens where the engine's other tests of the reader's hand (`inputOwnsPosition`,
so `confirmFollow`) already read the input.
`a_scroll_up_heard_late_leaves_the_end` (both pages) stamps its touch 600ms old through CDP.
**The button to the end is no input that moves the view (#s1370).** It takes the reader elsewhere, which
`readerLeft` is told (`lastMovedInput`, #s1336), but it opens no 300ms window: the engine moves them. For
a while it was stamped as an input (`markIntent`), and a clamp of the browser's in that window, a phone
turned just after, read as the reader leaving the end they had asked for, 40 times out of 40 in #s1361's
flicks. `the_end_asked_for_stays_the_end_when_the_browser_moves_it` holds it.
**A fling's momentum onto the end takes the pin (#s1089).** On an iPhone a reader up the page flung
back down, the finger lifted 314px short of the end, and the momentum carried the view onto it. The
page stayed not following, so the next turn left the view 3,493px above the end. A finger pushing to
the end took the pin every time. The momentum runs on with no input behind it, so once the intent
window (the classic page's 300ms, the app shell's 320ms) had closed its scroll events were no
one's: the arrival's `scroll` row read `user` false, verdict `none`, reach 0, `lag` over 900ms. The
touch glide was still on at the arrival; only the scroll handler did not count it. Now, for a reader
not following, a move down made while the touch glide lasts is judged as the reader's (`glided`, the
row's `glide`): at the true end it takes the pin, anywhere short of it nothing, and the place is
saved as a finger's move saves it. Only a move down counts. A clamp as the page gets shorter pulls
the offset up onto the end, and while a glide lasts the transaction counts a move across a relayout
as the reader's, so it does not take that clamp as its own (#s1004). A pinch still takes nothing, and a
follower's glide is judged as before. `…_a_fling_whose_momentum_reaches_the_end_follows` (both pages)
flicks a finger, lifts it about 970px short, and eases the offset onto the end over 700ms on a timer,
sending each scroll event itself. It asserts the arrival came past the window, then follows the next
turn. `…_a_fling_that_stops_short_of_the_end_does_not_follow` holds momentum stopping 40px and 400px
short, and momentum a new finger catches 300px short, which the finger then pushes on to the end. The
node contract drives each order on the engine.
The glide's move is read from the offset the event before it reported (`seen`: `topSeen`, or the
engine's own write since), never from `P`. The first fix read it from `topBelief()`, which is `P`'s
offset, and an iPhone walk of it (ac3d5a12, Mobile Safari, upright and sideways) pinned only 19 of
30 arrivals. On iOS the window update the engine runs about 1ms after each scroll event reads the
offset already moved to what the next event will report, and re-reads `P` there: over one pass's 911
moving rows, `glide` was true exactly when the row's offset was above the update before it, and 687
of them read as no move while the view was still moving. An arrival took the pin only after a
skipped frame, and slow even glides almost never. The move must also not be one up from the
furthest a transaction read the offset since the event before (`furthestRead`, kept by `transact`
from its `startTop` and cleared by each event heard), nor from `P` (`before`). A review of
5f40d687 found that `P` alone refuses nothing in the page's real order: a transaction that read the
offset a frame ahead and then laid the page out shorter (units at the end measured under their
estimates) has the browser clamp the offset onto the new end inside it, and
re-reads `P` at the clamp. The clamp's event comes after it, level with `P` and down from the event
before, so it took the pin. Read against what the transaction read, it is a move up: #s1004's clamp,
which takes nothing. In iOS's order the transaction's read is the next event's own offset, so a
glide's frames still count; over the walk's pass no moving row sat below the update's offset.
`…_a_clamp_onto_a_shorter_end_mid_glide_does_not_follow` (both pages) runs that order: in the
`lead` momentum, the first transaction to read the offset near the end shortens a block below the
transcript right after its read, the transaction's own correction for the clamp (the top pad,
while the glide lasts) moves the end again, and the clamp's event lands between the event before
and the read. Red on 5f40d687: the event read `glide` true and verdict `follow`.
One order is still taken as a glide: a clamp that comes before any transaction has read the offset
since the event before (a phone turned mid-glide, whose relayout clamps first) has no read to be
measured against, so its move down from the event before counts. No case drives it, and the iPhone
walk of 432e5754 (a turn landing mid-glide, upright and sideways) saw no false pin from it.
`…_a_fling_read_a_frame_ahead_reaches_the_end_and_follows` (both pages) runs the momentum in iOS's
order (`install_fling`'s `lead`): each step's offset is set with no event as soon as the step before
has sent its own, and Chrome's own scroll events are kept from the page while it lasts. It reads the
order back from the trace (the update before the arrival read the arrival's offset, and so did most
moving rows) before it asserts the pin; red on ac3d5a12. Headless Chrome cannot make iOS's momentum
or its overshoot past the end, so the walk is still the check: every moving row of a reader not
following should read `glide` true, and the arrival's verdict `follow`.
**Zoomed in, a follower is kept at the furthest end (#s995).** The same walk (case b, run fz3-p1)
had a reader drag to the document's end at 3.714, the visual viewport 203 tall against the box's
714, and acquire the end there, 511px past the box's end. The tail wrote the box's end, so two turns
later the view sat 511px short of the document's end and every turn moved it by what the zoom hid
(296 to 513px over the runs). `endTop` now answers the furthest offset where the frame says it is
zoomed in (`documentFrame`'s `zoomedIn`, the visual viewport's scale over 1). So the tail is placed
at the document's end, a follower's move up from it lets go as at scale 1 (read against the box's
end it was the rubber band and kept following), and a follower's spread away from the end lets go,
so the next turn leaves the view where the reader zoomed. A spread at the foot keeps the view on
the document's end and keeps following. A pinch's move up is not the reader heading up: zooming
back out at the end moves the offset up with the view's bottom held on the document's end, and a
follower's move up is held to the 2px acquire slack, so an `innerHeight` a frame behind would let
go; the pinch is judged within the hold instead (the review's finding; before, the gap read against
the box's end was below zero and the rubber band carried it). So is a pinch a transaction meets
before its scroll event (`confirmFollow`, #s1028): the walk's 0.25s zoom out from 3.7 read 130px up
and 43px short of the end there, and let go, though the scroll handler would have kept it. A pinch
out that fast also overshoots below scale 1 for a quarter second with the visual viewport's `scale`
held at 1 (the #s1032 walk: `innerHeight` 986 where the box is 714, the window wider with it), and
`documentFrame`'s `maxTop` read the wider window as a scrollbar's room, so the end was the box's and
the gap 90, past the hold. A window wider than its box by more than a scrollbar takes
(`SCROLLBAR_ROOM`, 24px) is zoomed out now, and its end is the visual viewport's. That end is
272px above the one Safari settles at a quarter second later, so a tail placed inside the overshoot
would land short and heal with a jump; the touch glide should hold that write until the view is
still, which the walk's trace is to confirm (no tail write between the let-go and the settle).
With the keyboard up the box's end still decides: `innerHeight` follows the finger there through a
drag (714, 640, 464, 279 in the walk's run d), and following there was found whole. Zoomed in with the keyboard up (a reader who
zooms in and then searches; the search box is 16px, so iOS does not zoom on focus) the furthest end
decides, unwalked. It all rests on the offset reaching `maxTop` wherever `innerHeight` is shorter
than the box, as iOS's Safari does; a desktop's pinch zoom keeps `innerHeight` the window's, so its
end stays the box's, and an element frame has no `zoomedIn`. Headless Chrome cannot zoom, so the
node contract holds it with the walk's numbers and the Simulator walk accepts it.
**A jump to a record lets go of the end (#s762, #s1054, #s1070, #s1075).** A commanded move with no
pin keeps following where it lands within the hold slack of the end (80px, `command()`), and a jump
that lands a record inside a section opens that record's row (`revealNavigationContext`), so the
content grows after the landing. With the pin kept the next measure took the view back to the end,
and the record went up by what had been left below it, under its section's head stuck at the top:
measured first on an iPhone held sideways for a press on a count of failed calls (#s1054), then in
headless Chrome for a link to a record, the Tasks pane's jump and the Agents pane's jump (#s1070).
So the app shell's `jumpToRecord` drops the pin for those, as it does for a search's or a filter's
step and the move to the top. A turn step keeps it only at the true end (`pin: "acquire"`, #s502).
At the true end of a live session the same jumps were carried off the top by the next turn: with no
pin a move there acquires the pin. #s1075 closed the ones that still did. The preview pane's jump to
an artifact drops the pin. A link to a record nested in another drops it on both moves: the second,
`landOnHash`'s `revealElement` of the row, passes `pin: "drop"`, as a press on a failure count
does. The classic page's deep link passes `"drop"` too. A click on a turn (the Turns pane, the turn
bar, the classic sidebar and bar) passes `"acquire"`, as a step does: within the slack short of the
end it lets go, and a click that lands the last turn at the true end goes on following. The classic
page had a second fault under its link: `goToId` opened the row's chain on the records alone, and
the next turn's re-emission shut the activity over the landed row. It now keeps that chain in
`userFolds`, as the app shell keeps it in its folds, and the view's saved folds carry it. A
filter's landing goes through `goToId` too, so setting the filter snapshots `userFolds` with the
folds and clearing it puts both back, as the app shell's clear puts back its whole folds map: what
the filter opened is shut again, after a reload as well (a reload while filtered saves the
overrides the filter found). While it is set, every arrival opens the hits' folds
again, but not one set since (`filterFolds`, written with `userFolds` by `keepFold`, #s1368): it once
opened, out of sight, a hit the reader had shut, and the rows leapt when a flick reached it, since the
engine knew its height as shut. The app shell opens a record's fold once for each filter
(`filterSeen.ids`), and shows a section whole once (`filterSeen.blocks`).
`classic_page_a_fold_set_under_a_filter_stays_so_when_a_turn_arrives` and
`app_shell_a_section_made_short_under_a_filter_stays_so_when_a_turn_arrives` hold it. A search step
keeps what it opens as well (`goTo`): on the record alone, a hit the reader had shut before was shut
over the match once its turn grew
(`classic_page_a_hit_a_search_step_opened_stays_open_when_its_turn_grows`). A fold that stands open
already is kept too: an earlier filter may have opened it (#s1378). And an arriving record says whether it
answers the filter as it comes in (`pushRecord`), before the search counts it: taken for hidden until the
filter's own pass, it left the count, and the hit the reader stood on lost its marker
(`classic_page_a_search_hit_keeps_its_marker_under_a_filter_when_its_turn_grows`). An app shell that opens at a link while following places the tail and
lands the link in the same task, before the browser reports that write, and the link's jump and its
reveal find the view already there and write nothing (#s1081). The jump's intent stamp forgot the
tail's write, so that write's late scroll event, at the true end inside the stamp's window, was read
as the reader's and took the pin back. A command the page stamps now keeps the engine's latest
instant write where no scroll event has reported it, the command wrote nothing and the offset is
still there (`keepUnheardWrite`, the trace's `kept`): that event is the engine's own. The reader's
own input still makes the next event theirs, a write already heard is forgotten as before, and a
command that writes keeps only its own write. A smooth write counts as heard once its arrival's event
came, and nothing is kept while the box has been hidden, since the transaction that brings it back
forgets the writes. `app_shell_a_link_opened_following_at_the_end_of_a_live_session_stays`
holds it, the browser's scroll events of the transcript held from the load until the link has landed
and the order read in the trace; its classic twin is coverage, since
the classic page opens a link not following and places nothing before it lands it.
The classic page's search step stamps intent itself (`stepHit`: Enter in the box is no input the
engine hears), so its stamp forgot the tail's write the same way, and a step that then wrote nothing
let that write's late event take back the pin the step drops (#s1087). A step writes nothing for a
hit already in comfortable view, which runs no command, and for one revealed under a phone's
keyboard at the true end, where `place` holds the view still. The step now reads `unheardWrite()`
before its stamp and keeps it after the landing (`keepUnheardWrite`).
`classic_page_a_search_step_to_a_hit_{in_view,under_the_keyboard}_stays_through_the_tail_s_late_event`
hold it, the document's scroll events held from before a live turn until the step has landed, and
the pin read in the trace (a step that runs no command records no state in the history).
`classic_page_the_reader_s_wheel_after_a_search_step_owns_the_tail_s_late_event` holds that the
reader's input after the step still makes that event theirs.
`app_shell_a_reader_back_at_the_end_after_a_link_opened_following_follows`,
`app_shell_the_reader_s_input_after_a_link_opened_following_owns_the_tail_s_late_event` and
`app_shell_a_scroll_after_a_link_followed_at_the_end_is_the_reader_s` hold what must not change, and
the node contract drives each order on the engine itself. An iPhone walk once saw an artifact jump
near the end of a live session land at the true end with following on (1 pass in 10, under load). A
tap's own input forgets the write before its command runs, so this covers that only where the tail
was written between the tap and the jump; it is not verified.
`app_shell_a_{failed_call,link,task_jump}_landed_near_the_end_stays_below_its_head`,
`…_an_agent_jump_…` and the phone-sideways failed-call and link cases hold it near the end: a first
page measures the session, and a second, in a browser of its own, is sized so the landing ends 40px
short of the end. At the true end:
`app_shell_{a_task,an_agent,an_artifact}_jump_landed_at_the_end_of_a_live_session_stays`,
`{classic_page,app_shell}_a_link_landed_at_the_end_of_a_live_session_stays`,
`app_shell_a_link_followed_at_the_end_of_a_live_session_stays` and
`{classic_page,app_shell}_a_turn_click_at_the_end_of_a_live_session_lets_go_within_the_slack`.
The task and agent cases at the true end, and the artifact case near it, pass on the code before
#s1075 and are coverage. `classic_page_tool_filter_hides_and_lands` reloads after clearing its
filter and holds the Read's activity row shut.
**The engine's design as a framework** — the model, its fourteen numbered invariants with what
holds each today (construction, a timer, or only a case), the seams a page implements, and the
#196 refactors — is `design/virtual-window-framework.md` (#195); the history that led to it is
`design/virtual-window.md` and `design/one-engine-two-pages.md`.
**A renderer stall is not an engine bug (#204).** On 2026-09-12, with the machine in distress
(dozens of stranded Chromes), the walk probe saw the classic page stop delivering animation
frames and scroll events mid-walk while `scrollTop` kept advancing and rects kept moving: the
main thread answered layout, nothing was painted or dispatched, and the engine was never told
about the scroll. It did not reproduce in 24 walk runs on a quiet machine (the current and the
stage-5 engine, a second Chrome, held memory pressure to 27 % free, eight idle Chromes). What
did show, at small scale: a fresh headless tab on a healthy static page ticks lazily — most
300 ms samples read 1 frame and 0 scroll events even as `scrollTop` was written, one in ten
read 24 and 21 (`harness::renderer_activity`) — so headless frame production is lazy per tab
and the stall is that laziness at the scale of a walk. No page-side watchdog exists for it;
`until` ends a timed-out wait with `harness::renderer_verdict`, two samples verbatim, so the
renderer is read before the engine. The owner asked that it not be chased further.
**A code-size step keeps what the reader reads in place** (#s982). `P` holds the record that
straddles the scroller's top by the line it sat at, which a change of height elsewhere in the
record must not move. A code size changes the height of the record's own lines, though: parked with
a 3000px pane's foot alone in view, the minus key shrank the pane by 120px, its top kept its line
3000px above the view, and the reply below it went from 40px to −81px, out of sight. After the
reader's step (the keys, `setMono`, or a block's own A− A+, `stepBlockSize`), the classic page calls
the engine's `sizeStepped`, which measures at once with `rescale`: the share of the record above the
view is kept at its new height, as for a width change (`rescaled`, #s913), since a pane's lines take
height in proportion to the size. Wrapping and a text size do not reflow a record in proportion:
a wrap step holds the first line in sight instead (#s985, below). The scaling is exact when the pane is the whole row; with other text
in the row it is off by at most what the step changed. The step is also a fresh layout (`relaid`):
near a session's end the browser pulls the offset back as the page loses height, and a size key is
no move of the reader's, so that pull is not added to the placement (added, it carried the reply
90px down with 30px left below the view). On the app shell a pane of short lines keeps its height
across a size step (3549px at 12px and at 11.5px), so nothing moves there. Long lines that wrap anew
do lose rows: a block's own A− A+ go through `sizeStepped` there too since #s1011, and over
wrapped lines they hold the first line in sight, as the page-wide keys do (#s985, below).
`classic_page_a_code_size_step_keeps_the_reader_in_place` and
its app-shell twin hold the reply's line across minus and plus, the code line at the top for a
reader halfway down, the reply's line across the pane's own minus, and, near the end, the line of
the reply after a Read's output.
A search hit landed deep in a long output is a landing held by the output's row, and the first step
after it scales that row's share too (#s1002): `readLanding` gives a held landing its row's height
(`blockHeight`), as it gives it its item's (#s979). Without it the row's top kept its line 2710px
above the view, and the hit on line 150 of 160 rose from 120px to 9px with one minus key. The share
kept is the one above the view's top, so the hit still moves by its own line's share of the change,
about 5px at the page's line; keeping the line below the bars instead is #s1003.
`classic_page_a_code_size_step_after_a_search_landing_keeps_the_hit` and its twin hold it.

**A wrap step keeps the first line in sight on its line** (#s985). Wrapping does not reflow a pane
in proportion, so neither its top nor a share holds the reader: held by its top, wrapping a pane
whose foot alone was in sight took it from 1774px to 5111px on the app shell and the reply below it
3337px down; a share is off by the visible part times what the pane grew. So a step that reflows
code notes, before the page moves, the first thing that begins in sight below the bars (#s986's
band): a code line where one does (the page's `lineSelector`, `.nrow` on the classic page, `.line`
on the app shell), else a row or the record (`noteReflow`). The step's transaction finds it again by
record, row and line number, its elements rebuilt or not, and places its row so that the line keeps
its line (`relined`, the transaction's `reflow`). The reply then moves only by what the lines in
sight gained. A landing in force keeps its own line. The steps that take a note: the classic page's
wrap key and a pane's own wrap control (`setWrap`, `toggleBlockWrap`, then `reflowed`); on the app
shell the wrap key and a size step (`applyReading`, through `remeasure`) and a pane's own wrap
control (`setCodeOverride`, through `rerender`), and its own size control over wrapped lines
(`setCodeOverride`, through `sizeStepped` since #s1011: the note rides the size step's transaction,
so the clamp onto the end stays the engine's own). Without wrapping that size control keeps the
share above the band's edge (#s1003, below). The classic page's size step keeps #s982's
share; which line it holds below the bars is #s1003's (over wrapped lines the share moved the first
line in sight 6.75px). `classic_page_a_wrap_step_keeps_the_reader_in_place` and its app-shell twin
hold the first line in sight across the wrap key with the pane's foot in sight and mid-pane (where
the pane's first half is short lines, so a share is not the line), a size step over wrapped lines
(the app shell), and the pane's own wrap control.

**The share kept is the one above the band's edge** (#s1003). The #s982 walk (iPhone 17 Pro, the
classic page) found the share kept above the view's own top, which lies under the classic page's
top bar and the turn bar stuck under it (to about 111px upright). So the code line just below the
bars, the first one the reader reads, moved by the bars' height times the change, and the reply
below a pane whose foot was in view by the foot's height times it: a 3008px Read losing 160px moved
the reply 4, 11 and 19px with the foot at 98, 228 and 388px. `rescaled` now keeps the share above
the band's edge (`band`, #s986), where the anchor is picked, for a code-size step and a width change
alike. With a pane's foot in view, its lines in sight still take less height, so the code line at
the bars keeps its place and the reply below rises by what those lines lost: (foot − band) × the
change, about 6px and 15px for the walk's 228 and 388. Holding the reply instead would move the code
line at the bars by as much the other way, and a revealed search hit (#s1002) sits at that line. A
foot under the bars leaves the reply as the anchor, which keeps its line. On the app shell the band
is its turn bar, and a size step over short lines moves nothing there. `classic_page_a_code_size_step_holds_the_line_below_the_bars`
holds the code line at the band for a reader halfway down the code and for one at its foot, bounds
the reply's rise by what the lines in sight lost, and holds the reply with the foot under the bars,
two steps each way.
