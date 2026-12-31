# Search in a session

Where a search step lands, what it counts as seen, and the query's one prefix. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**A search step knows what covers the transcript's foot** (`searchFloor`, #s248, #s257): the phone's
dock, an open compose box (native mode's is resident) and native mode's runtime panel above it, each
while it is drawn, at any width. A match under one is neither counted as already seen nor left there
by a landing, except at the view's end, where nothing can lift it (a phone's keyboard, a tall
panel): there it counts as seen, or the steps bounce between the last two hits and never wrap.
Under a phone's keyboard the step then puts the keyboard down, so the hit shows (#s1042, `phone.md`).
A landing also keeps the match below the turn bar sticking over a desktop's transcript top, drawn
or faded (`searchCeiling`, #s263): it puts the match a third of the way down the space between the
bar and the cover, at most 120px down. Measured from the column's top, a cover within 93px of it (a
short window with the box open) left the match behind the bar. A step's "already seen" keeps the
column's top: a hit the reader scrolled up behind the bar is behind them, not ahead. Inside a
process group the landing also keeps the match below the group's head (#s267), which sticks at the
top once a match deep inside is revealed: a phone held sideways with the keyboard up leaves about
75px above the find pill, and a third of it put the match behind the 40px head. And the landing never
puts the match so far down that it crosses the cover: in a short space the third is capped at the
space less the match's own height. Every other jump into a group (a task, an agent, an artifact, a
Turns tick, a deep link) lands its record below that head too, 12px under it and never above the
plain landing (#s759, `groupLanding` in `viewport.js`): at a phone's 12px landing the head covered 27
of a one-line record head's 30px (`a_jump_into_a_process_group_lands_its_record_below_the_group_head`).
The browser's own scroll for a control Tab reaches knows only the transcript's `scroll-padding-top`
(52px at a desk, the turn bar alone), so a control inside a section asks for 44px more above it
(`scroll-margin-top`, `:focus-visible` only, never in the head itself): at a desk the head sticks at
31px and is 40px tall, and a control Tab reached at 57px stayed under it (#s1067,
`app_shell_tab_brings_a_control_out_from_under_a_stuck_group_head`). The page's own focus calls
reach no control inside a section without `preventScroll` (2026-12-15), so the margin moves nothing
else.
A step remembers the hit it landed, and the next step goes on from THAT hit when the current one
is not in sight, while its record still crosses the view, until the reader moves: a scroll within
the intent window of input that came after the landing, or a new query (#s259). The jump stamps
intent itself, and its own scroll used to clear that memory; and a step re-entering from the top
started at the first hit of the unit there. So where a cover reaches the transcript's top (native
mode in a short window) every step landed the same hit again, or fell back inside a unit holding
several. The record's being in view is what catches a move the engine never hears as input (a key
the browser scrolls with natively, the browser's own find): that reader enters at the hit nearest
them. Both read RECORDS, not units (#s264): the re-entry starts at the last record row drawn at or
above the spy's line inside the unit there (`recordIndexAtTop`, the unit's first where none is
drawn), and the landed hit is in view by its own row (its unit's where the row is not drawn). A
process unit groups a turn's calls and can
be thousands of pixels tall, so the unit sent a reader deep inside one back to its first hit, and
kept going on from a hit they had scrolled away from inside it. A filter's landing reads the same
place. A step goes from record to record: a Codex unit holds a record per command, while Claude's
consecutive Bash, Read and thinking are ONE act record (each call a sub-row under the record's own
row; Edit, Write and Skill stand alone), whose hits are one match.
The cases are `a_desktop_search_step_never_leaves_a_match_under_the_compose_box`,
`a_desktop_search_first_step_lands_on_a_first_hit_under_the_compose_box`,
`a_phone_search_with_the_keyboard_up_wraps_past_a_last_hit_under_the_dock`,
`native_desktop_search_step_never_leaves_a_match_under_the_composer`,
`native_search_steps_move_on_when_the_composer_covers_the_whole_column`,
`a_search_step_after_an_unheard_move_enters_at_the_nearest_hit`,
`a_search_step_in_a_short_space_leaves_the_match_below_the_turn_bar`,
`a_search_step_deep_inside_a_tall_unit_enters_at_the_record_there` and
`a_phone_search_held_sideways_lands_a_match_below_its_process_head`.
The classic page's search step judges and lands by the visible band (`visibleBand`, #s1001): the
part of the window the reader sees, in rect coordinates, from the top bar's top plus
`visualViewport.offsetTop` for the visual viewport's height. With a phone's keyboard up iOS keeps
`innerHeight` at the whole window and measures rects from the visible part's top (an iPhone 17 Pro
upright: 714, the visible part 376 at offsetTop 186, the bar at −186), while Chrome zoomed in
measures them from the layout viewport's top; the bar is fixed at the layout top, so the one rule
covers both. While the search field has the keyboard, the bar rides that pan (`rideBar`, #s1446): fixed to the
layout viewport's top, it left the glass upright, its field and arrows with it (Simulator, its top at
−214 to −360). It is drawn down by `visualViewport.offsetTop` at no pinch zoom, and the band goes on
being measured from where the layout has it (`barBox`), its bottom from where it is drawn; the
browser cases' band (`band_hit`) takes the ride back off
(`classic_page_a_phone_s_search_bar_stays_on_the_glass_when_the_keyboard_pans_the_page`). A press on
another of its buttons takes the field's focus before the click, so the bar goes back only once the
click has landed (`barPressed`,
`classic_page_a_finger_on_the_search_bar_s_other_buttons_meets_them_while_the_keyboard_is_up`). A hit counts as already on screen only inside the band, below what covers the band's
top where it shows: the top bar, and the turn bar stuck under it (#s1017). The turn bar counts to
the depth #s986's `coveredBand` gives it, to the bottom it has where it sticks, lit or not. The band
measures it from the bar's top, since both stick to the layout viewport's top; `coveredBand` measures
from 0. They agree while the bar's top is 0 and differ with the keyboard up upright (the bar at
−186), where the band's measure is right: the bars lie above the visible part (#s1023). A mounted
hit under the keyboard, under the
bars or above the visible part is brought into it (#s1000,
`classic_page_a_phone_search_step_moves_a_hit_from_under_the_keyboard`,
`classic_page_a_phone_search_step_moves_a_hit_from_above_the_visible_band`,
`classic_page_a_phone_search_step_moves_a_hit_hidden_above_the_screen_with_the_bar_off_it`). A
current hit outside the band is not where the reader is, so the next step enters afresh
(`classic_page_a_phone_search_step_reenters_when_its_current_hit_is_under_the_keyboard`), from the
band's top (no case yet holds a re-entry with the band's top off the window's). The
landing line is `GOTO_Y` below the band's top where a line fits there, and never above the
comfortable band's top: the bars reach 111px of `GOTO_Y`'s 120 (#s1017). Else it is a third of the
band. A band whose top is the layout viewport's that holds a line below the bars holds it at
`GOTO_Y` too, to within a pixel, so since #s1017 the fallback serves a short band whose top lies
lower, as a view zoomed in far has: 120px of it 40px down the page, its top under the bars, leaves
33px for a line where `GOTO_Y`'s would cross its foot (#s1023,
`classic_page_a_search_step_zoomed_in_far_lands_a_third_of_the_way_down_the_band`). Zoomed in by a
pinch to twice the scale, the band is tall enough for `GOTO_Y`
(`classic_page_a_zoomed_search_step_lands_inside_the_visible_band`). The Home Screen app held
sideways reached the fallback before the turn bar counted, and now holds no line. Where
no landing can show the hit, the step puts the keyboard down by blurring the search field: in the
session's last lines, since the page is at its end and iOS keeps `innerHeight` until the reader
drags (#s996, Hong's choice on #s999,
`classic_page_a_phone_search_step_puts_the_keyboard_down_for_a_hit_hidden_at_the_end`), and where
the band holds no line, as Safari held sideways leaves about 16px under the bar (#s1001,
`classic_page_a_phone_held_sideways_puts_the_keyboard_down_where_no_hit_fits_above_it`), and as
a Home Screen app held sideways, whose 126px the top bar and the lit turn bar leave 15px of
(#s1017, the rule of #s1008,
`classic_page_a_phone_held_sideways_as_a_home_screen_app_puts_the_keyboard_down_under_the_lit_turn_bar`;
#s1001 counted the bar alone and landed the hit under the turn bar with the keyboard up). Mid-page
with a band that holds a line, the keyboard stays. A step lands, and judges the keyboard, by the
band it read before its own writes (#s1027). From the session's end it first jumps to the hit's
record, which the page has not mounted. In walk24 on an iPhone 17 Pro, held sideways as a Home
Screen app with the keyboard up, the landing line read after a 9808px jump came to 9922 (9899 on
main), so the placement, −8387, was clamped to the page's top. Both numbers fit the fixed top bar's
box read about 9802px down: iOS had not yet moved the bar with the page
(`classic_page_a_search_step_from_the_end_sideways_as_a_home_screen_app_lands_its_hit_in_sight`,
whose stand-in lags the bar's box behind a script scroll until the page hears it). walk27 then
measured it: after a 9800px script scroll with the keyboard up, the bar's box read 9751.7 in the
same task and the next frame, and 0 only after 100ms; with the keyboard down, 0 at once. So
`goToId` lands by the band it read before its jump too (#s1034). Its callers are a turn in the side
list, the lit turn bar, the turn step, the filter's step and a deep link
(`classic_page_a_sidebar_turn_from_the_end_sideways_as_a_home_screen_app_lands_in_sight` and its lit
turn bar twin). Setting a filter shrinks the page and moves its scroll before `goToId` runs, so it
reads the band before its first write and hands it to `goToId` (#s1036; walk28 from the session's
end: 14277 to 4004px, the first hit asked for −6599 and sat at 3719,
`classic_page_a_filter_set_from_the_end_sideways_as_a_home_screen_app_lands_in_sight`). A filter's
landing, set or stepped, then holds the lit turn bar on the turn of its hit while the view stays
where it left it, as a turn step holds its turn (#s1038, `holdLandedTurn`): the filtered page often
ends just below its last hits, and at the end the bar's end rule named the last turn (walk29, held
sideways: turn 39's hit at 120, 3px from the end, under "Turn 40";
`classic_page_a_filter_set_from_the_end_names_the_hits_turn_on_the_turn_bar` and its sideways
twin). A search step holds the bar on its hit's turn the same way, taken after its landing and the
keyboard (#s1039; walk30, held sideways: turn 39's last sentence at 158..177, 0px from the end, under
"Turn 40"; `classic_page_a_search_step_at_the_end_names_the_hits_turn_on_the_turn_bar` and its
sideways twin). The reader's wheel, touch or scroll key on the transcript ends every hold (a turn
step's or a turn click's, #s487; a filter landing's; a search step's) and repaints the bar at once,
since at the page's end it moves nothing and no scroll would
(`classic_page_a_search_steps_hold_on_its_hits_turn_ends_when_the_reader_wheels`). With the
search field focused, `goToId` puts the keyboard down where its target's first line would not
show, by a search step's rule and the band it read first (#s1037, the maintainer's option (a)):
held sideways as a Home Screen app, its target landed at 120 with 6px inside the keyboard's 126px
(`classic_page_a_sidebar_turn_from_the_end_sideways_as_a_home_screen_app_puts_the_keyboard_down`,
its lit turn bar and filter twins). A record can run on below the keyboard, so only its first line
counts, where a search mark counts whole: upright, wherever the target's first line shows, the
keyboard stays, at the page's end too, where a whole-rect test put it down under a tall turn
(`classic_page_a_tall_turn_at_the_end_upright_keeps_the_keyboard_up_while_its_first_line_shows`). The app shell's
step lands above its find pill, which rides the keyboard
(`app_shell_a_phone_search_step_moves_a_hit_from_under_the_keyboard`). Its search step, its filter's
landing as it is set and each step of the filter hold the turn bar and the Turns pane on the turn
that holds the hit while the hit's unit stays where the landing left it, as a turn step holds its
turn (#s1041, `holdLandedTurn` in `session-view.js`): the shell's end rule (#199) names the last
turn within 80px of the end, so a hit in the turn before a short last one named the last turn
(`app_shell_a_filter_set_from_the_end_names_the_hits_turn_on_the_turn_bar`,
`app_shell_a_search_step_at_the_end_names_the_hits_turn_on_the_turn_bar`). The reader's input on
the transcript ends the hold and paints the bar afresh (`letGoOfTheTurn`): a wheel down at the end
moves nothing, so no scroll event did, and the bar went on naming the hit's turn
(`app_shell_a_search_steps_hold_on_its_hits_turn_ends_when_the_reader_wheels`).

**The query is
ONE prefix at the start of the box** (#367, `design/in-session-search.md` §9): letters u a t o w
then a colon, `o(…)` naming tools by letter (`o(BR)`) or name (`o(Bash,Read)`); `scope:`, `tool:` and
the letters b, r, e stop working (owner). The letters are a UNION and `o(…)` narrows only the tools
class (`uo(B): x` is your turns or Bash calls), so nothing can contradict — #356's greying, clash
label and filter intersection are gone. Common tools have RESERVED letters (`shared/search.js`
`RESERVED_TOOLS`: B Bash, R Read, W Write, E Update, A Agent, S Skill, Q AskUserQuestion, F WebFetch)
never given to another tool; the rest are per session. The filter popover's tools are checkboxes
nested under its Tools row (the list moved up at load; the Tool types heading hidden). A scope row is
one line of four things, the tick, the label, the hit count and the letter, so its grid has four
columns (#s1263, `app_shell_a_scope_row_with_its_count_is_one_line`). A step brings
the match into view on BOTH axes (#354): outputs do not wrap on a phone, so a hit far along a line
sat past its block's right edge while the vertical landing was exact (the owner's export: every
step inside one 175,539 px agent process, at the right offset) — `landOnCurrentMark` now scrolls
the mark's own horizontally scrolling block (its `scrollLeft`, never the transcript's offset).

**A phrase is found as it reads, whatever it crosses** (#s1438). "The **north mast** stands" holds
"north mast stands". Both pages and the server read a record by one rule (`stripTags` in
`shared/search.js`, `strip_str` in `search_match.rs`, held to each other by `parity_with_the_page`): a
tag inside a line of words (bold, italics, struck-out words, code, a link, the highlighter's spans)
leaves nothing, a line break a space, and every other tag a newline, which no query holds, so no hit
joins two paragraphs, items or cells. Before, the app shell and the server read a space for every tag
and missed the phrase, in code as well ("fn main(" in a highlighted file); the classic page read a
scratch element's text, which found it, joined a paragraph's last word to the next one's first, and
marked nothing, since both pages marked inside one text at a time. `&amp;` is decoded last, so an entity
written out in code (`&lt;b&gt;`) is found as the page shows it; decoded first, as the app shell and the
server had it, it was counted as `<b>` and never marked. A new inline tag in the renderer goes into
`INLINE` and `tag_leaves`, a new class of the highlighter into `RUN_CLASSES`
(`a_line_of_words_is_the_same_on_the_page`). The pages mark through the shared `markHits`: a hit is looked
for in the run of texts that read on from one another, which ends where the text's line does and at
any element the page itself names by a class (a gutter's number and its code are not one word). A hit
is ONE `mark.search-mark` (`mark.hl` on the classic page), on its first piece, and each later piece is
a `-more` mark painted with it, so what counts or steps by marks counts hits; what asks whether a hit
is in sight sideways asks of all its pieces (`hitRect`). Raw view shows a prompt's own stars, so there a
phrase across them is counted and not marked. The cases are
`{classic_page,app_shell}_finds_a_phrase_across_marks`.
A command's note begins with the name of a file it changed, as a link with a class (the app shell's
`renderer-note-file`, the classic page's `tool-path note-file`), so both are in `RUN_CLASSES` too: a
phrase that began with the name was counted and not marked (#s1441). A head's path has `tool-path`
alone and stays apart from the words beside it. The same two cases hold it, with a contract row. On this Mac's own sessions, 60 of 2,226 phrases
taken from prompts and replies were not found before, 12 after (2026-12-30).

**The hits a search marks come into sight sideways as they are marked** (#s1056), as typed and
after every render, not only the current one a step lands on. The box searches as the reader types
and moves the transcript only on a step, so a hit far along an unwrapped line (an output, a file
view, a code block, a card head's command cut by its ellipsis) sat past its block's right edge while
the box said "1 hit", at 390px every such hit. `revealHitsSideways` (`session-view.js`) scrolls
each block that holds hits and shows none of them to its first (the current one where it holds it),
its `scrollLeft` alone: typing never moves the transcript up or down. A block is looked at once per
query, so one the reader scrolls back stays where they put it, through a redraw of its unit too; one
moved for a query it no longer matches goes back where it was, unless the reader moved it since.
A unit the engine draws as a new element (a live turn that grows, a phone turned, a unit mounted
again) draws its blocks anew at their lines' start, so where the reader put a block is kept for the
rest of the query by what the block holds, its text's length and ends (`readerPlaces`), read from
the block's own scroll events, and the new block is put back there rather than moved to its hit
again (#s1073). A scroll is the reader's place only when it follows their own input on that block
(#s1083): a finger landing on it, moving or lifting, a wheel, or a mouse's or pen's press on it
(held until it lets go), or a sideways key. The first scroll must come within 400ms of the input,
and each next one within 400ms of the one before, so a glide stays theirs. On a page held by its own
work a scroll that followed the input at once is heard only when the hold ends: a wheel, then the page
held 700ms, lost the place the reader had set, and a loaded box did the same to two cases (#s1343). So a
window also stays open until the page has drawn four frames since it opened (`READER_SCROLL_FRAMES`)
(`a_phone_search_takes_a_wheel_on_a_held_page_for_the_reader_s_place`,
`a_phone_search_takes_a_glide_held_in_its_middle_for_the_reader_s_place`,
`a_phone_search_takes_a_scroll_heard_in_the_third_frame_after_a_hold_for_the_reader_s_place`), which at
any usual rate is long before the 400ms are gone. Nearly every such scroll comes in the first frame after
the hold: on a loaded build box 176 of 180 did and four came in the second. While two frames closed the
window, one CI run lost such a scroll, so it came in the third or later (#s1394). Four is room to spare,
no bound: in 180 other holds the fourth frame never came before 17.9ms after the hold. A case that waits
for the window to close waits for both (`input_grows_old`). That the window closes again is held by two
cases of their own (#s1359): a scroll of nobody's, long after a touch that moved nothing, sets no
place (`a_phone_search_takes_no_scroll_long_after_a_touch_for_the_reader_s_place`). The lift counts
because on the iPhone (iOS 27.2) a finger held still 400ms before it lifted, and WebKit's glide to the
line's end began 33ms after the lift, past the window the last move had opened: the place stayed
at the finger's stop and was written back at each turn, the hit cut upright in 11 of 12 runs
(`a_phone_search_takes_the_glide_after_a_still_finger_lifts_for_the_reader_s_own`). The landing
counts because one stroke reached the page as a touchstart alone, its 65 scrolls with no
touchmove, touchend or touchcancel
(`a_phone_search_takes_a_stroke_whose_touchmoves_never_came_for_the_reader_s_own`). A tap opens the
window too, so each write of the page's to a block at its first look ends the reader's input on it,
as `stepPlace` and `placeAfterWidth` do. No case holds that first-look line, and none can tell it
apart cheaply: a block the first look writes is one the reader has not touched under this query
(a new element holds no earlier touch's target, and a kept one was put back only where the search,
not the reader, left it), and the write lands on the search's own offset, which clears a place, or
on the reader's place, which sets it again as it was. Only a sideways key, which names no block,
pressed within 400ms (or four frames) before a redraw that puts a block drawn anew back at a place
within 1px of the new line's end could reach it: taken for the reader's, that put-back would set the place again
with its end flag on. A put-back past the line's end, clamped there, is read as the browser lowering
it, where a key does not count. `ui_contract.mjs` holds the line. A change of the window's width
ends it, and so does a change of the block's own width, which can come before the window's `resize`.
Any other scroll keeps the block's owner. A block with no place of the reader's stays the
search's, now where the scroll left it, so a query it no longer matches sends it back to its start.
A place the reader set stays as they set it. Those other scrolls are the page's own writes (the
search's, the write that puts a block drawn anew back at the reader's place) and the browser's. A
step's sideways move (`revealSideways`) is written as a place of the reader's (`stepPlace`), since
the reader asked for it: a block drawn anew is put back there, where another hit in sight at its
line's start would otherwise keep it, the current hit out of sight
(`a_phone_search_keeps_where_a_step_moved_a_block_when_its_unit_is_drawn_anew`). It is written as a
place rather than let in as input, because a step held for its records lands when they arrive
(`landHeldJump`), not when the reader acts, and an input window opened then would let the browser's
next scroll of that block pass for the reader's. The place is where the step wanted the block, the
offset that shows its hit, never the line's end that stopped the move: taken for a place at the end,
the turn upright took the block to the longer line's end and cut the hit (#s1083 review). At any
width the block goes to `min(place, end)`, so the hit is whole at both
(`a_phone_search_shows_a_step_stopped_at_the_line_s_end_after_a_turn_that_draws_its_block_anew`,
`…_after_turns_that_keep_its_block`). The step also ends the reader's input on the block, so its own
scroll is not taken for theirs: a step 60ms after the reader's touch scrolled the same kept block,
stopped at the line's end, was taken for their scroll to the end, and the turn upright cut the hit
(`a_phone_search_shows_a_step_stopped_at_the_line_s_end_right_after_the_reader_scrolls_its_block`).
A step's jump draws its unit again and keeps the element only where the markup is unchanged: that
case opens every fold in the group first (the jump opens the grep's, which `open_every_fold` leaves
closed) and keeps the group off the transcript's top.

**An offset past a line's edge is WebKit's rubber band, not a place** (#s1083 walk (e)). On the
iPhone a step stopped at the line's end (it wanted 2210, the end was 2190), the reader swiped toward
the end, and the band took the block to 2272 under the finger and back to 2190 after the lift; the
page read every one of those offsets. Taken for the reader's place, they made a place at the line's
end, and the turn upright put the block drawn anew at the longer line's end, the step's hit out of
the box, where main had kept it whole. So a scroll that reads past the line's end (or below 0) sets
nothing, and nor does the band's return to that edge, the first scroll back within 1px of it
(`sidewaysBand`): the place stays as it was, here the step's. The one offset past an edge that is a
place is the first, when the scroll before it was the reader's own, inside the line and short of the
edge: the reader carried the block to the edge in one frame (a drag on the iPhone read 2175, then
2184 past an end at 2183), and it reads as the edge
(`a_phone_search_takes_a_stroke_carried_past_the_line_s_end_for_a_place_at_the_end`, held sideways,
where the stroke's last offset inside the line, 5 short of the end, cuts the hit upright; red with
every offset past the edge setting nothing). Each scroll records whether it was the reader's
(`sidewaysRead`). After a scroll of the page's or the browser's, the first offset past the edge is
the band: a step that wanted 16px short of the line's end, which the end did not stop, then a swipe
whose first read is past the end, was read as the reader reaching it, a place at the end, the hit out
of the box upright (#s1083 review of r5,
`a_phone_search_keeps_a_step_s_place_short_of_the_line_s_end_through_a_bounce`). Every reach in the
walk's traces still counts, the 2175 one included: replayed offline under this rule, each of the 50
traces holds at each turn the place the rule before it held. A search's first look
of a block forgets both records, so what its scrolls read under an earlier query, the reader's own
inside the line, makes no reach of a swipe under this one
(`a_phone_search_takes_no_scroll_from_before_its_query_for_the_reader_s_stroke`), and a band it went
into then, whose return reached no search, does not make the reader's drag to the end its landing
(`a_phone_search_takes_a_drag_to_the_line_s_end_after_an_earlier_query_s_band_for_a_place_at_the_end`).
A drag to the end that Chrome reports at the end is unchanged.
Known limits, each a frame's race the offsets alone cannot settle: a reader's stroke from where the
page left a block that crosses the edge in its first frame reads as the band, and so does one from
an offset of theirs within 1px of the edge, so the place stays where it was (a stroke that reads
inside the line first counts); and once the band has landed, a second scroll at the edge in the same
chain reads as the reader's scroll to the end, a place at the end. Apart from the band, a finger
that rests more than 400ms after it lands and then pans with no touchmove reaching the page is not
heard as the reader's. A window stays open as long as the page draws no frame, as on a hidden page:
the browser delivers no scroll there either, so what it can take in are the scrolls of the first four
frames once the page is shown again (by reading, #s1343, #s1394).
`a_phone_search_keeps_a_step_s_place_through_a_bounce_past_the_line_s_end` feeds the band's
offsets, since Chrome cannot scroll past a line's end: a getter on the output's own element shadows
its `scrollLeft`, and a `scroll` event is dispatched for each offset. That is faithful because the
listener reads only the offset, the line's width and the box's, and the walk's rows show the band
leaving the line's end and the box's width as they were. It searches `koala`, where the search's own
offset is the line's start: with `quokka` the search left the block at the line's end, so the band's
return there, once the lift let it in as the reader's, matched the search's offset and cleared the
place, and the search brought the block drawn anew to its hit, green with the lift alone.

**After any change of a block's width, each block holding a hit goes where its owner wants it**
(#s1083), whether the engine kept its element or drew it anew. The search's block shows a hit: left
alone if one is in sight, else brought to its current hit or its first. A block the reader moved goes
back to the offset they set. A place they set at the line's end goes to the new line's end, unless
that end would cut the current hit they had in sight there: then the hit wins (`endPlaceLeft`). The
iPhone walk of r6 (`stepshortslow`) showed why. A slow swipe took a block to its line's end held
sideways, 2190, the hit in sight. Upright the line's end was 2328, which left numbat 316px from the
end in a box 260px wide: the block at that end cut the hit, 3 of 3, where main kept the offset 2190
and the hit whole. The same rule had cut koala in the walk's (d) `dend`. So the place goes to the
new line's end unless the block's current hit was whole at the reader's place and is not whole at
the new end. The place was the old line's end, so the hit was whole there when it starts at or
after the place's offset. Then the block goes to the offset nearest the new end that shows the
current hit whole: the hit's start at the box's left edge
(`a_phone_search_keeps_the_hit_whole_for_a_place_at_the_line_s_end_through_a_turn_that_keeps_its_block`,
`…_that_draws_its_block_anew`, red on the rule before with the block at the new end and the hit
cut). It is the current hit that decides, not any hit of the block: a second hit whole at the new
end left the current one cut (#s1083 review of r7,
`a_phone_search_keeps_the_current_hit_whole_for_a_place_at_the_line_s_end_where_another_hit_fits_the_end`).
Only a block that holds no current hit keeps the end where any of its hits is whole there, and is
otherwise decided by the hit nearest the end. A reader who swiped past the hit to read the line's
end, the hit out of sight there, goes to the new end
(`a_phone_search_takes_a_place_at_the_line_s_end_past_its_hit_to_the_new_end`, red where the rule
of r7 pulled the block back to the hit). The place itself stays the reader's at the end, so a
wider box takes it back to its line's end. Where the hit is whole at the new end, nothing changes
(`a_phone_search_keeps_a_place_at_the_line_s_end_through_a_turn_that_keeps_its_block`,
`a_phone_search_takes_a_drag_to_the_line_s_end_past_a_shorter_line_for_a_place_at_the_end`). Each
block the search looks at is watched by a `ResizeObserver` from its first look, and each remembers
the width it was placed at; when the observer reads a different width, `placeAfterWidth` places it
again, after layout and before the frame is painted. A block drawn anew is placed at its first look,
by the same rules. A scroll that arrives while a block's width is not the one it was placed at sets
and moves nothing: it is the browser lowering the offset as the width moves, often to a width from
mid-turn (Chrome 954 where the line's end settles at 1258; Safari 1931, which is 2581 less 650). The
observer's own writes are no input of the reader's either, so a place is never overwritten by the
offset a narrower line allowed. When the window
widens, the browser lowers an offset that no longer fits the line to the line's end, and that is
the browser's. Only a scroll that follows the reader's own input on that block (a key names none)
and lands at the line's end, where their place lay past it, sets a place at the line's end
(`a_phone_search_takes_a_drag_to_the_line_s_end_past_a_shorter_line_for_a_place_at_the_end`). Its
hit stays whole at the longer line's end, so it goes there. Where the longer line's end would cut
a current hit the reader had in sight at the end, the hit wins, as above.
On the iPhone, WebKit scrolled a block twice as the phone turned sideways: to the narrower line's
end, then 8px short of it. That second scroll was taken for the reader's place, and the block drawn
anew when the phone turned back was put there, its hit cut at the box's edge. Chrome makes one of
its own on the turn (measured: one scroll to 954 where the line's end settles at 1258, the element
kept), and
`a_phone_search_keeps_a_block_at_its_line_s_end_through_a_turn_s_settle_scroll` then makes WebKit's
from the page, turns back and grows the unit;
`a_phone_search_takes_no_settle_scroll_for_a_place_the_reader_set` grows it while sideways and then
clears the query. A place the reader set mid-line holds through a turn and its settle scroll, and
the block drawn anew is put back there
(`a_phone_search_keeps_a_place_the_reader_set_through_a_turn_s_settle_scroll`). A turn takes one of
two paths, and walk38 found Safari takes both: the engine keeps the block's element through it, or
draws it anew. A turn redraws every mounted unit and keeps one whose markup is unchanged (#s755),
and `updateStickyHeaders` marks a process group across the transcript's top `data-prod-sticky`,
which a unit drawn afresh lacks: so a unit whose group was stuck at the top as the turn began is
drawn anew, any other kept (in Chrome, measured: the output 120px down, drawn anew; 300px down,
kept). Kept, Chrome lowers the offset to 954 sideways, short of the line's end at 1258, and makes no
scroll at all when the phone turns back; the block's observer then brings the hit back into the box
(1258 sideways, 1408 upright). Before the observer nothing did, and the hit stayed cut. Drawn anew,
the new block is brought to its hit, or put back at a place the reader set.
`a_phone_search_shows_a_hit_at_its_line_s_end_after_a_turn_that_keeps_its_block`,
`…_after_a_turn_that_draws_its_block_anew` and `…_that_keeps_its_block_then_draws_it_anew` hold the
paths, the element's identity asserted and every scroll event and page write recorded. The kept one
was red on v1.665.0, on main and on #s1083's input gate alone, so that path predates #s1073. The
mixed one (kept sideways, the group then brought across the top, drawn anew upright) was red on main
only: main took the 954 for the reader's place and put the new block there. A place the reader set
holds through turns that keep the block, by the same observer:
`a_phone_search_keeps_a_place_short_of_the_line_s_end_through_a_turn_that_keeps_its_block` (set at
1348 upright, at the line's end 1258 sideways, 1348 again upright; the gate alone left it at 954) and
`a_phone_search_keeps_a_place_at_the_line_s_end_through_a_turn_that_keeps_its_block` (set at the
line's end 1258 sideways, at the new end 1408 upright, at 1258 sideways again; the gate alone left it
at 1258 upright, the last characters out of sight). The reader's moves in these cases carry input:
a real wheel in the three path cases and the two of `sideways_settle_of_a_turn`, and elsewhere
`reader_scrolls_output`, a touch or wheel event on the block before the write. A bare write from
the page stands for the browser's scroll, not the reader's. What a block holds is its tag, its text's length and its first
and last 96 characters: two blocks alike in those share one place (two log lines that differ only
in their middle do), and a block whose own text grows (a running output) loses it. A unit mounted
again after it left the window rests on the same mechanism, with no case of its own; Chrome keeps a
unit's element when a phone turns (measured), so the turn on WebKit, where the review saw the place
lost, is the Simulator walk's. A card head's command is always put back once a query no longer
matches it, since the reader cannot scroll it: an offset the search did not leave there is the
browser's, which lowers it when the window widens, and it was read as the reader's, leaving an
ellipsis before blank space. A block that fits its line at the first look, or has no size yet, is
looked for again at the next render, so a narrower width that makes it overflow still brings its
hit into sight once. Only scroll offsets are written: a head's command holding a hit is clipped
rather than ellipsed by the stylesheet (`.renderer-target:has(mark.search-mark)`, since Chrome and
WebKit paint no glyph past an ellipsis however far the box scrolls), because a class written on a
mounted head made its unit differ from the one a redraw draws, the engine replaced it (#s755) and
the reader's sideways place in it was lost. The cases are
`a_phone_search_brings_each_hit_far_along_a_line_into_sight_as_it_marks_it` and its desktop twin
(`browser_follow.rs`): a redraw is a width change, read as a `remeasure` in the viewport history. A
new element is a call appended to the session's last agent process
(`a_phone_search_keeps_a_place_the_reader_set_when_its_unit_is_drawn_anew` and its desktop twin),
and a head widened under the search is
`a_phone_search_puts_a_card_head_back_after_the_window_widened`; an output widened under it, then
drawn anew, is `a_phone_search_takes_no_widening_for_a_place_the_reader_set`. A place the reader set
before a widening holds through a new element and a cleared query
(`a_phone_search_keeps_a_place_the_reader_set_through_a_widening_and_a_new_element`), and so does a
drag after it (`a_phone_search_takes_a_drag_after_a_widening_for_the_reader_s_place`).

**The marks leave the page where it was (#s1244).** On the iPhone, at a session's end, typing a
search moved the whole text 18px down, and it stayed there until the next step to a hit. The search
marks the words of a run's badges as well ("2 failed · 1 decli[ne]d"). As the text was marked the page
was a badge line shorter for a moment, WebKit clamped the offset onto that end, and the page was back
at its height at once: the offset had gone from 6495 to 6477 with the page 7158 tall before and after.
No height differs afterwards, so no observer of the engine's hears of it. v1.704.0 did not move. What
changed since is that a run's heading is laid out by its own width (`run-row`): the likely cause, not
proved. Chrome shows no such layout. `markSearch` reads the offset before the marks, and `keepOffset`
(`virtual-window.js`) puts it back where it moved up, by `place()`, so no further than the page's end
and as the engine's own write. Where nothing moved it writes nothing, and inside a transaction the
placement does it. `app_shell_a_search_that_marks_a_runs_badges_at_the_end_keeps_the_page_there` stands
WebKit's layout in; the node contract holds when nothing is written.
