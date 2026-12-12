# Search in a session

Where a search step lands, what it counts as seen, and the query's one prefix. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**A search step knows what covers the transcript's foot** (`searchFloor`, #s248, #s257): the phone's
dock, an open compose box (native mode's is resident) and native mode's runtime panel above it, each
while it is drawn, at any width. A match under one is neither counted as already seen nor left there
by a landing, except at the view's end, where nothing can lift it (a phone's keyboard, a tall
panel): there it counts as seen, or the steps bounce between the last two hits and never wrap.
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
The classic page's search step judges "already on screen" against the visible height above a
phone's keyboard (`visualViewport.height` where it is shorter than `innerHeight`, which iOS keeps
at the whole window), so a mounted hit under the keyboard is brought into view rather than left
there (#s1000, `classic_page_a_phone_search_step_moves_a_hit_from_under_the_keyboard`). In the
session's last lines no landing can lift it, since the page is at its end and iOS keeps
`innerHeight` until the reader drags: there the classic page's step puts the keyboard down by
blurring the search field, and mid-page the keyboard stays (#s996, Hong's choice on #s999,
`classic_page_a_phone_search_step_puts_the_keyboard_down_for_a_hit_hidden_at_the_end`).

**The query is
ONE prefix at the start of the box** (#367, `design/in-session-search.md` §9): letters u a t o w
then a colon, `o(…)` naming tools by letter (`o(BR)`) or name (`o(Bash,Read)`); `scope:`, `tool:` and
the letters b, r, e stop working (owner). The letters are a UNION and `o(…)` narrows only the tools
class (`uo(B): x` is your turns or Bash calls), so nothing can contradict — #356's greying, clash
label and filter intersection are gone. Common tools have RESERVED letters (`shared/search.js`
`RESERVED_TOOLS`: B Bash, R Read, W Write, E Update, A Agent, S Skill, Q AskUserQuestion, F WebFetch)
never given to another tool; the rest are per session. The filter popover's tools are checkboxes
nested under its Tools row (the list moved up at load; the Tool types heading hidden). A step brings
the match into view on BOTH axes (#354): outputs do not wrap on a phone, so a hit far along a line
sat past its block's right edge while the vertical landing was exact (the owner's export: every
step inside one 175,539 px agent process, at the right offset) — `landOnCurrentMark` now scrolls
the mark's own horizontally scrolling block (its `scrollLeft`, never the transcript's offset).
