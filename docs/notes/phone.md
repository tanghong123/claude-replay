# On a phone or a touch screen

The phone reader: the drawer and its head, the top bar, the dock and its sheets, the pane held sideways, the breakpoint, safe areas, and what a touch screen changes. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**The DRAWER's head is one row** (#s705, Hong on a phone upright: "machines and theme should go to the
top row (alongside the Agent Monitor text). The filter glyph moves to right above the session list"):
in the drawer (`app-drawer`, but a wide phone's column) the app wears `drawer-one-row`, the brand
shares its row with the native app's Machines glyph (`#machinesHead`, the nav's Machines row hidden)
and the theme, the version giving way before the name, and `placeDrawerHead` moves the list's strip of
controls and its filter's sheet into a row of their own right above the list (`#sideListHead`), the
sheet capped to the room between that row and the list's foot, however little (a 120px floor put its
end past the foot of a 292pt Safari page held sideways); anywhere else they go back into the head
(`the_native_app_s_drawer_holds_machines_and_the_theme_beside_its_brand`).
**The nav's rows quick-return** (#s701, Hong: "too much space taken by write, search, machines, I'd
like to implement fast return for those (also apply to portrait mode)", "Yes, quick return"): in the
drawer and a wide phone's column (`app-drawer`) Write mode, Search and a column's Machines row fold
away (`nav-away`) once the list has scrolled down 24px on end, where it has more to show than their
room, and come back on 8px of scroll up, at the list's top, as the drawer opens and anywhere the list
is no drawer. They fold rather than float, so nothing lies over a row and the list's offset is never
written (an iOS glide would not keep it); the scroll the fold itself causes is not read as the
reader's (`NAV_QUIET_MS`). The filter's sheet folds them too (#s705, walked on an iPhone 17 Pro in
Safari held sideways, where the drawer's sheet ran 30pt past the page's foot): a tap of the funnel
in the one-row drawer with under `SHEET_ROOM` (240px) between the row above the list and the list's
foot folds them at once, with no glide, before the sheet measures its room; closing that sheet
brings them back, as closing one opened with the list at its top does, and while a sheet is open
the list's scroll neither folds nor returns them
(`a_phone_list_folds_its_nav_rows_on_the_way_down_and_brings_them_back_on_the_way_up`).
**On a phone (the view's phone reader since #s431 stage 3: a view under 490px of its own width, or a
touch screen's view of 760px or less or 500px tall or less; #310 then #313, #s32 a phone held
sideways) the app shell is a reader and a native-feeling app**, the owner's rules: upright the transcript keeps a 24px margin either side (#s55; the Reading menu's Wide
transcript gives it the whole width, a 13px gutter), controls may FLOAT, and controls of
little use on a phone are hidden. The session list is a DRAWER over part of the view (a scrim over the
rest closes it on a tap; `mobile-detail` = shut), opened and closed by a handle fixed at the top left —
a sibling of the drawer in `#app`, because the workspace is isolated under the scrim and anything in
the top bar would sit under the drawer. **The top bar is ONE row and never hides** (#s37,
`design/phone-landscape.md`, the owner): handle slot, the title with the current turn as its SUBTITLE
(`#turnSubtitle`; the transcript's sticky strip is hidden on a phone but still updated, which
`harness::sticky_turn` reads), Info, right pane. A view of 560px or less has no room for the status
chip, so Info's card says the session's state at its head (#s1229, `paintInfoState`), as it does where a
wider touch view cuts the chip's words or a tight bar has only its dot, and nowhere else, since the bar says
it (#170). The title and its subtitle are ONE target — two
stacked in a 48px row would each be half a finger — opening the session's menu; turns are chosen in
the Turns pane. The menu's first row is "Go to the top" (#s967, the owner's decision s969): iOS's
status-bar tap never reaches the transcript, an element's scroller and not the document's (viewport.md),
and a tap at the top of the screen, on the title, then the row, is the page's own way there. A
glyph of its own in the bar would have taken the title's room upright. On a touch screen the menu
stops above the dock and scrolls the rest, as Info does: with that row, held sideways, its last row
sat under the dock, where no tap reached it (the Simulator walk). Only on touch: a scroller clips the
menu's `:before`, the bridge a mouse crosses from the title to the menu
(`app_shell_a_mouse_crosses_from_the_title_to_its_menu_in_a_narrow_window`: with the cap on a mouse
too, a mouse resting in the gap found the turn's subtitle there and the menu closed). So with a mouse
the menu is not capped, and in a window shorter than about 300px its last row can sit under the dock
(#s974, measured: the menu ends 256px down, and at 400×280 the dock took the click at the last row's
middle). That was left: the menu's z-index counts only inside the workspace (`isolation:isolate`),
so lifting it over the dock means reordering the view's layers, and Tab still reaches the row. From
the keyboard, Enter on the title focuses the menu's first row, Go to the top, as a menu button's first
item and as the rows are drawn (#s974); Tab moves on to Session ID, and the transcript's own Home goes
to the top without the menu. **The tools float at the foot in
a DOCK** (#s37, the owner's idea, iOS 26's own pattern): Turns, Tasks, Agents and Aa in a glass pill
above the home indicator, search beside it as a circle — the SAME reading and search clusters,
moved between the top bar and the dock across the breakpoint (`placeToolbar`). The pill's glass is
its `::before`: a backdrop-filter on the pill would make it the containing block of Aa's fixed sheet.
While the search is open or holds a query the find pill takes the dock (CSS `:has`, no script)
with a glass ✕ circle beside it that ENDS the search (`#phoneSearchDone`: the query and its marks
go, the keyboard goes down, the toolbar pill returns); the field's own small ✕ only clears it to type
again — one control, one meaning, as an iOS 26 search closes beside its field; it closes the filter
with it. **The filter and the keyboard never share a phone's screen** (#s49, the owner's rule): the
filter opening puts the keyboard down and keeps the box open (`setPopover`, which also reopens a box
closed with its query held); the field taking focus closes the filter; the box closing closes it too;
and a tap outside dismisses the TOP layer only — the filter first, the box on the next tap — so
closing the menu never refolds the pill. The ✕ beside the find pill is the search's own, never a tap
outside (#s651: its press closed the box, the keyboard went down with the dock, and the tap's click
missed it, so one tap left the query;
`a_phone_ends_the_search_on_one_tap_of_its_done_with_the_keyboard_up`). The funnel is lit (`.on`, the selected tint) only while a
filter narrows the search, never because its menu is open (the owner). On iOS a tapped button keeps
focus off it, so the cases click the funnel by script, which leaves focus where it was as iOS does;
Chrome would move focus to the button and hide the bug (`a_phone_s_filter_and_keyboard_never_share_the_screen`). While the field has the keyboard the magnifier gives way and the FUNNEL NEVER DOES (#s41:
iOS focuses the field as the search opens, so hiding the funnel while typing hid it always — the
owner found no filter in either orientation). The dock rides the keyboard through `visualViewport`
(`--phone-kb` = the app's height less the visible one; iOS never lifts a fixed bottom element above
it), counted only while a field that takes a keyboard has focus (#s451: after a keyboard had been up,
the iOS 26.4 Simulator gave a fresh tab with nothing focused a visual viewport 378px short, and the
dock floated; `typesInto`, ridden again as focus moves; `a_phone_with_nothing_focused_takes_no_short_viewport_for_the_keyboard`), and iOS also SCROLLS THE PAGE to bring the focused field above its keyboard (322px upright on
iOS 26), which took the top bar and a wide phone's column head off the screen (#s41): pinning the page
back with `scrollTo` fights iOS and jitters, so the app is moved back over the scroll
(`translateY(visualViewport.pageTop)`) and `--phone-top`/`--phone-bottom` are measured against the
app's box — iOS reports an `innerHeight` that shrinks as it scrolls, and a `visualViewport.offsetTop`
equal to the page offset. Held by `a_phone_find_pill_rides_the_keyboard`, which shadows
`visualViewport.height` and `pageTop`. Held sideways in Safari with its tab bar the keyboard leaves
about 16px of the page (#s287, measured on iOS 26.4: Safari's bars 110pt of 402, the keyboard with
its candidate and accessory bars 276), less than the pill, which sits under Safari's bars; the Home
Screen app keeps 126px, the pill and no line above it. Where no line of the transcript shows between
the column's top and the pill, Return also puts the keyboard down (`noLineAboveFindPill`), so the hit,
the count and the steps show; elsewhere the keyboard stays
(`a_phone_held_sideways_puts_the_keyboard_down_on_return_…`), but for a hit the transcript's end
leaves under the pill (#s1042, below). On the classic page a search step
lands inside the visible band above the keyboard (`visibleBand`, `search.md`), and puts the keyboard
down where no landing can show the hit: at the session's end, where the page cannot scroll any
further (Hong's choice on #s999, #s996;
`classic_page_a_phone_search_step_puts_the_keyboard_down_for_a_hit_hidden_at_the_end`), and where
the band holds no line, as Safari held sideways leaves 16px (#s1001,
`classic_page_a_phone_held_sideways_puts_the_keyboard_down_where_no_hit_fits_above_it`), and as
the Home Screen app, whose 126px the top bar and the lit turn bar leave about 17px of (#s1017,
`classic_page_a_phone_held_sideways_as_a_home_screen_app_puts_the_keyboard_down_under_the_lit_turn_bar`).
The app shell's search step does the same at the transcript's end (#s1042, `keyboardHidesLandedHit`):
the transcript keeps its height under the keyboard, so its last lines lie under the riding find pill
and the keyboard, and a step there counted its hit as seen and moved nothing. walk31 upright in
Safari, 376px of 714 left: the hit at 411..432 under the pill and the address chip, the keyboard
still up. Where, under a software keyboard the ride counted (`keyboard-up`), the hit's mark sits
below the pill at the end, the step blurs the field, and the dock goes back to its rest below the hit
(`app_shell_a_phone_search_step_at_the_end_upright_shows_its_hit` and its sideways twin; a held
search jump's landing asks the same). The view's phone family also holds a narrow desktop window or
an iPad's split view, where nothing may cover the page's foot: there the field keeps the focus under
native mode's runtime panel
(`native_narrow_search_step_at_the_end_keeps_the_field_focused_with_no_software_keyboard`). An
iPad's shortcut bar for a hardware keyboard does shrink the visual viewport, so `keyboard-up` can
come on in a split view, and the blur is right there, since the hit is hidden. Where a browser
resizes the layout itself under the keyboard (older WebViews) there is no shortfall, so
`keyboard-up` never comes on and the step falls back to #s257's wrap.
An Enter that commits an input method's
composition does not search.
The transcript's foot is padded by the dock's static height
(`--phone-dock-h`, never a measured value a keyboard would move under a glide), and the search's
landing treats the dock as an obstacle.

**The jump-to over the keyboard** (#s1427, `fitJumpTo` in `app-mount.js`): the ⌘K dialog is laid out in
what the keyboard leaves of the page, as the visual viewport reports it while its field has the focus.
Measured on the iPhone 17 Pro Simulator in Safari, iOS 27.2, with the field focused: upright 415px of 714
(388 with the keyboard's suggestions); held sideways 48px of 292 with Safari's tab bar, under which its
⌃ ⌄ ✓ bar floats (68 where that bar was not shown, 16 with a Chinese keyboard's candidates), and 158 of 402
once Safari's bars had gone. Sideways iOS also moved the visual viewport 41px down the page to bring
the field up, and the dialog's top went off the page: the ride moves `#app` alone, and the dialog's layer
stands beside it, so it is moved back by `visualViewport.offsetTop` (not `pageTop`: on a page that really
is scrolled the fixed layer is where it should be). Upright the dialog stands where it did and its list
ends above the keyboard, so its last row can be reached. Under 200px it goes to the top edge with a field
and rows of 44px; under 100px its rows stand beside its field, one row in sight,
and the field, a row and the words for no match are 4px shorter than the room where that is under 48px (Safari left 44
on 2026-12-31, and a quoted line of 44.4px lost its letters' tails). Under 44px, as in the
16px, no row fits: the rows show once the keyboard is down.
A key of an input method's composition is left to it. A press on a row leaves the focus in the field, or
the rows would move from under it before its release. No keyboard, a pinch or a field without the focus:
nothing is written, and the dialog is as its rules draw it (`tests/jump_keyboard.rs`; the classic page has
no such dialog). A conversation's row (#s1437) quotes two lines at most, and one under 200px; under 100px
the groups' heads and notes go, so the one row in sight is a row.

**Putting that keyboard away** (#s1483, agent-monitor-app#s487: "there is no way to hide the keyboard when
search is done"). The iPhone app takes away iOS's bar over the keyboard, and with it the only key that hides
one, so the page does it, in two ways:
- A finger that drags the results 10px ends the typing. It is read from the finger and not from the list's
  scroll, which the page moves as well. Two things iOS does then, both measured on the iPhone 17 Pro Simulator:
  its own scroll stops as the field loses the focus (1 to 4px of a 90 to 180px drag), so the page moves the list
  with the finger to the end of that drag; and a short drag's release is a tap to it about as often as not, one
  `touchend` can't prevent. Held sideways the box has changed its shape under the finger by then, and that tap
  landed in the field's row. So a press in the box within 400ms of a drag does nothing, unless a touch of its own
  began it (`tests/jump_again.rs`; a row tapped in that time, `tests/jump_keyboard.rs`).
- The keyboard's own key reads Search (`enterkeyhint`), ends the typing and opens no row: the first row is
  one the reader never chose. Once an arrow is pressed the keys are a real keyboard's, and Return opens the
  row it stands on.

The box then takes the screen's height. Where the pointer is coarse, Cancel stands in ESC's place and closes
it, an ✕ in the field empties it to type again, and no row is lit until an arrow is pressed: a list under a
finger has no chosen row. With a mouse only the chosen row is lit, never the one the pointer rests on as well;
iOS leaves `:hover` on the row last tapped, so two rows had stood lit (`tests/jump_again.rs`).

**The transcript moves up and down only** (#s1186, Hong, on his iPhone: "The whole transcript can be
dragged sideways", about a third of the screen blank). It was `overflow:auto` on both axes, so one
thing wider than the column let any drag that leaned sideways take the whole column with it. There it
was a file a compaction had carried over (`.pointer-run-file`): a path is one word with nowhere to
break, and an item of a wrapping row is never narrower than its longest word (663px in a 440px
window). So a name there breaks anywhere; `.transcript` is `overflow-x:hidden`, at every width; and
since the focus, a search of the browser's own or a script can still slide such a box,
`Viewport.keepUpright` puts it back to 0 and notes it in the viewport history. What is meant to pan
(a code block, a table) has a box of its own that does. A tool's long name (an MCP one can be 76
characters, 222px past the edge) takes lines in its head: past 24 characters its column may give way
(`data-title="long"`), and a shorter name's never does, so it is not broken in a full head. The one exception is a name of
18 to 24 characters (`data-title="mid"`): beside a failure's word (#s1236) it gives way on a phone upright,
and beside the open pane on one held sideways, so that the word stays whole; and with its target shown in full, at
every width (below). A long name's target, shown in full, takes a row of
its own under the name, at every width (#s1191): beside the name it had 0px on a phone and 5px in a
1400px window, one letter per line. So does that of a name of 18 to 24 characters, whether the call failed (#s1242) or not
(#s1246), and a background command's description (#s1228): "Background
command" and its pill left it 71px on a phone held sideways. Under a name of up to 17 characters
(`data-title="tiny"`, `"short"` from 8, `"near"` from 13, written only while the target is in full) it has that row only where the
call's own row is too narrow for the name, the state and 110px of target (#s1264): a container query with one width for
a failure's word with chips, one for any other state, and narrower ones for a view of 620px or less, which draws no
state but "blocked" and "declined". Beside the open pane a name of 17 characters left it none, and "Bash" 70px or less.
Badges (outside the sandbox, a hidden failure's words, a change's counts) go under the target there, from the name's own
start, so a call with one follows the same widths (#s1268): left out of them, a failed Bash outside the sandbox had a target of
0px in a row of 240 to 260px, 3,348px tall.
`app_shell_a_name_of_up_to_17_characters_keeps_its_full_target_readable` holds both at every width. A name past 24
characters has its badges there too in a row of 420px or less, and keeps 110px or one line (#s1270): the sandbox's badge
stood in the state's column and widened it, so beside a change's counts 27 characters had 41px on a phone upright. Without a
badge it keeps as much there (#s1273): a failure's state in full left 27 characters 20px or none in a row of 240px. The state
is then cut in what the name leaves, down to a failure's word; a wider row is as it was.
Beside a name of 18 to 24 characters with a badge, a state with no such word keeps 40px.
`app_shell_a_name_of_18_to_40_characters_keeps_its_name_and_full_target_readable` holds it. A send of several files
has its full target on a row of its own under the name too, at every width, with Open all on the row after it (#s1252): between the name, the button and the state it was a strip one letter wide
beside the open pane. Folded there, such a row gives way in turn as one with a badge does (`app-shell.md`): the
target, then the state down to a failure's word, never the button, which goes under them with the target in a
row of 310px or less.
`app_shell_a_send_of_several_files_gives_its_full_target_a_row` holds it. Beside the open pane there the session has half the
screen, and the row's state is what gives way: it is cut inside its own column, never drawn over the name (#s1235).
A failure keeps its word there, and the chips around it are dropped whole: "1 lines · blocked · 1s" reads "blocked".
`app_shell_a_folded_rows_pill_covers_none_of_its_title` holds it. Something too wide is now cut at the right
edge instead of reachable by a drag, so give anything new that can hold a long word
`overflow-wrap:anywhere` or a box that pans. An export whose `scrollWidth` is past its `clientWidth`
names a session that holds one. `app_shell_a_phone_s_transcript_never_moves_sideways` holds it.

Held sideways in shared-Codex mode, the card that asks to run a command has the command on top, then its title and both
decisions on one row (#s1271). The card's box is `32dvh`, 93px under Safari's bars: one line of the command and one row
of 44px fill it, and the title in a row of its own under the decisions was cut by its foot.
A card that asks for permissions is laid out the same way, its permissions run together on the command's lines (#s1298).
They are said in words (#s1301, `permissionWords`): the network, then each path that may be read and written (Codex's
sandbox lets a command do both where it may write), then read, and first of all, as it was sent, whatever there are no
words for, down to a field inside one entry, and a place that is no folder of the project or that Codex doesn't know. A
path a reader could take for another one (two spaces, a line break, a blank letter, a mark that turns the text round)
stands in quotes with that written out (`pathSaid`), as such a mark does in what stands as it was sent. Letters written
from right to left stand in a box of their own (`inOrder`), so a number or a slash beside them keeps its place. The
request as it was sent stands last, under the decisions.
A card for a command or for files has the same words for what comes with it (#s1310, `approvalWords`), then the
command, then the folder it runs in when that is not the session's, in one box, so one arrow says that any of it goes on.
A plain one looks as it did, but for marks and such letters, which a command has as a path does; a reason is prose, and
keeps all but the marks. The command's place is drawn as a command whatever the reason says: the same words in both once
turned that off. A request for another environment than `local` (Codex's own name for the computer it runs on) says which,
first, and then its folder too (`inEnvironment`), and only Codex's own places are named otherwise there (`placesIn`,
#s1316): a command keeps its words whatever they are. Codex does list the environments a loaded session has chosen (its
thread's `environments`, each an id and a folder, 0.180.0; the gateway asks for such fields), but not which of them is this
computer, so the name `local` decides. Input to a command that runs has a heading no longer than a command's, or it takes four lines at 693x320 with the pane open and no decision is whole. The
card that comes first starts at its top: it kept the scroll of the one answered before it. A card is drawn again when the
session's folder changes.
A box of a card whose text goes on past its foot has a small arrow at its right end (`markMore`, `data-more`), at any size.
Codex offers a command `accept` and `cancel`, never `decline` (0.180.0): `cancel` ends the turn too, so its button reads
"Deny and stop" (#s1314). Until then such a card had no way to say no, and the test server's own list hid it.
Held upright, that box gives up height, so both decisions stand in the card's window with a reason of one line (#s1308): at
120px it had put them below the foot on every phone under about 780px of page. What the rest of
the card takes is `--card-rest`: a command or a change to files without a reason keeps the line a reason would have
(#s1318), so a plain command of six lines stands whole beside both decisions at 402x714. A request for permissions without
one says its folder in that place, which Codex always sends (0.180.0), and gives up as much as with a reason. The rule is
every window's from 501 to about 840px high, a desktop's and a tablet's too. Two lines stay whatever the screen, so a
request for the network and a folder shows both: under about 620px of page (an iPhone SE) the decisions' lower edge is cut,
their words are not. The 158px leave some 10 over for the words of the decisions under a reason of two lines; a longer one
still pushes them down.
Beside the open pane the card's panel keeps to the session's half, as the dock and the composer do: at the whole width its
right half was under the pane. There the title and the decisions' labels take a second or third line, inside the row.
`phone_approval_controls` and `cards_held_sideways` (`native_mode.rs`) hold the command or the permissions, the title and the
decisions in sight with nothing scrolled, the pane shut and open.

Upright, a head shows no word for a call that failed (#s628): its red name says it, a helper agent's too (#s1419). The
design demo's red is for a tool call alone, so an agent that never started looked as if it had run.
`app_shell_a_failed_agent_has_a_failed_calls_red_name` compares the two, upright and in a wide window.

Folded, a failed call beside the open pane shows the start of its target too (#s1272): its state took its whole width
first, so a name of 17 characters with "2 lines · failed" left the target 4px on an iPhone 17 Pro. The state now gives
way down to its word until the target has 64px, about eight letters. Where a row can't hold that (an iPhone SE's, or a nested
one), the target has what the name and the word leave, then nothing. A name of 18 characters or more keeps its chips in
the target's place (#s1236), and a row with a badge its own order (#s1239). It is written as growth from the word
(`flex:1000000 1 min-content` with `max-width:fit-content`), since a shrinking state could be held at its word only by
leaving the row; Safari reads `max-content` there as the word's own width, which headless WebKit showed and Chrome didn't.
`app_shell_a_folded_failed_call_shows_the_start_of_its_target` compares every row with how the grid alone draws it.

A run's heading with an arrows button keeps its badges clear of the arrows (#s1244). In a row of 380px or less a long
badge beside others stacks with them, their box no wider than the widest (#s827), and the target has the rest. With a
count of failed calls ahead of them the badges that don't fit on the title's line go under it instead, from the title's
edge on, and the target has what is left of that line, three characters at least (#s1341), at every width, on a desktop
too (#s1342, #s1346), and so do two badges with no count ahead of them ("+N −N" is one). A count with no badge after it goes under the title's line in the same way: three kinds of
failure in a row of 332px had left the target undrawn and then broken over two lines. A flex box that wraps stays as
wide as its items in one line would be, so stacked in a box of their own they kept 60px free beside "1 failed" over
"outside the sandbox" while the target had none. A row that holds the name's start and all of them on one line keeps it.
A row is taller than with its badges stacked only where the target had no more than its three characters there, most
often none, and by one line at most. +N and −N go down together: a flex line can't be told so, so +N asks for −N's room
in a margin that −N takes back, and `--del` on the badges says how many letters that is. The count's 44px for a finger
reach over the lines above and below it, so what is drawn there lies over them (`z-index`), or a tap on the name went to
the first failed call. With the name in full its letters do (the `bdi`, not its box), so the room past a last line stays
the count's (#s1357). That settles it in Chrome and for a mouse. Safari on an iPhone gives a tap to a control near the
finger, whatever is drawn under it: 7 of 9 taps on a +12 below a long count went to the count. So the click asks what the
finger was pressed on (`fingerOn`, from `pointerdown`, which Safari doesn't move), and where that is another part of the
same head the tap is the head's (#s1344). From 381px on the grid had given the badges' box half of what the row grew by, stacked them in it
and left the rest empty: 116px beside a cut target at 540px. The target's least width there is that half
(`--name-least`, #s1346): with three characters alone, one line of badges took up to 167px from it, and half of the whole
row broke badges that stood on one line. So the badges go to a second line just where the grid stacked them, and the
target is never shorter than it was, but for up to 10px beside a title of narrow letters (13px in Linux's fonts). Two
kinds of badge with no count of failed calls had only their widest one's room in a row of 286 to 380px (#s827), in every
state of the page (at 285px and less the target got nothing), so in a row of 380px or less the target's least width is all
of the rest: with three characters alone, "+2 −2" beside
"outside the sandbox" or "reported failed tests" stood on one line and cost the target up to 53px in a row of 344 to 380px,
which an upright phone of some 414px or more has. It is so in two wider rows as well: in the phone reader (`pl-phone`) with
"reported failed tests" among the badges (`--name-share`), and, for a change's counts and "outside the sandbox", on a phone
held sideways beside the open pane, where #s1239's flex row gave the target that rest at every width. How wide the title and the widest
badge are, CSS can't ask, so the head says how many letters they have (`headLetters`: `--title`, `--badge`). Beside a
name past 24 characters the title now has one line where the grid folded it in up to three: the row is lower, and the
target up to 80px shorter. In a row laid out this way a call's own note of how long it waited takes only what the target leaves, and a title too long for
the row breaks beside its arrow. The count breaks between its words only where a line of its own can't hold it; any
other badge breaks only in a row of 285px or less. It is a container query on the row, since the row, not the screen, is
what is narrow: a 390px phone has a heading of 320px, and one held sideways has as little beside the open pane. There
one badge with no count of failed calls ahead of it keeps #s1239's layout, which ends it in an ellipsis; a count, and any
two badges, follow the rules above. A Thinking run's state is a word that is never drawn, so in such a
row it holds no room. The target beside its badges is drawn from three characters' width on, or not at all (#s1332):
with less its line is pushed below its box. The box has to clip the text itself, as a click on the row asks it whether
the text is cut.

The head of an Agent process does the same for its count of failed calls (#s1267): in words ("2 failed · 1 declined"),
or as a ✕ and the number where the head is too narrow for them. A view of 620px or less always has the short form. In a
wider one the head's own width chooses (the container `process-head`), by how many kinds of failure the words name
(`data-kinds`), so beside the open pane on a small phone held sideways it is as on one held upright: the ✕ and the number, with
the count of events hidden. Where the head is wider than 337px, as on a larger phone held sideways, one kind of failure
still has room in words. Neither form is ever cut: a long count of events gives way to the words, in an ellipsis, and
a head of 250px or less says "Turn 04" without "Agent process". The name of what the section holds has what is left.
It and the count of events are each drawn from two letters and an ellipsis on, or not at all (#s1332): with less room the
words wrap below their one line, which is clipped. A new word for a failure (`tool-head.js`) means
measuring those widths again. `app_shell_a_section_heads_count_of_failed_calls_is_whole_at_every_width` holds it.

**A table keeps its words whole and scrolls in its own box** (#s1205), at every width. A cell broke its
words anywhere, so a phone drew 24 columns as columns of single letters before it let the table scroll.
Two kinds of cell still break inside a word, and have a floor (`data-cell`, `cellKind` in `components.js`):
`long`, with a word past 24 characters (a path), 16 characters wide; and `cjk`, with four or more Chinese,
Japanese or Korean characters, four of them wide. A cell with both is `long`: marked `cjk`, a path beside
Chinese widened its table by its whole length. `long`'s floor is written to win over the narrower one of a
final answer's first column. A final answer's `text-wrap:pretty` stops at the table: with it Safari's engine
stood Chinese one character to a line in a cell with room for four, which Chrome never showed.
`app_shell_a_table_s_words_stay_whole` holds all of it but that drawing, for which it reads the cells' style:
look at a Chinese table in a final answer on the Simulator, or in headless WebKit.

**A prompt's file cards are as wide as their words need** (#s1403), the name or the small line under it, at
every width: one that doesn't fit beside the last goes under it, a row's cards share what it has left up to 316px, half the widest prompt,
and on a phone, upright or sideways, each fills its row. Two equal tracks gave a card half of the prompt
however narrow that was: beside the open pane "talk.md" was cut, and a lone "map.md" read "m…" with
nothing next to it. The buttons of the pane's refusal pages ("This file is gone") wrap for the same
reason. `what_a_person_attached_in_the_qoder_app_opens_wherever_it_lives` holds both.

**Held sideways the right pane is a second COLUMN** (#s49, the owner): with a wide phone's list shown
it covers the session's area beside the list (the session keeps its width beneath, so nothing
remeasures; the dock goes under it; the handle by the title stays above it, the pane's head making
room), with the list hidden or on a narrower phone the session and the pane sit side by side (the
session at half the width, remeasured once through `paneLayoutChanged`; the dock, its sheets, Info
and the reply box keep to that half), and ⤢ (`.preview-expand`, sideways only)
takes the whole screen and back without disturbing the session beneath
(`a_phone_held_sideways_opens_the_pane_as_a_second_column`). Upright the pane is the whole screen.
**On a phone the pane's head is ‹, the tab strip, ›, More and close** (#s663, Hong's choice on #s670,
held sideways; #s735, upright too, Hong's choice on #s736: "Fold them into More upright too, as
sideways"): the file's actions (reveal or download, print, Review) and, held sideways, ⤢ fold into one
More menu (`.preview-more-wrap`, `Preview.setMore`: its rows are the head's own controls offered as it
opens, each pressing its control; upright the pane is the whole screen, so no ⤢), so the strip keeps
their room and the current tab may take all of it but the 8px either side `fitTabs` scrolls it in by;
each of six open files' names is whole on an iPhone 17 Pro held sideways
(`a_phone_held_sideways_keeps_each_open_file_s_name_whole_in_its_pane_head`), and of three upright at
390, where Review with others, the file's control and close had left the strip 125px
(`a_phone_upright_keeps_each_markdown_title_whole_in_its_pane_head`). A case on a phone reaches those
controls through More, never by waiting for them in the head. They fold exactly where the view is the
phone reader (`pl-phone`); any view it does not take (a mouse's view of 490px or more, a touch screen's
over 760px wide and over 500px tall: an iPad, a desktop window, a host's pane) keeps them in the head.
An open More closes as the phone turns, since its rows are the hold's. Held sideways the head draws no
close where the pane sits beside the session, whose top bar holds the pane's toggle (#s891, Hong on
#A1955: "Drop the × on iPhone sideways too?", "yes"), as #s888 has it on a desktop; it keeps the close
over the session beside a wide phone's list and at the whole screen, where the toggle is under the
pane (`a_phone_held_sideways_opens_the_pane_as_a_second_column`).
**The shell's phone rules for its own top bar are scoped to `.workspace>.topbar`** (#s49): mdrev's
toolbar in the pane is a `header.topbar` too, and `#app .topbar` outranked mdrev's own rules there
(no wrap, the row spread, the shell's padding) — the owner saw the toolbar wrap beside a cut title,
fixed by a later re-measure, upright and sideways (`a_phone_pane_leaves_mdrevs_toolbar_its_own_layout`).
A rule for the shell's chrome that names a generic class (`.topbar`, `.iconbtn`) inside `#app` must
not reach into the guest. `.app` is one (#s1358): mdrev's root is a `.app`, and the window's dark ground
put a grey-green gradient under every document in the pane until the derivation wrote the app's `.app` as
`.app:where(#app)` (`session-view-css.mjs`); `no_rule_of_the_page_reaches_the_document_in_the_pane` empties
every rule of the page's that matches an element of the guest and reads what it changed. **The breakpoint is ONE query**
(#s32, `PHONE_QUERY` in `shared/capabilities.js`: `(max-width:760px), (pointer:coarse) and
(max-height:500px)`, mdrev's own phone test), written in the demo's and production's CSS and read by every
JS check, so a landscape phone is a phone. Its complement is just as strict (#s33): every `min-width` rule means "not a phone", so each of
its queries also carries `(min-height:501px)` or `(pointer:fine)` — a bare `min-width:761px` put a
932–956px landscape phone's drawer back into the flow and pushed the session view off the screen
(`every_media_query_agrees_on_what_a_phone_is` in `ui.rs` reads both stylesheets) — unless it is a
rule FOR a phone held sideways, which is then `WIDE_PHONE_QUERY` exactly (#s37); and the desktop's
collapsed rail (`sidebar-off`) never goes on a phone (`applySidebar`), where its rules emptied the
drawer. **The phone redesign of `design/phone-landscape.md`** (#s37, the owner approved it with
mockups in `design/phone-landscape-mockups.html`) lands in stages. So far: every control and line
keeps inside `env(safe-area-inset-*)` (the island and the rounded corners sideways, the status bar
over the drawer's head upright; `harness::safe_area` emulates them through Chrome's
`setSafeAreaInsetsOverride`, `a_phone_keeps_its_controls_and_lines_inside_the_safe_area`); held
sideways the transcript is a centred reading column (500px, about 75 characters of prose); and a
WIDE phone held sideways (`WIDE_PHONE_QUERY`, ≥900px: the Plus and Max iPhones) shows the session
list as a 280px COLUMN beside the session, its head ONE row of glyphs and no brand (the owner), never
shrunk by a long pane under it (`flex:none`; #s41, it was cut to 11px): the sidebar's own glyphs,
the theme, Collapse all, Expand all and the session filter, each a finger's 44 points. **The column
holds the sessions alone; Turns, Tasks and Agents are in the dock's pill at the bottom right with
Aa, as upright** (#s703, Hong: "I feel it is a mistake to put the glyphs for the outline panes to the
left. Instead, I'd put them to the right bottom, similar to the portrait mode"), each opening its
sheet there as a popover, whether the column is shown or hidden; the column's switcher and the
filter sheet's fold rows (#s664, which made room for its eight glyphs) are gone with them
(`a_wide_phone_held_sideways_opens_its_panes_from_the_dock_at_the_bottom_right`). While the right
pane covers the session beside the column, the dock goes under it with the session, the panes
included. The handle sits at the session's top left, by
the title (as iPad apps keep their sidebar button, and wearing its sidebar glyph there; ☰ is the
drawer's), and hides and shows the column under its own key
(`am-phone-column`; never the rail's, never `mobile-detail`); hidden, the session stays at its
reading width, and the Reading menu's Wide transcript (offered upright too since #s55) widens it. Where the pane cannot be a column beside the session at `M` each (`pl-pane-over`, #s431 stage 3) an
open preview covers the whole session area beside the sidebar (it was a 72vw overlay over a sliver
nobody could read); `a_phone_held_sideways_gets_the_phone_layout_in_one_row`
and `a_narrow_window_s_preview_covers_the_session_rather_than_leaving_a_sliver` hold both. The dock
never wraps (#352, `a_phone_dock_keeps_one_row_with_a_query_and_a_chip`): the CLOSED box with a query
is its count, steps and ✕ — its chips (a scope chip is its letters alone, a tool chip wears a wrench;
the word visually hidden, #353) wait in the open box. There the chips and the field are ONE strip
(`.search-field`, wrapped at load) that scrolls as a whole, the field as wide as its text, so the end
being typed stays in view (an EMPTY field fills the strip from its start and shows the whole hint, or
the first of "Search this session" and "Search" that fits, refitted by the strip's resize observer as
the magnifier gives way while the field holds the focus, #s516: the hint cut its first letters on a 17 Pro
upright); the count hangs as a tag ABOVE the find pill at its left; and the step
arrows are SVG, centred. A tool chip is its wrench and the tools' own single-character
selectors (`o(B)` reads "B", #355), and beside chips the field shows no placeholder.

The outline column does not
exist there: each pane opens from its icon as a SHEET rising from the pill that holds the outline's OWN
live list (moved in while open, back after), so one renderer and one click handler (`navigatorClick`)
serve both; while one is open the session DIMS behind it (#s55, `.pane-scrim` under the dock, so the
dock's icons still switch panes; a tap on the dim closes the sheet and is swallowed, never reaching a
link beneath — the dim keeps catching until that tap's click, counted from the LIFT, since on Linux the
harness supplies the click half a second late and a slow phone may too). A pane's glyph tapped again
closes its sheet and another's swaps it, and so does Aa's for its menu; a press on the pill itself,
beside a glyph, leaves that to its click, since WebKit moves such a tap's click onto the nearest glyph, and closing at the press made
that click open the sheet again (#s750, `a_phone_closes_its_pane_sheet_on_a_second_tap_beside_its_glyph`).
Info hangs at `--phone-top` (the bar's measured bottom) and ends above the dock; the
dock's sheets (panes, Aa, the filter, the suggestions) rise from `--phone-bottom` (the dock's measured
top) and stop 72px short of the bar upright, the band `phone_tap_outside` taps to dismiss them. Held
sideways each is a POPOVER at its control's side (#s41), never a band across the screen — a band ran
under a wide phone's column and hid every label ("Aa menu in landscape shows a black page"): the
toolbar pill's (Aa, the panes) at the pill's end (left on a narrow phone, right on a wide one), the
find pill's at its right by the funnel, Info under Info; there the height is what is short (330px in
Safari with its tab bar), so they may rise over the top bar
(`a_wide_phone_held_sideways_keeps_its_sheets_beside_the_column_and_its_head_whole`). The jump to the
latest sits between the dock's pill and its search circle (#s751, Hong: "somewhere between the
outline glyphs pill and the search pill"; #332 had it at the session's centre, which upright is under
the pill): centred in the room between them, ON the dock's row where that room holds it with 6px
either side (12 from the last glyph, with the pill's padding), and just above the dock on the same
line where it does not (write mode's ✎ narrows it on a smaller phone, and the "N new messages"
pill is wider), as `placeDockJump` measures it in every hold, beside a pane too; a wide
phone's search keeps it 52px of room beside the pill (`a_phone_jumps_to_the_latest_from_between_the_pill_and_the_search`).
It is gone while the find pill holds the dock (#s41), and Codex native mode keeps its own place. Whether it shows is asked again on every scroll and
after a fold (#s700: painted only when the follow pin flipped or records came, a fold opened at the
end drew it hidden with nothing below yet, and no scroll up brought it back). Inputs are 16px (iOS zooms into anything
smaller), targets 44px — a reading row's whole width flips its switch, a facet suggestion is a 44px
row, a delivered file a 36px chip (at 14px WebKit's tap adjustment gave its tap to the row's head,
which folded the row), and the jump is offered only where something is below. **On a touch screen hover reveals nothing** (#s41): WebKit spends a tap on a hover that SHOWS
content — a session row's action fading in from nothing — and sends no click, so choosing a session
from an iPhone's drawer took two taps (the first tap's `touchend` came and its click never did); the
action stays hidden there (`@media(hover:none)`) and takes no tap (#s644: at opacity 0 it still caught a
finger at the row's end and hid the session; a hidden row's restore action stays drawn and tappable; at the list's foot, where Restore is all a row does, it takes 44px round its 22px box, #s1414), and since iOS leaves `:hover` on whatever was tapped
last, a glyph button takes its tint from `aria-expanded` rather than hover, and every control a phone
keeps on screen after a tap whose resting background is clear (the search box's steps, clear and chip
✕, the funnel, fold heads and toggles, Aa's steps, the preview's tabs, outline and sidebar rows, the
session title) has its hover tint cleared on a touch screen (the owner saw ↓ keep a grey shade); a
record's # (a turn's and a call's, drawn at rest on an iPad) keeps its resting look under that hover,
the copied mark and a keyboard's focus ring keeping theirs (#s791,
`a_touch_screen_s_tapped_record_link_goes_back_to_its_resting_look`). On the classic page a row of
the Agents menu showed its ⧉ (open in a new tab) on the row's hover, so a tap on the row was spent;
on a touch screen the ⧉ is drawn at rest, as the inline one is, and keeps that look under a hover
(#s964, `a_touch_screen_s_tap_on_a_classic_agents_menu_row_shows_nothing_and_opens_the_agent`, which
reads what a forced `:hover` reveals with the harness's `hover_reveals`). Chrome's touch emulation
models neither, so these are walked on the iOS Simulator. Choosing a session shuts the drawer at once and a veil (`sessionLoading`, every
width) dims the session area with how much of the records has arrived. The rules are `production.css`
under `#313`; the cases are `a_phone*` in `browser_follow.rs` and the preview pinch in `files.rs`,
driven by `harness::phone` (emulated BEFORE the first load, since the page stores its outline
default), `harness::pinch` and `harness::chrome_with`. `harness::finger_tap` delivers what a phone
does for a tap — touch, then the compatibility mouse events and a click — on Linux too, where
Chrome's synthesized tap stops at `touchend` (#366: two cases were red on every CI run for it).

**The classic page on a phone** (`export.js`, `agent-replay --html`; #s957, walked on an iPhone 17 Pro
upright): its phone layout is this side list, its top bar, its jump to the bottom and its tool heads
(below), and nothing else. Under
`PHONE_QUERY` its 240px side list is no column (upright it left the transcript 114px, three
characters of a diff a line): the transcript
takes the width, and the list opens from the top bar's ☰ (`#btn-turns`, first in the second row) as
a layer over the transcript, dimmed around by its own shadow. The layer never changes the
transcript's width, so opening and shutting it re-measures nothing and moves no reader; shut, it is
not drawn. A turn chosen in it shuts it on the way to the turn; a tap beside it shuts it and does
nothing else, and so do ☰ and Escape. Open or shut is not stored. The query takes a phone held
sideways too, where the column had read fine. The `viewRoot`/`page` rule is the app shell's modules',
not this page's. Held by `a_phone_upright_gives_the_classic_page_s_transcript_the_width_and_its_turns_a_layer`
(sixty turns, upright and sideways).

The layer lies from the bar's foot to the screen's and scrolls as a whole; its rule carries
`align-self: auto` (#s957). The base `#sidebar` is a flex column with `align-self: flex-start`, and
a fixed box keeps its self-alignment: with `flex-start` the layer was sized to its rows and, taller
than the room between its insets, moved up to the screen's top. Measured in Safari on the iPhone 17
Pro: the layer at 0 and 1425px tall upright, over the bar, so ☰ took no tap and the list never
scrolled; a plain fixed box with the same insets sat right, and the sidebar moved out of its flex
parent sat wrong. Chrome does the same once the rows outnumber the room (2364px for sixty turns). With
`auto` (`normal` for a fixed box) it is 78 to 714, 636px, and a finger drag scrolls the list, not the
page. On a touch screen a prompt's `{}` is drawn without a hover: shown only under a hovering
pointer, it made WebKit spend a tap on a prompt beside the open list on the hover, with no click, so
the list stayed open.

**The classic page's tool heads on a phone** (#s1108): a head keeps its command at least 72px.
Upright at 390px a Bash call outside the sandbox drew its command 0px wide, with a wait note or
without: inside a run its head is about 300px, and the name, the line count, the time and "outside
the sandbox" (134px) took all of it and ran past its end; "reported a failure" (128px) did the
same. The app shell kept 70.6px there, since it hides the state pill on a phone. Under `PHONE_QUERY`
a head with a `.tool-target` or `.tool-path` wraps: the command's flex basis is 72px and its grow
factor dwarfs every other, up to `max-width: max-content`, so the chips that do not fit beside the
floor take a line of their own under it and the command takes the rest of its row (124px in
headless Chrome's 484px layout). A head whose command already had 72px lays out as it did, and a
desktop is untouched. The wait note (#s1107) is ordered after the command and ahead of the chips,
as wide as its words, so it stays on the command's row and still shows only where that row has room
once the command is whole, never on the chips' line beside a cut command. Held by
`classic_page_keeps_a_sandbox_heads_command_on_a_phone` (floor 70px, upright as laid out and 18px
narrower, sideways whole with the note shown, a desktop one line).

**The classic page's top bar on a phone** (#s963): it keeps its two rows and its 78px, since the
sticky turn bar and the page's `GOTO_Y`/`STICKY_Y` hang off that height. The search box moves to the
first row (`placeSearch`), and the brand and the ⌕ give way; off a phone the box goes back before
Tasks. The session's bits (its id, directory and turn and call counts, #127) have no room in the bar
on a phone, and they are the only place that names the session; their id is the only control that
copies the transcript's path. So on a phone, sideways too and in a desktop window 760px or narrower,
they move into the masthead after the title and its duration line (`placeBits`), where they wrap,
and back after the brand off a phone: shown once, as #127 wants, never in both places. The masthead
over the ☰ list's head: the list opens scrolled to the current turn, so its head would be as far
off as the masthead's, and it would add a second thing for the reader to open; the masthead is
where a reader looks for which session this is, the way it was before #127 moved them up. The
theme button is its glyph, the second row's menus drop their " ▾" and
Tasks its " open" (`menuLabel`: spans, so a label's text reads as before), a chosen filter's name
gives way first but keeps a few letters, and the scope menu opens to the right of its button. That
name was drawn 0px wide in the land13 walk, the button only "‹ › ✕" (#s976). The bar's sides are
10px, the second row's gaps 4px and its buttons' sides 6px, and the menus' counts drop their
parentheses ("Agents 1": `menuLabel` puts them in `.tf-paren` spans). With ☰ and ⤒ (#s967) in the
row as well, a chosen Bash and the three menus are then drawn whole at 402px, with about 8.7px of
the row to spare (the case holds at least 6px): a fit to the pixel in Chrome would be a cut in a
font a little wider. While a filter
is chosen its button keeps 100px (`filtering` on `#filternav`), about three letters and an ellipsis
beside its steps; past that the menus' labels give way, on a 375-point phone too. With none chosen
it keeps a few letters as well (38px, a 24px label; #s983): it had no floor, and on a sub-agent page
at 375px, ↑ beside it and two-digit counts on all three menus, the word was cut to 11px, one letter,
with only the menus' counts between it and nothing
(`a_phone_s_sub_agent_page_keeps_a_few_letters_of_the_word_filter`). The first row's gaps are 3px, so a
held query keeps a field beside its count and steps (at 6px it was 9px wide). The field is 16px:
at 13px Safari zoomed the page into it as it took focus, and the bar stood above the screen after
the keyboard went. Upright at 402px with Agents, Artifacts and Tasks shown, the old bar ran the theme
button 26px off the screen, put Tasks over the search's scope button and left the field no width.
Held by `a_phone_upright_keeps_every_classic_top_bar_control_on_the_screen` (upright with and
without a query and with a short and a longer tool filter's name, a 375-point phone with a filter
chosen, sideways, the scope menu opened on the screen, the session
id in the masthead taking a tap that copies, a 760px desktop window, and a desktop's bar unchanged:
its bits, chevrons, Tasks' " open", the theme's word, the ⌕ and its gaps). `menuLabel` compares
before it writes, since the live tail calls it on every update. Since #s967 the second row's ☰ has
⤒ beside it (`#btn-top`, the session's first record at the page's top: viewport.md), drawn off a
phone too, first in that row where ☰ is not; a phone's bar has no title or brand a tap could take
instead, and iOS's status-bar tap does nothing while the page follows. On a touch screen its hover
draws nothing (`#btn-top:hover` under `(hover:none)`, as `#btn-turns`'s): iOS kept the tap's hover on
it, and it read as a toggle switched on.

The bits and the masthead are written only where they differ (#s966). The server sends a meta record
whenever the session's usage moves, and `renderMeta` used to empty the bits and draw them again
each time, so on a live session the id, a tap target in the masthead on a phone, was a new node
every few seconds, and a touch that began on one ended on none. Now the id keeps its node (and its
"copied" note keeps its words until it goes), and the title, the directory, the counts and the
duration line are each compared before a write, a changed duration written into the span it has.
Held by `a_tail_record_that_changes_no_classic_session_bit_writes_none` (upright: a tail record that
moves only the usage writes nothing to the bits, the title, the duration line or a menu's label,
and the id is the node it was) and, for the moves across the width,
`a_classic_page_narrowed_to_a_phone_s_width_and_back_moves_its_search_and_session_bits` (1280 to
760 and back on a loaded page: the box and the bits go to their phone places and back, and the ☰
list opened at 760 is shut at 1280). On a served page the duration line was always empty until
#s972: the stream's and the pull's meta records carry the duration inside `usage`
(`usage_json(m, true)`), and `renderMeta` read only the top-level key the offline bundle writes
(`render_snapshot`). It reads either now, the wire unchanged, held by
`a_served_classic_page_shows_the_session_duration_and_follows_it` (19m, then 20m after a record
stamped later, written once). The task panel, whose cards are tap targets on a phone, the runtime
box and the crumbs are written the same way since #s973 (`page-performance.md`).

A finger's 44 points do not fit that bar (#s964): upright the first row holds the field and seven
controls, nine with a query's steps, on 402px, and its 78px stay. The controls are drawn 15 to 28px
tall in rows of 38 (the funnel 17px, the steps 15px), so on a phone each one takes a tap across its
row's height and the gaps beside it, through an empty `::after` a few pixels wider than its face and
as tall as its row; nothing drawn moves. The box spans its row's 38px about the control's middle,
which is the row's, and stops at its lines (#s983): at 6px above and below the face, a 28px button's
box took a pixel of the other row, and in the land14 walk on an iPhone a tap just below a view button
landed on Artifacts or Tasks, whose boxes reached 2px into the first row. A finger aims at the row it
sees, and below the bar is the page. Chrome's hit test gives a box a tap up to 0.75px above its top
edge, so fitted to its row the second row's box still took the first row's last pixel, with the rows
on half pixels (0.5, 38.5 and 76.5) or whole; the first row lies above the second (`z-index: 1`), its
own box covering its band, and the line is exact. The same case holds it: at each control's centre,
half a pixel inside its row's top and bottom, and at every pixel of a gap of 6px or less to the next
control (the rows' gaps are 3 and 4px), a tap hits one of them; each box as laid out spans its row
exactly; and a tap at a control's centre hits it no further than half a pixel past its row's lines.

**The classic page's jump to the bottom on a phone** (#s976): scrolled up while messages arrived,
its "↓ N new messages" pill, 140px wide at the foot's centre, covered part of a prompt's title in the
land13 walk. On a phone it is a control at the bottom right, the count of what arrived on its
corner, beside the prose column, so only the blocks' edges, their `#`, a prompt's time and `{}` and a
wide code line's last letters pass under it, as the app shell's jump is a 44px control on a phone
too. Its box takes a finger's 44 points and draws a 28px disc at its right, through a box nobody
sees, as the top bar's controls do (#s987): in the land14 walk a full line of the prose column in
wide capitals reached 363px of a 402px screen upright and 711 sideways, 11px under a 44px disc. A
line that fills the column reaches its content edge, 34px in from the screen's (`main`'s 24px and a
block's 10px), so the disc, 4px in and 28px wide, starts 2px past it at any width; the count moves
in to stay on the screen. A tap on a line's end under the box's hidden 16px goes to the jump, a link
there included. The
control came back once a tap on it reached the end with Safari's bars collapsed (#s987, the engine's
`endTop`; land14 had taken it out). Its words give way and its `aria-label`
keeps them; its text reads as before (`paintBadge` puts the count and the words in spans), and a
desktop draws the pill as it was (`a_phone_s_jump_to_the_bottom_covers_no_line_of_the_classic_transcript`).
The following-live chip shares the corner, but the control is on only while the page does not
follow, when the chip draws nothing, so no rule hides it (#s983). The rule that did
(`#newbadge.on ~ #livechip`) could never be seen: across tall turns arriving while the page
followed, and scrolls to the top with no input that the follow rule healed, the two were never on
together, in 656 frames or at any change of either class. The same case holds that: while the page
follows its tall arrivals, the control is never on.

Two more nits from that walk were decided, not changed (#s976). With raw `{}` on and wrapping off,
a monospace line scrolls sideways and iOS draws no scroll bar, so it reads as cut mid-word; that is
the mode's design, and an ellipsis would hide text that scrolls. Wrapping is on by default, where
nothing is cut at 402px; only the `w` key turns it off (no touch switch), and the choice is stored,
so a walk that pressed `w` once carries it into later steps. Sideways with the keyboard up, Safari's
own accessory and tab bars hide most of the search field: that is Safari, as #s287 measured.

**A code block's foot on a phone** (#s958, after #s8): the expander keeps its count and drops its
range, and never cuts its words. Where the expander and the bar's four 44px targets do not fit one
row (a Write inside a turn's process surface at 402px, about 311px of foot), the bar wraps to a row
of its own at the right; where they fit (#s8's 440px) the foot is one row
(`a_phone_upright_reads_a_code_block_s_more_lines_label_whole`, which measures the drawn text, since
`innerText` reads the whole label under an ellipsis). The classic page's expander has no ellipsis:
at 402 it wraps inside itself to two lines and cuts nothing.
