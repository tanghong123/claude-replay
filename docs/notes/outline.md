# The outline panes

The outline's drawers and the gesture that works them, and each pane's filter. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**The outline drawers' gesture** (#157, amended by #206): a run of wheel events with no pause is
ONE gesture and it owns WHERE IT BEGAN — inside a pane's body it scrolls that pane's list and is
spent at its end (no handover to the drawers), anywhere else it works the chain and keeps it even
if the pointer lands in a pane; stopping ends it. A closing push never collapses a run of cards
at the bottom that is already wholly visible, because nothing under them is asking for room. The
REMAINDER answers the same question (#214): it moves the column only while there is still card
below the fold — never into the 90px of breathing room the column ends with, which is padding and
reveals nothing — and whatever closing a drawer makes empty is given straight back, since that
padding holds the browser's own clamp too high. An offset the drawers did not pay for is what
breaks the gap: the cards are sticky at their slots with a z-index rising downward, so one that
has caught its slot holds still while the next keeps coming, and the owner photographed a pane
resting 37px inside the body of the pane above it. The gaps are rigid at every openness AND at
every offset, which makes a slot's step the card's SHUT height rather than its head's.
**The column holds only the offset the CHAIN sold it** (#260). A push is not a scroll: it is a
budget spent closing drawers from the top, and `nav.scrollTop` moves only with what is left once
they are shut — so the owner's one requirement ("the column needs to fit all the header portion of
the panes + some gap space between them") is the model's own invariant: if the heads fit, the column
never rests scrolled, and a column that never rests scrolled cannot slide a sticky head over the body
above it. `scrollTop` has writers the chain never sees, though — `scrollIntoView`, a focus ring, a
scrollbar drag — and that is where #260 came from: the demo tape framed each pane with
`scrollIntoView` and the column took an offset no drawer had paid for (measured: `scrollTop 66`, a
−58px gap, Tasks inside the Turns body). So `chainOffsetLimit` is the overflow of the SHUT column
(invariant under openness) and `holdColumnToTheChain` gives back anything above it on EVERY scroll,
the column is `overflow-y:hidden` so no reader can write the offset directly, and `.heads-tight`
drops the 90px of breathing room at a window too short for the shut chain — a corner case that stays
one (owner). What does NOT work: making the open panes share the column so it can never overflow —
if the bodies always fit, the chain has nothing to close, a push does nothing and toggling one drawer
resizes the others (#159). Six drawer cases catch that in one run.
`design/outline-drawers.md` has the model.
**Each pane's filter is a row in the outline's drop-down** (#186, moved there by #215): the panes
menu under the word "Outline" carries the choices indented beneath the pane they belong to, on by
default, remembered, and saying how much they hold back. Tasks has one row per STATE — Running,
Pending, Completed, keyed by the pane's own group keys so the menu and the grouping cannot drift
(#218) — running and pending checked, and unchecking the last one puts every state back the way
the session filter does; a state the vocabulary does not cover (`other`) is always shown, since no
box would ever bring it back. Agents keeps a single "Active only" box, because a sub-agent is
running or it is finished — or, since #s929 (Hong's choice on #s919), waiting on its own
background work until its next report (the meta's `waiting`). Active only KEEPS a waiting agent,
since it will report again; only the finished are held back and counted as hidden. Its row reads
waiting by its dot (`agent-state waiting`, a still ring) and by its line ("· waiting", since a touch
screen shows no hover), and the head counts it as its own item between active and done
(`outlineSummary`'s fourth argument, drawn only when some wait). The classic page's Agents menu
gives it a Waiting group between Active and Completed. **A pane its filter emptied offers to undo it from where the reader is
looking** (#s356, Hong: "is there way to show those agents?"): the empty line carries Show them,
which clears the same remembered filter the menu's row does, and on a desktop a hint names that
row. A phone has no such menu, so its Agents list carries a control for whichever end applies, Hide
finished agents or Show N finished agents (#s358, Hong's choice on #s357; `phoneAgentsFilter`), and
its Tasks list one for Top-level only, Hide follow-ups or Show N follow-ups (#s606;
`phoneTasksFilter`); with an agent running the list is not empty, so the empty line alone would
strand the reader. The control is in the sheet's HEAD beside its title (#s616, `renderFilter`,
copied from a row at the top of the list, which the sheet does not draw; a wide phone's column drew
the row until #s703 took the panes out of it), because held sideways the sheet's list is about 97px and the Tasks
sheet's opening scroll to what is still moving took a row at the top out of reach, while a row
pinned there left no task readable. A phone's Tasks pane shows every state (#319), so it needs no
state filter. **A task the session recorded no title for is not listed** in that pane
at all (#217, the owner: "it is pointless to show those tasks"); the pane says how many it is
holding, and the classic page's task PANEL still lists it and still opens the card that explains
the absence (#187/#188), because a board that dropped a task would be lying about what the session
holds. It
used to be a dot on the card's head, where it was both unfindable and unclickable — a head action
is absolutely positioned over a head that outranked it, so it reported a perfect 24×24 rectangle
and answered no click at all; `.outline-card-action` is `z-index:3` now, which is what makes the
Tasks centring control work as well. `harness::show_every_pane_row` drives the menu.

**A glyph in the folded outline's column opens its pane as an overlay** (#s1091, Hong: "when the
outline pane is collapsed to a vertical strip of glyphs, we should allow the turns, tasks, or agents
to show as an overlay when we hover over or click individual glyphs. The overlay stays open so that a
user can select individual items, but automatically folds when mouse leaves the area or finger clicks
outside the overlay area"). It is the top bar's panel (`#phonePaneMenu`, which borrows the pane's own
list), placed beside the strip level with the glyph (`placeOverlay`), with no dim; only in the glyphs'
own column (a desktop layout, `pl-outline-glyphs`), so the bar's panel and the phone's sheets keep
their ways, and any change of arrangement closes it. A mouse opens it by resting on a glyph (140ms,
at once in place of another pane's) and folds it by leaving the glyphs, the overlay and a task card
opened from it (a 280ms grace covers the trip between them; Info and the expand control count as
leaving); a click opens it or keeps it, never closes it. A finger's hover shows nothing (#s545): a tap
opens it, a second tap on the same glyph or a tap outside folds it, and nothing in it is written
under the finger (#s753's hold covers the borrowed list wherever it is). A pick keeps it open, unless
it leaves the session; Enter takes the focus into it, Escape gives it back to the glyph, and a focus
landing outside folds it. The glyph no longer opens the outline: the overlay's head does ("Open in the
outline", where `outlineCanOpen`), and so does the strip's expand control.

A task's card opened from the overlay is part of its area and closes with it, however the overlay
closes (`leaveColumn`): the pointer leaving, a swap to another glyph, Escape, focus leaving, a change
of arrangement, or one press outside. That press folds both at once, unlike the phone's sheet, where
the card's dim takes the first tap (#319, #s510): off the phone there is no dim, so a first tap that
closed only the card landed on the transcript and left the overlay for a second. A finger a pixel or
two off a glyph presses the strip's own box (its padding, or the 2px gap between glyphs), and WebKit
then moves the click onto the nearest glyph, as on #s750's pill: so a press there leaves the decision
to its click, which acts as a tap on the glyph it lands on (the open glyph folds, the other swaps)
or on the overlay's row it lands on (8px from the strip; the overlay stays), and closes the overlay
anywhere else. A finger a little further off, 4 to 5px right of the strip, presses the outline's
column there (`#sessionNavigator`), outside the strip and the overlay, so the press folds the
overlay; WebKit still moves that tap's click onto the glyph beside it, 70 to 80ms later (11 of 11
such taps in the iPad walk of a71df0b9, where the overlay then opened again or swapped). So a
finger's or a pen's press that folds the overlay is kept until its click (`foldPress`), and that
click opens nothing on a glyph (`foldedClick`, `pressColumnGlyph`): the tap was outside. The click is
tied to its press as the pill's and the strip's are, by time and order rather than by pointer id
(WebKit's click is not sure to carry the touch's id, and a case's dispatched click carries none): the
next click within a second, unless another press came first. A click no press came with (Enter or
Space, `detail` 0) is never that tap's, so a key still opens the overlay; a mouse's press is never
kept, since its click stays where it pressed. Escape gives the glyph its focus back with a ring only
for a reader on the keyboard: an overlay a key opened, or one a key (Tab, an arrow) was pressed in.

A task row in the panel off the phone (the column's overlay and the bar's panel alike) has the
outline card's three columns: out of the card it fell back to a four-column grid made for another
list, and its title took the 12px second column ("R.."), as the phone's sheet once did. The bar's
panel cut them on main as well (measured at a5ffbae2, at 1080px and at 520px); the overlay's walk
found it.

Held by twelve cases in `browser_follow.rs` whose names hold `column_glyph`, `column_overlay` or
`open_in_the_outline` (ports 9471–9482).
