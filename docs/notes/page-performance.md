# What a write to the page costs

The restyle a text change can cause beside a large guest, writing only what changed, and holding writes while a finger is on the page. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**Beside a large guest, one text change can restyle the whole page** (#s731, measured with mdrev's
view of a 1,500-line file, 54,000 elements: about 280ms a time). Chrome does it at ANY text change,
and at any element added, while some `:has()` rules are in the page: mdrev's eight on their own
(mdviewer #s3149), and ours, `….header-searchbox:has(…) input::placeholder`, together with the
app's `:root:has(…)` rules, while other `:has()` rules short of their subject cost nothing. Which
ones do it is measured: `a_text_change_beside_a_large_page_restyles_only_what_it_touched`
holds the page's own stylesheets to it (ours is a sibling selector now), and has the last word. One shape was slow each
time it was measured: a `:has()` before a last part that names no class, id or attribute of its own
(`.head:has(.badge)>.badges>span`, #s1239; `span:is(.add,.del)` too). `ui_contract.mjs` reads the selectors of
`production.css` and of the sheets made from it, and refuses that shape in the spellings that were measured (#s1243).
The generator had written four more, a phone's rules for every `button`, `input`, `textarea` and `select` of the page,
which the case, with only spans, did not see (#s1245): it measures beside each of those tags now, and those rules hang
on a class the app copies from the view to the page's root (`view-phone`). Shared-Codex mode's own sheet,
`monitor.css`, had 28 selectors of the shape, unread by either check; its phone rules hang on the same class now, its
rules for a phone held sideways on the view itself, which holds what they style, and both checks read it (#s1250):
`ui_contract.mjs` reads every sheet of ours, and the case measures again with that sheet in the page. And a poll that changes
nothing writes nothing (the header through `setText` and `setMarkup`; the filter's counts, the
compose box's line and its image strip each compare first), held by
`a_session_list_poll_that_changes_nothing_writes_nothing_to_the_page` and, for the strip,
`a_herdr_session_takes_images_from_the_compose_box`. Since #s753 that holds for every writer a fill,
a tailed turn or a tap reaches, and for attributes too (`setAttr`, `setHidden`, `setTitle`, `setClass`,
`setMarkupAs` in `session-view.js`; `toggle(name, false)` and `toggle(name, true)`, never `remove` or
`add`, which write the list whether or not the class changes; a class taken off to measure only where
it is on): on a phone, measured on iOS 27.0, a write that changed nothing just after a tap's synthetic
mousemove cost the tap its click as a change does (3 of 20 taps on the Tasks sheet, none once each
writer compared first), and the head's pieces and a live session's turns write the page about every
45ms. `a_fill_and_a_tailed_turn_write_nothing_that_changes_nothing` watches the whole page on a phone
over four fills, three tailed turns (one drawing a code box), the Tasks sheet opened and closed and a
search, counting a write that changed nothing and an attribute a batch changed and put back (408 and
more before #s753), the virtual window's own included (#s755): a unit drawn again into the markup it
has stays as it is (`keepsEqualUnits`, the app shell's alone, since the classic page's attachment
links close over bytes, paths and stamps they never draw) and still goes through the page's mount
pass, where a prompt that fit at the old width is clamped at the new one, a unit just drawn takes the
code bars' paint and then the search's marks before the engine compares it (the viewport's `drawn`,
in the order `afterRender` paints the window), a
group not stuck carries no `data-prod-sticky`, and the pads are written only where they change, a
bottom pad that only grows waiting, in a records transaction, for the mount that writes it. A case
whose premise is a unit drawn again under the reader makes the mounted one differ first
(`harness::unkeep_unit`). Under a query a record root is marked again only where its marks would
change (#s760, `markRoots` and `searchMarked`): it was drawn again, the query, its whole words, its
scope, its `o(…)` tools or the current hit moved for it, it came into the hits or left them, or what
it holds was written in place (its text, or its marks taken out by a writer), read back from its text
and its count of marks, never written; `markSearch` used to take every mark in the window out and put
it back at each reconcile. The case counts marks taken out and put back in a record root the batch
kept, and walks the current hit, a step and three writes in place (a text over a mark, a mark's
element written with its own text, a hit added beside the marks). The Turns pane is written by ROWS (#s753,
`writeRows`): only the rows whose markup changed, nothing when none did. It wrote every row at
every records change, so a session of 10,000 turns read by turn, with its Turns sheet open on a
phone, restyled the whole list at every piece of the head (1.3-1.7 s each in Safari on the iOS 26.4
Simulator) and iOS 27 dropped the taps that came while it did
(`a_fill_rewrites_only_the_turns_pane_rows_it_changed`). **Nor are the outline panes written under a
finger** (#s753, `navHeld` in `session-view.js`): iOS WebKit withholds a tap's click when what is
shown changes just after the tap's synthetic mousemove, and with the Turns sheet open the head
replaced a shown row about every 39ms, so measured on iOS 27.0 the glyph's tap got no click, every
time. From a touch's press until its click, or 400ms after it lifts or is cancelled without one (the
last finger's, with two down), the panes' render and the current row's mark only note that they are
wanted, and the click's dispatch writes what waited, before its own handlers; a mouse or a pen is never
held (`a_finger_on_the_page_holds_the_outline_panes_until_its_click`). **Nor is the transcript**
(#s758, `touchRecords`): on iOS 27.0 all 12 taps of 100 the dock lost on a live session filling by
turn had the transcript's window remounted between touchstart and touchend, and at most 2 of the 88
that clicked had one there. So under the same hold a records change and a piece of the head wait
(`updateRecords`, `takeFills`; a still view's release goes back through it, since it can come between
a lift and its click), and go in on a timer just after the click's handlers, which act on the
transcript the reader tapped; a run of presses holds them at most 2 s (`TOUCH_HOLD_MAX`, judged by a
timer of its own, never the clock again) from the first one held, and a press after a capped
press's release holds again (`a_finger_on_the_page_holds_the_transcript_until_its_click`,
`a_finger_resting_on_the_page_holds_the_transcript_no_longer_than_its_cap`). A
pane render no records change asks for (the index landing) is still what the click's own dispatch
writes (`a_finger_holds_a_pane_render_the_index_asks_for_and_its_click_writes_it`). So a handler may
be given a row that write took out of the page, and an index read against the list before the tap: a
task card is for the task the row's key names now (`data-task-key`; a task gone opens nothing), beside
the row drawn for it, else beside the list, never at the corner a node out of the page measures at,
and focus goes back to that row as it closes (#s756,
`a_task_card_opens_beside_its_row_when_the_tap_redrew_it`). **Nor is the session list** (#s1105,
`treeHeld` in `session-list-view.js`): on an iPad (iOS 27.2, de-replay's walk, real XCUITest taps),
2 of 247 taps on the outline's overlay rows got no click, and in exactly those 2 the index's refresh
rewrote the list's `#tree` (9 nodes in, 9 out) 41 and 49ms after touchstart, before touchend at about
77ms; WebKit sent only the tap's hover half, no mousedown, mouseup or click. None of the 245 that
clicked had a write there. The list keeps its own hold, with listeners of its own (a host may mount it
without the view), in the same window: from a touch's press until its click, or 400ms after the last
finger lifts or is cancelled without one, `renderTree` only notes that it is wanted (the tree, the
rail's marks and their flyout with it), and draws just after the click's handlers, which may draw it
themselves; a run of presses holds it at most 2 s from the first draw held (`FINGER_HOLD_MAX`, its own
timer), and a mouse or a pen is never held
(`a_finger_on_the_page_holds_the_session_list_until_its_click`,
`a_finger_resting_on_the_page_holds_the_session_list_no_longer_than_its_cap`). A press that outlasts
those 2 s has the list drawn under it, and the click of its lift goes to the row that stands there by
then: that opened another session (#s1495, 1.742.0 too). So once the node pressed is gone, a click that
began or ends on an entry of the list (a row, a head, a "Show more", a hide's Restore) counts only on
the same entry, drawn again; on another it does nothing (`fingerOn`). A key's or a script's click
always counts. (`the_list_by_activity_goes_by_the_age_it_prints_and_by_name_only_within_one`, parts 5
to 7.)

**Nor are ⌘K's results** (#s1424, `holdJump` in `app-mount.js`): while a finger or a mouse button
is down on them an answer of the index only notes that a drawing is wanted. It is made 400 ms after
the press ends (a finger's, when no touch that began in the results is left), or 5 s after a press
the page never hears end (`a_finger_on_the_results_keeps_its_row_until_its_click`,
`a_held_mouse_button_keeps_its_row_until_its_click`). What the reader types is drawn at once.

**The classic page's meta record** (`renderMeta` in `export.js`) comes whenever the session's usage
moves, every few seconds on a live session, so what it draws is compared before it is written. The
title, the session's bits and the duration line since #s966 (`phone.md` has the detail and its
cases); the duration is read from the top level, where the offline bundle puts it, or else from
`usage`, where the served page's stream and pull carry it (#s972), and a changed one is written
into the span it has. The task panel, the runtime box and the crumbs since #s973: each is drawn
aside and made the box's children by `syncKids`, which keeps every child that reads exactly as the
one wanted under the same key (`isEqualNode`; a card by its task, a section head, a runtime row or
a crumb by its class and first words) and writes only the others. What it does not keep it takes
out first, so a kept node stays where it is, never moved to close the gap a changed one leaves: a
card a finger is on in the Tasks panel keeps its node and its place, and an open card stays open. The panel's title, the Tasks menu's
wrapper and the ↑ button compare first too (`setDisplay` for a display: Chrome queues no mutation
for a same-value write, so a case cannot see one, and the compare is what holds it), and the panel
centres its running tasks only when its list changed. Held by
`a_classic_meta_record_that_changes_no_task_runtime_or_crumb_writes_none_there` (upright, on a
sub-agent's page with the panel open and a card open: a record that moves only the usage writes
nothing to the list, its title, the runtime box, the crumbs or the ↑, and every node is the one it
was) and `a_classic_meta_record_that_changes_tasks_and_the_runtime_writes_just_those` (a record
that finishes one task, starts another and names a newer client redraws those two cards and the
client row, and keeps the third card, the runtime box's head and the crumbs, none of them moved). The
ancestry in the crumbs cannot change under a live page, since the server derives it once, as it first
serves the session; the current crumb shows the page's title, which a meta record's title can change,
and its key carries that text, so a new title replaces that one crumb.
