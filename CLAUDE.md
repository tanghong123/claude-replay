# CLAUDE.md — claude-replay

A Rust + ratatui terminal UI viewer (**binaries: `agent-replay` / `agent-monitor` /
`agent-monitor-fleet` since v1.101.0** — crate and repo names keep the `claude-` prefix;
the old `claude-*` command names brew kept as symlinks, and the tap's rename map, were retired
by #s15). It is **fully testable headless (no TTY)** —
never skip, stub, or defer a feature "because it needs a terminal."

## Work tracking
**The `tasks/` queue is the state of record for pending work** (owner, 2026-08-30; it
replaced `BACKLOG.md`, now a pointer). Design docs argue, issues discuss, the queue tracks
— don't trust a `design/*.md` status header alone, since the tracker exists because those
drift. How the queue is driven is a local-agent concern and lives in the machine-level
`CLAUDE.md`, not here.

**Two habits this repo cares about, because it is the thing that RENDERS the result.**
Both are unrecoverable after the fact, and both were learned from real damage here:

- **Never pipe or redirect a mutation.** `taskq` prints its `##taskq/v1` record as the last
  line of stdout, and that record is how the work reaches the task panel of every agent's
  transcript. `| tail`, `| head`, `> /dev/null` and `2>&1 |` all destroy it. Measured on one
  session: 17 `done` commands, every one piped, 6 records surviving — and 12 tasks still
  rendering as pending when the owner looked. v1.128.0 recovers much of it from the command
  line and from taskq's own prose, but recovery is guesswork where the record was fact.
- **Pass `--description` as a literal, never `"$D"`.** The shell expands the variable before
  taskq sees it, so the task file is right and the TRANSCRIPT holds `$D`. Multi-paragraph
  text in single quotes is fine; a heredoc into a variable is the trap.

## The monitor's page
`agent-monitor` serves ONE frontend, the **app shell** (`claude-monitor/src/ui.rs` +
`src/codex-ui/*`). The classic rail-and-iframe page it once switched with, its `ui.json`
preference, `/api/ui` and `agent-monitor-v2` were retired by #s98 (design/classic-view-deprecation.md
stage 3, after the v1.376.0 notice): `/` and `?ui=classic` both serve the app shell, a `ui.json` left
behind is ignored, and `/api/ui` answers 404. Stage 4 (#s99) took `/session`, the session view
the classic hosts framed, which answers 404 now, with its `PageChrome` options and export.js's
artifacts mode. "The classic page" below means export.js, the offline viewer's page (`agent-replay --html`,
`--dump-html`), which stays and is the browser suite's reference.
**The session view is a module of its own** (#s429, `design/session-view-component.md`, embedding's
step 4): `session-view.js` holds the transcript, the turn bar and search, the outline panes, the
artifact pane, the compose box and the phone dock and sheets, behind `mountSessionView(element,
options)`; `app-mount.js` keeps the app around it (the session list, the drawer and rail, the brand,
the theme, the session search and the toast) and mounts it, behind `mountApp(element, options)`
(#s551, `design/app-mount.md`: once per page, never undone, its options one list it refuses any
other name by, and a refused call draws nothing); the monitor's page carries an empty wrapper,
`#appMount`, which `app.js` mounts the web app into with the page's own server and version. What a
host may change is the view's options
(stage 6; the doc comment over `mountSessionView` is the reference, every name is in `MOUNT_OPTIONS`
and any other is refused, and the contract's mount interface cases hold them): `theme`; `show`, the
optional controls by name (`reading`, `history`, `detach`, each shown unless `false`, booleans only;
a control off is not drawn and takes no key; the app passes none); and `keyboard`, `"engaged"` by
default (the view binds its keymap in the capture phase and answers, as the pane's image viewer
does, only while the reader's last press or focus is inside it, as mdrev does, and so does the
Escape that closes its layers, except a layer a hover holds open and an Escape the focus inside
the view receives, #s535, #s560) or `"page"`, the
app's: the view binds none and the app's one keymap at the document routes keys to the handle's
`keys` (either way a MOUSE's press in the transcript focuses the transcript itself, with no ring, so
Safari's keys reach it whatever a growth redraws; a finger's or a pen's tap, a press on its scrollbar
and one inside a box that scrolls on its own, sideways or, under a max-height, down, do not,
#s488); and `room`, a function answering how much wider the host could make the view by narrowing
what it lays beside it (the app: its list's width less 232; 0 without it, #s476). What the view
tells its host comes out as optional handlers with plain data, never a node (`onTitle`, `onTurn`,
`onInfo`, `onFile`, `onLinkCopied`, `onToast`, and `onOutline`, `{wanted}`, the reader's outline
choice, said once as the mount returns and on each press that changes it, never for a fold the width
forced, #s479), through one emitter that reports a handler's throw rather than raising it and holds
what is said during the mount until it returns: the app passes all seven; its toast and `onOutline`
(which lays out its list again) do something, and the rest are no-ops: the view draws its own top
bar in the app as in a host, on a phone too, since the phone reader is the view's own (#s781;
`the_app_shell_hears_what_its_session_view_tells_its_host` records the events on their way to the
app's handlers). **The owner's order** decides how the session, the right pane, the outline and the
list share a window (#s431 stage 3, `design/pane-layout.md`, #s462 and #s472–#s480): the session at `M`
(480px), the pane beside it at `M`, the outline's glyphs in their column, the list (232px at least),
the outline (290px), each shown where it fits beside the parts before it, the rest going to the
session and the pane by the share the pane's drag sets (`am-demo-pane-share`, equal until dragged).
`pane-layout.js` decides it: `arrangeView` for the view from its own box (its rules read the `pl-*`
classes it sets), `arrangeApp` for the app's list from the window (`#app.app-drawer`, the rail, or
the list at a width; the app's phone rules read `app-drawer` and the view's `pl-phone`); the app lays
its list out again at every change of the root's width, also one no `resize` announces (#s593:
Safari's page zoom on an iPad fires none), and reads a short screen from the phone query's own
`max-height:500px`, never `innerHeight`, which the iOS app's web view reported 60 to 90 ms late as the
keyboard went down, leaving the list a drawer (#s650). With a mouse
the rail lasts down to 554px and the drawer is below it; a collapse the reader makes is remembered,
and a fold the width forced comes back with the room. A host's page must still carry the compose box's write-mode and confirm
elements the doc comment names (stage 7 passes them in). The reading tokens
(`--code-size`, `--measure`) are the view element's; `grid` (the app's `#app`) is still the box a
phone's sheets are measured against and the keyboard ride moves. Two rules hold every shell module (`ui.rs`
`the_shell_reaches_the_page_only_through_its_root`): the view finds its elements, focus, floating
layers, stylesheets, measured properties and theme through `viewRoot`, and the app's chrome through
`page` (`view-root.js`), never `document` itself, so it assumes nothing of a host's page (there is no
shadow root: the owner chose prefixed styles, #s438); and the
view keeps its own state as classes on its element `#sessionView`, a rule's negated twin reading
`#sessionView` too. The element is a box (#s431 stage 1, `design/pane-layout.md`): it lays out the
session, the resizer and the right pane in a grid of its own, in the app as in a host, and its width
is its track's, never its content's (`contain: inline-size`); `#app`'s grid holds the list and the
view, and the pane's open, full and resizing states are still copied onto `#app` for the app's rules
that reach in. Its server's facts
(paired, version, the mdrev pin) come from the backend handle. **The view imports no store of the
app's** (#s429 stage 7): `state.js` is the app's (the index, ⌘K's results, write mode), the view
makes its own as it mounts (`view-state.js`, the compose box's `compose`), and write mode and the
grant's confirm come in as its `write` option, so a host page carries nothing of ours; every
listener the view binds on the page takes its `signal`, and its timers and observers go through the
names `mountSessionView` declares, so `unmount()` stops them all; the modules under it stop their
own (`destroy`), and work still out when it is called (a send, a grant, a confirm, a dialog's read,
a download, a server search) checks that the view is still mounted before it touches anything, since
the view finds its elements by id and a remount in the same element reuses the ids. After the
unmount every handle member is a no-op (`fenced`). The native frontend tests
(`codex_*.test.mjs`) run module SOURCE with imports stripped, so a new import needs the real module
in their context (`VIEW_ROOT` there) and only the workspace `cargo test` runs them.
**The sidebar head is TWO LINES by construction** (#223): the brand takes the first, the controls
take the second and wrap within it. They never share a row, at any width. Below `SIDEBAR_TIGHT`
(272px) the shell wears `sidebar-tight`, which squeezes the head's padding, the gaps and the glyphs
so all five stay inside the sidebar at its 232px minimum (#210). Nothing is hidden at any width; a
new control in that row is measured against the minimum, not the default, and the case
(`the_app_shell_resizes_the_session_list`) hit-tests every control there rather than eyeballing it.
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
`harness::sticky_turn` reads), Info, right pane. The title and its subtitle are ONE target — two
stacked in a 48px row would each be half a finger — opening the session's menu; turns are chosen in
the Turns pane. **The tools float at the foot in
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
(`a_phone_held_sideways_puts_the_keyboard_down_on_return_…`). An Enter that commits an input method's
composition does not search.
The transcript's foot is padded by the dock's static height
(`--phone-dock-h`, never a measured value a keyboard would move under a glide), and the search's
landing treats the dock as an obstacle. **The compose box is the dock's third mode** (#s39,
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
**Codex native mode's composer is resident** (the owner): once native mode is
enabled, its compact composer stays visible on desktop and phone with no close action;
thread text and image drafts belong to the selected thread. The ordinary writer keeps the
dock's close and reopen, and the generated reference shell is untouched.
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
not reach into the guest. **The breakpoint is ONE query**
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
selectors (`o(B)` reads "B", #355), and beside chips the field shows no placeholder. **The query is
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
the mark's own horizontally scrolling block (its `scrollLeft`, never the transcript's offset). The outline column does not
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
finger at the row's end and hid the session; a hidden row's restore action stays drawn and tappable), and since iOS leaves `:hover` on whatever was tapped
last, a glyph button takes its tint from `aria-expanded` rather than hover, and every control a phone
keeps on screen after a tap whose resting background is clear (the search box's steps, clear and chip
✕, the funnel, fold heads and toggles, Aa's steps, the preview's tabs, outline and sidebar rows, the
session title) has its hover tint cleared on a touch screen (the owner saw ↓ keep a grey shade); a
record's # (a turn's and a call's, drawn at rest on an iPad) keeps its resting look under that hover,
the copied mark and a keyboard's focus ring keeping theirs (#s791,
`a_touch_screen_s_tapped_record_link_goes_back_to_its_resting_look`). Chrome's touch emulation
models neither, so these are walked on the iOS Simulator. Choosing a session shuts the drawer at once and a veil (`sessionLoading`, every
width) dims the session area with how much of the records has arrived. The rules are `production.css`
under `#313`; the cases are `a_phone*` in `browser_follow.rs` and the preview pinch in `files.rs`,
driven by `harness::phone` (emulated BEFORE the first load, since the page stores its outline
default), `harness::pinch` and `harness::chrome_with`. `harness::finger_tap` delivers what a phone
does for a tap — touch, then the compatibility mouse events and a click — on Linux too, where
Chrome's synthesized tap stops at `touchend` (#366: two cases were red on every CI run for it). **Gzip** (#313, `serve.rs` `gzip_for`) is for a
client ACROSS A NETWORK only — a `Host` that is not the loopback, as `tailscale serve` hands the
monitor — so the local desktop is byte-for-byte what it was; the case
`a_phone_over_the_tailnet_reads_the_session_gzipped` reaches it as `phone.test`. That same `Host` is
why the gate must know the tailnet name (#331): `origin_ok` (the DNS-rebinding and cross-site guard
every file read and every write asks) knew only the loopback, so a PAIRED phone was told "reading
local files requires pairing". The monitor hands the gate `pair_phone::trusted_hosts(port)`: the
names this machine's `tailscale serve` relays to THIS port, plus any `AGENT_MONITOR_TRUSTED_HOSTS`
lists — never a `*.ts.net` wildcard, and only a relay the tailnet alone reaches that serves the monitor
alone (#s170, the owner: no setup opens it to Funnel, and nothing else is served at its name and port,
across the background and every foreground serve; another app there would share the monitor's origin). No reply waits on `tailscale` (#s151): the names are read in the
background from startup and again on a miss at most every 30 s, each read bounded at 3 s and a failed or
timed-out one keeping the names before it; only a check in the first 2 s waits, for the first read. And the
verdict is asked only for a request a route answers — a refusal or a public file goes out without it. On Linux the gate
also admits a VERIFIED same-user loopback peer without the cookie (D3b, `/proc/net/tcp`); macOS cannot
verify one. `AGENT_MONITOR_TOKEN_ONLY=1` turns that leg off for a paired gate — stricter only — and
the browser suite sets it on every paired monitor, so a case's unpaired browser is refused on Linux
as on macOS (#366). An UNPAIRED gate that trusts tailnet names (the monitor's) refuses a request a
relay on the machine brought (#s417): one carrying a relay's headers (`X-Forwarded-For`,
`X-Forwarded-Host`, `Forwarded`, `Tailscale-User-Login`, which a client behind `tailscale serve`
cannot take off; past the 8 KiB header cap the gate still reads 64 KiB more for those names, more
than that past the cap counts as relayed, and so does a header section the peer cuts short before
its blank line) or a `Host` that is not a loopback name (parsed: `127.evil.example` is not one).
`tailscale serve` connects from the loopback and macOS cannot verify that peer, so an unpaired
monitor behind it gave every device on the tailnet its reads, and the GETs with side effects
(`/api/ignore`, a stamped `/__reveal`), with no token. The refusal names pairing; a tunnel's
`Host` is a loopback one, a public file stays public, and a gate trusting no tailnet name
(`agent-replay --html`) is unchanged (`an_unpaired_gate_refuses_a_request_relayed_under_a_tailnet_name`).
A raw relay (`tailscale serve --tcp`) sends no headers, so **while any relay reaches the port an
unpaired gate admits no loopback peer it cannot verify** (#s422, Hong's choice on #s419): on macOS
that is every peer, the Mac's own browser included, so a monitor `tailscale serve` relays to must be
paired to be read at all. The relay check (`AuthGate::with_relay_check`, from
`pair_phone::tailnet_checks`) answers from the same background read as the trusted hosts, but counts
every relay to the port, which the trusted names do not (`relays_to`: any `Proxy` or `TCPForward`
anywhere in the serve setup, at any path, open to Funnel or not, beside another app or not, each
target read as tailscale reads it, with a known scheme or as `http://` plus the value, its port
after the last colon for a dial, and one whose port is not a number counting as a relay; the one
miss left is a target the owner writes that reads as another valid port both ways), or a name
`AGENT_MONITOR_TRUSTED_HOSTS` lists (the browser harness removes it from every monitor but the ones
that set it). Until a read has succeeded it says a relay may be there, and a read that timed out
keeps what the last one found; a `tailscale` that exits at once with a failure (Tailscale stopped)
is no relay and keeps the trusted names (#s170). An unpaired monitor reads the tailnet again on a
clock of its own (every 30 s, every 5 s until a read has said), so a relay set up while nobody
connects is seen within one interval and no reply waits on `tailscale` (#s151). A verified peer (Linux) and a paired gate are unchanged
(`an_unpaired_gate_refuses_an_unverified_peer_while_a_relay_reaches_its_port`). The pairing
cookie is named for the token it carries — `cmauth-` and eight hex digits of the token's SHA-256
(`cookie_name`, #350) — because a cookie is scoped to the HOST, not the port: while every gate wrote
`cmauth`, agent-metrics' `serve --phone` (this gate since #317, a token of its own) replaced the
monitor's cookie and the owner was told the monitor was not paired. The legacy `cmauth` is still read (admitting only on this gate's token) and is
answered with the gate's own. It is `SameSite=Strict`, which a browser WITHHOLDS from a navigation
that did not start on the site (a link in another app; the owner met it on a phone after saving a
file, #341), so a refused PAGE load gets `HttpResponse::refusal_page`: it reloads once from itself
— same-site, so the cookie comes along — bounded by a 10 s sessionStorage stamp, then shows the
host's refusal words; fetches keep the plain 401, and each refused page load is one stderr line
(never the token), which names a legacy `cmauth` that did not match apart from the gate's own.
So is each refused WRITE (#s399, for agent-metrics #s648, whose phone's change never reached its
route): a non-GET the gate refuses, and any request a route's `deny_mutation` refuses, says its
status and which check failed (the gate's token, the method, a foreign `Host` or a foreign
`Origin`, the route's pairing check), with the `Host` and `Origin` as sent (`refused_write_line`).
The foreign header is the one the verdict's own check named (#s405): the trusted tailnet names
refresh in the background, so asking again after the reply could name the other, or none.
`deny_mutation` marks its check in a thread-local the gate reads after the route, since the route
runs on its connection's thread and `Request` (built by other crates too) gains no field; the line
is said once the reply is written. A refused read that is not a page load stays quiet.
**A browser on this machine pairs from the page** (#s618, `design/pair-from-the-page.md`, Hong's
choice A on #s605, stage 1 of 2: a PAIRED monitor; stage 2 below). `/pair` loaded as the machine's own (a loopback
peer, its own `Host` present, its own `Origin` or none, no relay's headers, the header section
whole with no line past the cap: `local_asker` in `serve.rs`) offers "Show a code" and refuses to be
framed; `POST /api/pair/ask` mints a page code and the
host's `CodeDisplay` shows it ON THIS MACHINE only (`pair_dialog.rs`: osascript's `display dialog`,
its script on STDIN, so the code is in no process's arguments), or where none can show it waits for
`agent-monitor --pair-code`, which prints only to a terminal. The reply says where, never the code;
nothing logs it. Page codes live in `<state>/page-codes`, apart from the phone's, with their own
misses and a file lock beside it (`--pair-code` is a second process): one at a time, an ask every
10 s, an hour's rest after three go unused, cleared at start (where it cannot be, no page pairing
that run). A code pairs only once its use is SAVED: unsaved, a right code reads as a miss and stays
good, and a miss burns nothing, so a guess bound never rests on a write that failed (a right PHONE
code too pairs only once saved, on every gate with phone codes); a lock file that cannot be taken changes nothing at
all. A display started for a code used meanwhile is taken down. A code a link carries (`/pair#code=…`,
posted `?from=link`) is a phone code, never judged against a page code. The gate is unchanged without
`with_page_pairing`. No test raises a real dialog: the harness sets `AGENT_MONITOR_PAIR_DIALOG=0`
and the cases read the code from the monitor's state dir; the dialog's own tests run a stand-in.
**On a monitor not yet paired, the code pairs the monitor too** (#s619, stage 2, the design's 4.6).
An unpaired gate made `with_turning_on(<the host's token file>)` answers `/pair`, `/api/pair/ask`
and `/api/pair` to this machine's own request only, and for page codes only: no phone code is good
before the token exists, and a code a link carried is never judged against a page code. `/pair`
says, before its button, that pairing this browser makes the monitor require pairing for every
browser and tool. A confirmed code's use is saved first; then the token file is read or created
(`control::read_or_create_token_at`: 0600, one lock beside it, written whole by a rename, never
rotated, the one path `--pair` takes too, so two pairings at once end with one token); then the
gate's `PairLatch` takes THAT token; and only then is the cookie set. A token that cannot be saved
leaves the monitor unpaired and sets no cookie, and a file at the token path that holds no token it
can read (not a regular file, over 4 KiB, unreadable, not one word a cookie can carry) is an error,
never replaced. Each request reads the latch ONCE and is ruled by that answer throughout, so a
pairing on another thread cannot let it pass the unpaired leg and then skip the relay check; the
file's write and the latch's set are one turn, which a take-up of the file waits for. The latch is set once and every holder reads it per
request, so the switch needs no restart: the gate requires the token (with
`AGENT_MONITOR_TOKEN_ONLY`, read for every gate now, the token alone), the page says paired
(`routes::Frontend.paired` and native mode's page read the latch), `/pair` answers as a paired
monitor's, the unpaired relay clock (#s422) stops, and one stderr line says the monitor is now
paired (`control::now_paired_line`, never the token). An unpaired gate also takes up a token its
file holds now at the start of each request, so `agent-monitor --pair` against a running unpaired
monitor takes effect on the request that opens the page with it (#s604's restart note is gone).
`--pair-code` prints a code for an unpaired monitor too. A request already admitted before the
switch, a stream included, runs on. Write mode's help offers "Pair this browser" (a button to
`/pair`) to a reader at the monitor's own machine (`handle.local`), on a monitor not yet paired and
for a browser without the token alike, and never over several machines (the native app, which
holds each machine's pairing itself, #s816). The cases are `an_unpaired_monitor_*` in `serve.rs` and in
`claude-monitor/tests/startup_output.rs` (the real binary, both ways in), and
`pairings_at_once_end_with_one_token`.
**The page saves to a Home Screen as itself** (#320): the tab icon's green mark, square and opaque
(`claude-monitor/src/icons/`, rendered from `app-icon.svg` by `scripts/render-app-icon.sh`), named by
the app shell's head with a manifest and the label "Agent Monitor"; iOS also asks the root
for `apple-touch-icon.png` on its own. Those files are the ONLY paths
the gate answers unpaired (`ui::PUBLIC_ASSETS` → `AuthGate::with_public`, GET only), because a phone
fetches the icon itself and may not carry the pairing cookie. The manifest says `display: browser`,
which on iOS 26 decides nothing (#s111, measured on the 26.4 Simulator, a `browser` and a `standalone`
manifest each on two hosts): Add to Home Screen offers "Open as Web App", on by default, for either;
the app gets a COPY of Safari's cookies for its host at that moment (none on `localhost`) and keeps
its own from then on. So a phone paired in Safari before the page is saved opens the app paired, and
one saved first, or whose cookie later goes, pairs inside the app, where `/pair` is in its scope.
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
session, unless the pane is parked (#s349, below), its status sets the STATE over the derivation's inferences, and the derivation keeps only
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

**Which process a session is linked to** (#269, `index.rs` `link()`) decides liveness AND whether
the compose box appears, and Claude Code 2.1.278 changed the shape it has to read: the session's
engine runs detached in a `claude --bg-pty-host … -- … --session-id <uuid>` and what sits in the
tmux pane is a `claude attach <8-char prefix>` CLIENT; `claude daemon run` supervises and INHERITS
the client's `TMUX_PANE`, and `bg-spare` ptys wait pre-warmed. The rules, each measured: a session
is named by a whole argv TOKEN (`--session-id`, `--resume <uuid|path>`, `attach <prefix>` when
exactly one known session starts with it) and never by a substring — a background job's scratchpad
path carries its session's uuid, and `argv.contains(sid)` once "confirmed" a session onto that
`bash`, detached, while the agent sat in a pane; among processes naming one session the
best-HOSTED wins, so the pane's client beats the engine; helpers (`daemon`, `bg-pty-host`,
`bg-spare`) are never directory candidates and read as detached whatever pane they inherited; and
**a lone agent process in a session's directory is paired, confirmed** — the owner's rule
(2026-09-23), amending the probe's "never a cwd guess": with one process there is one pane, and the
label self-corrects on the next append. Two processes in one directory stay a pick (`ambig`). A
process is a candidate only for sessions of its OWN agent (#s59, `serves`): a Claude pane beside a Codex
pane in one repo had the Codex process (the lower pid) linked to the Claude session, unconfirmed and
unwritable; an exe the monitor cannot place (an extra pattern) stays a candidate for any agent. The send
gate's "another live session in this project" counts the same agent only, for the same reason.
**A conversation MOVED to a new session keeps its pane** (#s294): Claude Code 2.1.312 moves an idle
interactive session into a daemon background job under a new id with nothing typed, and ends the old
transcript with `continued-in` (`continuedInSessionId`, read by the adapter's `continued_in` when no
`user` or `assistant` record follows it: the move's own `queue-operation` enqueues may, and the index
believes it only when it is dated no later than now and the file's last write). The pane's process
keeps `--resume <old>` in its argv and now shows Claude Code's background-session view (the
`claude agents` list, the new session's job preselected), while the job's engine is a `bg-spare`
whose ARGV names nothing (its own `sessions/<pid>.json`, `kind: bg`, names the new session); the pane
process's own record keeps the old `sessionId` and gains `parkedJobId`, the new session's first eight
characters. So `Moves::chain` gives a process naming the old id to the new session, through a move of
the same agent, only when it started no later than the move (one started after chose the old id
itself) AND its own record, verified against PID and process start, names the old id and the job AND
that job's `<claude home>/jobs/<parkedJobId>/state.json` names the whole new session (`job_hosts`:
the prefix alone links nothing); confirmed but not `named`. An `attach` prefix of the old id follows
the same way. `Moves` is built once per scan (`State::moves`). The old session is finished: out of
the directory rule and the growth proof (`continued-in` is no activity), its row says `continuedIn`,
and its resume is refused (`ContinuedElsewhere`, it would fork the conversation off at the move) —
both read from its OWN `continued-in`, so they hold before the new session is indexed. **A parked pane
is sent to for no session** (#s294 third review, `pid_parked`, `PaneParked`): in that view the reader
can go back to the list and open ANOTHER job, and neither the record (which keeps `parkedJobId`) nor
herdr says which job is open, so while its record verifies a process carrying `parkedJobId` is never
`injectable`, offers no pane send and no dialog, whether or not its chain could be followed (a record
that does not verify is no record, its `parkedJobId` included, and the argv and directory rules apply
as before). **Nor does herdr's status decide any session's state there** (#s349): the new session
keeps the process for liveness alone, and a parked pane's rows are left to the derivation. Measured
on Claude Code 2.1.318 with herdr 0.9.5, the real client in a scratch home and herdr server against
a fake API on the loopback: herdr reads the screen, and the job list draws an input of its own, which
it reads as idle (`live_prompt_box`) with the session working or waiting, so the shipped monitor
showed a busy session as idle by herdr; a job opened from the list shows THAT job, so a dialog of
another job read `blocked` with the session idle. Which id herdr names does not help: its Claude hook
reports a session only when one STARTS, so it keeps the old id, until a restart of the job's engine,
which inherited the pane's markers, reports the new one directly. The session's own wait is in its
engine's record (`kind: bg`, `status: waiting`), which the derivation reads, so a question behind the
list still reads as one; a turn's end reads about a minute late (`GROW_LINGER`), as it does for any
session herdr does not decide. **`parkedJobId` lasts as
long as the process**: Esc back to the conversation (typing there reaches the job's transcript),
opening a job, `/resume` and `/exit` there (each runs in the job's engine) and stopping or deleting
the job all left it set, and only the process's exit removed the record. So such a pane looks like any
other and stays unsendable until then. The client's code also clears the field when `claude agents`
returns as a child process and when the process itself switches session; neither was measured (the
child path sits behind a flag, on in-process by default, that needs a login to change). A record
without the field is an ordinary pane.
Recency and ambiguity are selected per agent and exact cwd (#s250); a configured executable
whose kind is unknown keeps the shared scope. Explicit argv/open-transcript links, retained
growth proofs and time-paired workers do not compete for the newest unnamed session, and
their PIDs are reserved from directory matching. Growth cannot borrow another session's
explicitly owned process. If the only interactive candidate names a different session or
holds its transcript open, the index retains that contradiction and marks that session's link
unconfirmed, withholding both sending and restore-consent following even after growth stops.
The fence clears when that process leaves its cwd or the old session grows again. Like growth
proofs, these observations stay in the monitor's memory from scan to scan and are lost on a
restart: no durable session-identity registry.
**A plain `claude` is linked to its session by the process's own record** (#s258): a `claude`
started with no session flag names nothing in its argv, so when it went back to an older session
(`/resume`) while newer transcripts sat in its directory, the directory rule gave its pid to the
newest one and the session it was really running read as finished, with no compose box — seen on
macOS with Claude Code 2.1.309–2.1.310, beside another live Claude in the same repo. Claude Code
writes `<claude home>/sessions/<pid>.json` for each process (the home as `apply_session_files`
finds it) naming `sessionId`, `pid` and `procStart`, the text of `LC_ALL=C TZ=UTC ps -o lstart=`
(read from the 2.1.312 client's code, which has no platform branch for it; not yet seen on a Linux
host). `claude_registry.rs` (claude-replay-core's since #s889) believes a record only while that pid has that
start (one bounded `ps`, the scan's 15 s), and then its session wins over the argv, a growth proof
and the directory rule, including after a switch; the row says `pidSource: "claude-registry"`. A
growth fence (#s250) is still recorded against the session the argv names while a record names
another, because a scan that cannot read the record (that `ps` over its bound, a file caught
mid-write twice) falls back to the argv; a record naming the fenced session lifts it. A
record that does not verify — a start that differs, a file caught mid-write (read once more), one
over the client's 256 KiB — is no record, and the argv and directory rules apply as before. A
session growing in the directory is not proved onto a process whose record names another one, a
proof is dropped once the record contradicts it, and only a later write proves it again. A process
whose record names a session no row has yet (its transcript not indexed) occupies its project;
helpers (whose record names a session with no transcript) and a process of unknown cwd do not. A
send into a pane beside another live session in the project is allowed only for a HERDR pane whose
process's record names the session (the owner's decision s271: herdr checks the pane's session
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
**A one-shot (`claude -p`/`--print`) is headless and pairs by TIME** (#s50): knack's coordinator
starts workers from its Bash, all in one repo, each inheriting the coordinator's `TMUX_PANE`, and the
directory rule gave a process to the newest session only — so a worker deep in a long command lost
its process and read "exited with Bash pending" until its next write. A one-shot starts a NEW
session (entrypoint `sdk-cli` in its head) whose first record lands within a second of the process
(measured 0.7–0.9 s; `ps -o etime=` gives the start), so `pair_one_shots` gives each the earliest
unclaimed one-shot session of its cwd that began in its window (3 s before, 60 s after), confirmed
unless another one-shot could have taken it instead; a paired session is neither the directory's
newest nor a sibling, so the coordinator keeps its own pane. A one-shot's prompt is in its argv, so
only `--session-id`/`--resume` name it; and whatever linked it, its terminal is Detached — a send
into the pane it inherited would type into the coordinator. **A `-p` in an interactive launch's
prompt makes no one-shot** (#s301): `ps` joins argv with spaces, so `claude … "… mkdir -p counts …"`
read as one, and its session was never linked (no liveness, no send, no dialog). The process's own
record decides where it exists (`apply_session_files`): Claude Code writes `<claude home>/sessions/
<pid>.json` (the home from the process's `CLAUDE_CONFIG_DIR`, else the one above the projects
store, `~/.claude` unless `CLAUDE_PROJECTS_DIR` moves it) with `entrypoint`
`cli` for an interactive launch and `sdk-cli` for `claude -p` (measured, 2.1.312; both say `kind:
interactive`), believed only when it names the pid and began no earlier than the process. A one-shot
writes it only once under way, so until then the argv decides, the safe way. A Codex process is a
one-shot when its subcommand (the first word that is neither an option nor an option's value) is
`exec`, its alias `e` or `review`, or the word `exec` stands anywhere, and never for a `-p`, which
is its `--profile` (#s326, codex-cli 0.165.0): `codex -p work` read as one was never linked to its
pane, and a `codex exec` an agent's Bash starts inherits that agent's pane as a `claude -p` does.
**A headless worker lives in its starter's Agents pane, not in the session list** (#s53, the owner:
"keep them under agents outline pane, and don't put them on main session list"). Claude Code exports
its own session id into every Bash command (`CLAUDE_CODE_SESSION_ID`, with
`CLAUDE_CODE_CHILD_SESSION=1`), so a worker's ENVIRONMENT (`apply_env`, `ps eww`) names its starter
while it runs. `bank_started_by` (before `assemble`) records the edge for
a ONE-SHOT session only — an interactive session started from an agent's Bash is the owner's own —
and keeps it in `<cache_root>/started-by.json`, so a restart or a finished worker keeps it. Since
Claude Code 2.1.329 the worker's transcript says so too (#s653): its first line, `derived-from`, names
the starter `via: subprocess` (the adapter's `launched_by`), so a one-shot the monitor never saw run
is its starter's as well; and a one-shot session in another session's scratch (#373) is that
session's worker with no sighting at all. A row
carries `startedBy` only when the starter is a row here, and `brief` (the first line of its first
prompt: a worker's own title is its project's). The app shell leaves such rows out of the tree and
its counts, lists them in the starter's Agents pane after its sub-agents (`data-worker-session`, the
same descent, so the parent control leads back; a linked worker falls back to `startedBy`), and the
send gate does not count a session's own worker as "another active session". **A Claude desktop
side session is listed under the session that started it** (#s340, Hong's yes on #s342): the desktop
app shows a session started from another (an agent's `start_session`, or a "btw" side question the
person forks) as its child, and its own store says so, `<store>/<account>/<org>/local_<uuid>.json`
(measured, desktop 4.4212.0 hosting Claude Code 2.1.309: `sessionId` the desktop's id,
`cliSessionId` the transcript's, `spawnedFrom.sessionId` the starter's desktop id), while the
transcript names no starter. `desktop_sessions.rs` reads that store read-only and tolerantly
(`CLAUDE_DESKTOP_SESSIONS_DIR`, else `~/Library/Application Support/Claude/claude-code-sessions` on
macOS; a record re-read only when it changes; anything unreadable skipped; on the process clock),
and a row carries `sideOf` when its starter is a row here and not of its own fork family (a forked
side question already draws under its family, once). Unlike a worker it stays in the list, a session
the person writes to: the app shell draws it right under its starter's family, marked ↳ and indented
by depth, in the tree, the flat list and a phone's drawer (`nestSideSessions` in `session-list.js`),
the group taking its earliest member's place, so an active side session lifts an old starter rather
than sinking behind "Show N more"; a starter the session filter leaves out, or one in another
project, leaves its side session listed on its own
(`the_app_shell_nests_a_desktop_side_session_under_its_starter`). A Claude fork's own `derived-from` names its parent `via: fork` (Claude Code 2.1.329+,
#s653), read by the adapter's `fork_origin`; for an older fork its engine (`--fork-session --resume
<parent.jsonl>`) is the only marker, and `note_forks_from_argv` is how one joins its #142 family.
**A BRANCH joins that family through its copies** (#s854, client 2.1.337's `/branch`): the new
session opens holding copies of the parent's records, each the parent's record whole with its
`sessionId` rewritten and `forkedFrom` (`{sessionId, messageUuid}`) added, and its own
`derived-from` records sit PAST the 64 KB head (the first at byte 414,060 of the one branch session
measured), so `forkedFrom` is the only name of the parent in reach. `fork_origin` asks three
questions of that head, which it reads ONCE since an ordinary session answers `None` to all three:
`forkedFrom` on a copy, then a `derived-from` entry via `fork`, then one via `branch` — in that
order, because a branch OF a fork inherits its parent's `fork` entry, which names the GRANDparent.
A branch's inherited entries are known as a fork's are (#s800): the rule takes the last entry via
`branch` as a second parent beside the last via `fork`, and both read a via and never a position,
since the list grows as the session compacts again (`[compact, branch]`, then `[compact, branch,
fork]`, then those and a second `compact`). The two parents are a UNION, which excuses one chain
more than #s800's wording: a fork OF a branch excuses an entry naming the grandparent its inherited
`branch` entry names, where a fork of a fork still reports it. The copy marker is in the record-key
census under `attachment`, `user` and `system` alone, so one on a record type nobody has seen carry
it still reports. The cases are `a_branch_names_its_parent_through_forked_from` (the measured
shape, a carrier past the head, a mention in text),
`a_branch_of_a_fork_takes_its_direct_parent_over_an_inherited_entry` (the order, which both
reorderings fail, plus a copy whose `sessionId` was never rewritten, which still names its
parent, and a marker naming the file itself, which names nothing), `the_2_1_337_branch_entries_are_known` (the inherited entries, the union and its
two branch analogues), `a_branch_copy_marker_is_known`,
`a_claude_branch_joins_its_parents_family` and
`the_session_list_draws_a_branch_in_its_parents_family`. Diagnose against the
machine, not the API: `term`/`injectable` describe the process the row was LINKED to, so a false
link reads exactly like a correct refusal — `tmux -L <sock> list-panes -a` and `ps -axww` first.
**The scan's probes are bounded and read paths whole** (#s266, from collab #s298): each `ps` and
`lsof` gets 15 s (`run_bounded`), after which the scan goes on without that source — `lsof -p` once
sat 210 s in the kernel on Chromium's network service and the page on "Scanning sessions…" — and
while one program's abandoned probe still runs no other starts, since a child stuck in the kernel
cannot die; and `ps` joins argv with spaces, so an absolute first word naming no file is joined
back until it names one (`exe_path`): ChatGPT's `…/Codex Framework.framework/…/Codex (Service)`
had read as `codex`, an agent.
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
(`a_herdr_dialog_is_answered_from_the_compose_box`). Hooks were measured and not used: a question's
PreToolUse hook holds the terminal while it waits.
**`agent-monitor relay` types a message from another session into one of this Mac's** (#s819):
Aries and the box stewards reach an agent on another Claude account by ssh to its Mac, running
`agent-monitor relay --to NAME --from-name … --from-box … --id … --task … --note … --reply …
[--wait S]` there with the body on stdin; agent-monitor never writes across hosts. The session is
the one live Claude whose own process record (believed by pid and start, as `claude_registry`
believes it) gives that `name`, its `nameSource` not `derived` (measured for #s819: a name set by
the person says `user`); none or two fail, and so does a pane linked to another process of the
session than the one whose record gave the name (the session resumed in a second pane). A lookup
whose scan gave up on a probe (`ps` or `lsof` over its 15 s, counted by `probes_given_up`) waits
instead where no session by the name or a pane refusal is what it found, since what it did not see
may be there (a box under load once read "no live session named" for one that was); two by the
name, or the name given in another pane, were seen and keep their answers (`cut_refusal`). Then the
page's own pane decision (`Index::resolve_named_pane`, the same as `resolve_pane_send`), but NOT
its grant (#s823, the owner's choice on s822: "No grant for the relay: it types as the Mac own user
could"; one switch, `relay::RELAY_REQUIRES_PANE_GRANT`, off, while the page's send and its dialog
answers still ask the grant), and the page's herdr or tmux send with `TypeHooks`: at the transport's last look the agent must be idle,
its record's `status` re-read as `idle` or `shell` (measured for #s819 over 18 sessions on
2026-12-03: `shell` is a turn that ended with background shells running, and herdr read each such
pane `done` or `idle`; `busy` read `working`), and in a herdr pane herdr's `idle` or `done`. A tmux
pane in copy mode is left alone, since someone may be reading its scrollback: the relay waits
(`the pane is in copy mode`) and never runs `copy-mode -q`, which the page's send still does
(`TypeHooks::leave_copy_mode`). The message is one envelope, `<relayed-session-message from-name
from-box to via id task note reply>`, its attributes escaped, its body at most 2,000 characters
with every control character but a newline gone and the `<` of the envelope's own tag, opening or
closing, in any case, written `&lt;` (every other `<` as sent), typed as ONE bracketed paste
(herdr: the markers put on after `herdr_text`; tmux: `paste-buffer -p` from a buffer of the send's
own, `agent-monitor-send-<pid>-<n>`, deleted on every path that does not paste it, since a tmux
buffer is the server's and two sends sharing a name could paste each other's text; the page's send
too). Nothing clears a draft, answers a dialog or presses Esc. stdout is ONE line, `delivered` (0),
`waiting:` (75), `failed:` (1) or `unknown:` (4, typed but its `id=\"…\"` not seen in the
transcript's appended bytes within 15 s); a usage error exits 2. After the first byte a HOLD (no
draft showed, so no Enter) is `failed: typed and left in the input, not sent`; a step that FAILED
(the Enter erroring or timing out, a socket error after the paste) may have landed, so the
transcript decides between `delivered` and `unknown` (`after_typing`). Each relay is kept in
`<state dir>/relayed.jsonl` under a lock, keyed by from-box, from-name and id, written before the
first byte (the hook `before_first_byte`, on a herdr server already connected to) and then with
what it came to, so a repeat types nothing and answers from the record. The ledger fails closed: a
file that cannot be read or is not UTF-8, or a line that does not parse but names the id, answers
`failed` and types nothing; a last line cut short gets its newline before the next record. A
per-pane lock holds from the last look through the proof, waited for at most 60 s (then `waiting:
another relay is typing into this pane`). Its index is Claude-only and `without_writes`: no cost
ledger, no agent-state pass, no `started-by.json`, and no root claim beside the live monitor. Over
ssh PATH is `/usr/bin:/bin:…`, where herdr and tmux are not, so a missing one fails by name;
callers run it through a login shell or with `/opt/homebrew/bin` on PATH. Known, so a caller bounds
its own retries: a probe that keeps going over its time, a herdr hold before the first byte (a
draft, a dialog, herdr busy) and a record whose status cannot be read (`waiting: the agent is
unknown`) all answer `waiting` however long they last, the safe side, since nothing was typed. The
cases: `the_envelope_escapes_its_attributes_and_cannot_be_closed_by_its_body`,
`a_body_cannot_open_or_close_the_envelope_and_keeps_its_other_angles`,
`the_agent_is_typed_to_only_while_idle`, `the_grant_switch_asks_the_grant_only_while_on`,
`the_ledger_answers_a_repeat_from_the_last_record_of_its_key`,
`the_ledger_fails_closed_and_mends_a_cut_line`,
`a_failure_after_the_first_byte_is_proven_by_the_transcript`,
`a_relay_waits_a_bounded_time_for_another_relay_into_its_pane`,
`a_named_session_types_only_into_the_pane_of_the_process_that_gave_the_name`,
`a_cut_scan_waits_only_where_a_missing_source_could_explain_the_refusal`,
`each_tmux_send_has_its_own_buffer_and_drops_it_unpasted`,
`a_relay_leaves_a_pane_in_copy_mode_alone_and_waits`,
`herdr_send_hooks_gate_the_last_look_and_bracket_the_paste`,
`an_index_without_writes_leaves_the_cache_root_as_it_was`, and in `tests/relay.rs` the real binary
in a bare environment, a stand-in herdr on PATH, and a copy of `bash` named `claude`, waiting in
`read` on a FIFO (a copy of a multi-call coreutils' `sleep` refuses a new name), under one named
`herdr`, each signed ad hoc on macOS: `a_relay_to_an_idle_session_is_delivered_once`,
`a_relay_waits_for_a_busy_agent_and_a_draft`, `a_relay_not_seen_in_the_transcript_is_unknown`
(no case grants a pane).

**Text in the preview pane is mdrev's viewer, as a guest** (#270,
`design/mdrev-in-the-preview-pane.md`; every text file since #s13), and **mdrev is PINNED** (#274, the owner: "only depend on
static version of mdrev, similar to how agent-monitor depends on crates in claude-replay. Future
upgrades will be triggered explicitly and manually"). `vendor/mdrev` is a crate holding ONE public
mdrev release's embedding kit, unmodified (`release/`: `bundle/`, `mdrev-cli.js` + `package.json`,
`docs/*.md`); its version IS the release's (1.1.96, #s907), `release.sha256` is checked by its tests (never
hand-edit a vendored file), and its build script embeds `bundle/` as a table. Only `claude-monitor`
depends on it, and `routes::handler` — the one constructor the monitor goes through — installs it
into the html crate (`install_mdrev`), so `agent-replay` carries none of it. Nothing installed on
the machine is looked at. **The pin moves only by `scripts/vendor-mdrev.sh <version>`** (the public
release's `mdrev-embed-<version>.tar.gz`, checked against the digest the release publishes; refuses
< 1.1.6, whose guest ignores the `toolbar`/`review`/`annotate` options), then gates, the full browser
suite and a commit of its own. mdrev's source repository is private: only its public release may
enter this repository. The bundle is served from memory at `/mdrev/<version>/` (immutable, since the prefix
names the version) and the page learns the version from `data-mdrev`. A page outlives its monitor
(#s352, Hong saw a Markdown file as raw text): after an upgrade that moved the pin, a page loaded
before it asks for a bundle the monitor answers 404, so the loader reads the version the monitor
serves now off `/markdown` (the detached page, under 2 KiB), loads that bundle, and the pane says once that a reload
brings the new page (`a_page_older_than_its_monitor_still_shows_markdown_in_mdrev`). The CLI is written into the
monitor's scratch and run with node ≥ 20 (`MDREV_NODE`, final when set; else `PATH`; else the brew
prefixes). node gates NOTES only: without it `open` declares `annotate: false` and history comes from
the name's `git log`. Both modes use mdrev's HTTP contract at `api/mdrev/` (`html_export/mdrev.rs`),
never its in-process `client` (that seam needs renderer internals the release does not export): text
a transcript CARRIES is handed to the monitor (`POST hold`), kept content-addressed in memory under a
`Cap::Held` stamp, and mounted as a plain reader with no toolbar; a FILE opens through
`GET open?path=&sig=`, and every route re-applies `/file`'s four guards with the file's own
`Cap::File` stamp as mdrev's `cap`, so the viewer reads nothing the page was not offered. Notes are
`mdrev-cli notes …` behind `deny_mutation` (PATCH/DELETE included), one document at a time. The
pane's ↗ opens the document in a tab of its own (#271): `/markdown` is a STATIC page
(`ui::detached_page` + `detached-page.js`, below) that reads root, path, cap and the reader's range
from its own address and goes through the same routes; held text reaches the tab through
sessionStorage, which `window.open` copies into the tab it makes — so that control must never use
`noopener`. **Every tab of its own is the kit's `mountDetached`** (#s433, `detached.js`, Hong's
choices on #s519 and #s528): one page at `/detached` (`/markdown` and `/image` serve the same page,
so an older tab still lands) reads what to show from its query, told apart by `session=` (the
transcript: the session view with no list, its index polled, its keys bound at the page, no writes
and no ↗ of its own), then `root=` (a document), then `path=`/`held=` (an image), and keeps the
page's address and title current on its own path. The view's `detachTo` option says where a tab
opens (the app's ↗s open `/detached?session=…`, `/markdown?…` and `/image?…`; left out, the pane's ↗ opens `/markdown` and `/image` and the
transcript has no ↗); with it the top bar carries a ↗ for the transcript (`#sessionNewTab`), hidden
on a phone as the pane's is. A host serves the same entry on a route of its own
(`a_host_serves_a_tab_of_its_own_from_the_kit`).
**An image opens in the pane on ONE click, as a delivered file's name does** (#s223, Hong: "if both
are images, why not giving them a similar experience?"): the app shell draws each image as a small
thumbnail (from `att_datauri` only — a path-only image shows its name, so Expand all still fetches
nothing, #80/#228) and no longer has the Show step or the lightbox; the pane's image stage carries
the lightbox's zoom bar instead (− fit% + 1:1, 40px on a phone). Consecutive images are ONE block
(#s221, `groupImageRuns` in `components.js`): "N images", a strip of thumbnails each its record's own
row (the `data-block-index` a `#b…` link lands on), and **Open all** (#s222) — every item a tab in
the pane, in the block's order, the first selected, an open tab moved into place, the tab cap raised
to fit the set (`preview.openAll`), a group's tabs numbered ("image.png 2/4": its images share one
name). A multi-file `SendUserFile` carries Open all in its card's HEAD beside "first.png +2", since
the card starts folded; its grid gives the state its own width there, or "4 lines" spilled over the
chip in a narrow head and took its click.
**An image gets a tab of its own too** (#s11, the owner, for the desktop): the pane's ↗ opens
`/image` (the detached page), the image whole with the shared zoom
(`shared/image-view.js`); a FILE by the path and stamp it was offered under (`/file` reads it, under
#s7's rules; a pasted image's saved original at full size), an EMBEDDED image by its bytes through
sessionStorage (`imageTabQuery` in `preview.js`), which is also the fallback where the file has gone.
Hidden on a phone, as the Markdown ↗ is (#335); text and HTML pages have none yet.
The pinned `mdrev-cli conform` against a live monitor is the definition of done
(`mdrev_contract_passes_mdrev_cli_conform`); the mdrev browser cases need nothing installed and run in
CI too. Keys: `bindKeymap` tracks ENGAGEMENT as mdrev does — the last click or focus inside
`[data-guest-keys]` — and yields every key while it holds; the host element is NOT focusable. The
request parser REFUSES (413) a body over its route's bound instead of silently cutting it to 64 KB;
`hold` gets the artifact cap.
**Every text file goes to mdrev, not only Markdown** (#s13, mdrev 1.1.21): mdrev renders a Markdown
path as a document and ANY other as source code — highlighted by its language, its lines numbered
(drawn from `data-n`, never in copied text), no notes and so no Review control — deciding by the
path alone, which is why held text keeps its real name. Here only the BYTES decide: `open` accepts
what `/file` would show as text (`shows_as_text`: under the viewer cap, not a raster image, UTF-8)
and refuses the rest with 415, whose mount failure falls back to the pane's own view (a download, an
image); and the pane (`mdrevTakes` in `preview.js`) never sends an HTML page, which renders as a
page (the owner, 2026-10-06), nor an image it draws itself. The cases are
`mdrev_shows_a_local_code_file_as_highlighted_numbered_source` and
`the_pane_hands_mdrev_held_code_and_keeps_its_own_view_of_the_rest`. Since mdrev 1.1.23 (#s26) the
display menu's text size and density reach the source view too; the first case presses its larger
step in the pane, so a host rule that stood in the way would fail it.
**The pane prints a Markdown document where mdrev offers no print** (#s30, the owner: "print still
makes sense"): mdrev's own toolbar prints — on a phone from its Aa menu since 1.1.24 (#s31), which also
made the print start from the tap in Safari — but a held reader has no toolbar, so there the pane head
carries a print control (`.preview-print`; on a phone a row of the head's More menu, #s735) that calls mdrev's own
`mounted.print()` — the document alone on the paper; never for code. **mdrev carries every print**
(#s58, mdrev 1.1.29): its isolation (`#mdrev-print-isolation`, everything outside the mount hidden
through `:has()`, the page printed white) comes back at each `beforeprint` until the reader next
touches, clicks or types (1.1.38, #s75: iOS lays the page out once per print-sheet preview, each in
its own `beforeprint`…`afterprint`, and a first print that gave the page back at the first
`afterprint` put the monitor's page on the paper), since iOS Safari's print() returns before it
captures the page, and on a phone its Aa menu hangs from its
toolbar — since 1.1.31 (#s67, mdviewer #s36) capped below the bar and scrolling where a sideways
screen is short, and a second print in one Safari page load says Safari is asking (#s37). The pane carried both for #s57 (mdviewer #s34) and carries neither now: `print()` is
`mounted.print()`. `a_phone_prints_the_document_alone_and_keeps_mdrevs_menu_on_screen` makes print()
return at once, as iOS does, so a pin that loses either fails it. **SHARED review is the detached tab's, never the pane's** (#s6, then #s10, the owner: "maybe not in
the main interface, but in the full detached view"; mdrev 1.1.18+: threads in a review store,
pairing, a Push). The split is by PREFIX: the pane mounts the guest on `api/mdrev/`, where every
`review` route and a thread's `hide` answer the contract's 404 (the guest then draws no Share and no
Push), a note filed `shared: true` or naming a thread (`shr-`) is refused, and `mdrev-cli` runs with
the viewer key REMOVED from its environment — it carries mdrev's NOTES key instead (#s231, mdrev
1.1.61, Hong's choice on mdviewer #s235: `MDREV_NOTES_KEY`, file `notes-token` beside `token`, made
by the monitor the contract's way when mdrev has a state directory and none is there), with
`--viewer` on every call, so mdrev-cli takes the reader's own notes as theirs (filed, edited,
closed, deleted; on a machine joined to a team's mdrev service too, where a keyless pane was refused
every new note as an agent's, #s230) and turns away everything shared itself. `shares()` in
`mdrev.rs` is the one test for shared review: the viewer key, never the notes key. The detached tab (`detached.js` → `mountStandalone`) mounts it on
`api/mdrev-review/`, the same handler with mdrev's viewer key (`MDREV_STATE_DIR` or `~/.mdrev`, file
`token`, read per request; without one the prefix is the pane's), which answers `review`,
`review/fetch|push|pair`, `hide`, a body-only `PATCH` edit and Share (`POST annotations/{id}/share`,
#s232: an agent's drafts on the reader's note become their shared records, `{edits}` on stdin; the pane
answers it 404, as a host without it does) through `mdrev-cli review|notes …`, and
passes `--viewer` on every note write and listing. The page's own calls (`hold`, `open`, `resolve`)
stay on `api/mdrev/`. Every review route goes through the document's stamp like the note routes, and
the writes through `deny_mutation`; a paired client can reach the prefix directly (the tab is
withheld on a phone, the routes are not), which is the note routes' bar too. mdrev's "Set up shared
review" form (1.1.32+) sits behind two OPTIONAL routes, `GET review/pair` and `POST review/pair/request`
(#s71); neither prefix offers them, and the unpaired notice, which asks the first as it opens (1.1.34),
shows the terminal instructions on their 404. `POST review/pair` passes the reader's `keepName` tick on
as `--keep-name` (1.1.33). The cases are
`the_detached_tab_offers_shared_review_and_the_pane_does_not` (unit, and the browser case with a
hermetic store, state dir and pairing, which also runs `conform` on the review prefix).
**The detached tab offers mdrev's draft 8** (#s54, mdrev 1.1.26+): per-reader read marks, subscriptions
and notifications. Answering `review/subscribers` is how the viewer learns a host offers it (a 404
there and it draws nothing new and no subscribing), so the review prefix answers it with
`review/lookup`, `review/subscribe|unsubscribe` (`{doc}`: the document, else the project),
`review/confirm` (a code an email was sent) and `review/read` (`{ids}`, or `{now: true}` with
keepalive as the page leaves), each `mdrev-cli review …` with the viewer key; `review/fetch` passes
`--viewer` (it sends the marks and subscriptions due, and writes the reader's starting mark — a host
from before draft 8 must not), and `review/push` passes `--with-code` when the reader ticked pushing
their branch too. The pane answers 404 to all of it. Notifications go through
`mdrev-notify-<channel>` commands the vendored `mdrev-cli` finds on the MONITOR's PATH (the paired
monitor's launchd PATH has `/opt/homebrew/bin`, where mdrev-plugin-alibaba puts them). The browser case
`the_detached_tab_reads_subscribes_and_notifies_through_draft_8` runs mdrev's own check's shape with
a fake channel on that PATH.
**On a phone the review prefix is a full-screen SHEET** (#s12, the owner's choice: a tab has no way
back there): the pane's Markdown from a FILE shows a Review control on a phone only (a row of the
head's More menu, #s663 sideways, #s735 upright), labelled Review with others and offered only once the server's review
prefix answers the document's review state (#s733, Hong's choice on #s732: "hidden where shared
review is not set up"; a monitor with no viewer key answers 404 there, and `reviewOffered` in
`mdrev-pane.js` keeps a yes once per server and asks again after a 404, which may be one document's own
or come before shared review is set up, `a_phone_offers_review_with_others_only_where_shared_review_is_set_up`,
`a_phone_upright_offers_review_with_others_from_the_pane_s_more_menu`); `openReviewSheet`
(`preview.js`) mounts the document with `mountMarkdown(…, {review: true})` in `.review-sheet` over the
whole app (z 95: above the drawer, below the toasts), and its 44px close control unmounts it — no
navigation, so the transcript's offset is unchanged (`a_phone_reviews_in_a_full_screen_sheet_and_…`).
The mount element is a flex ITEM with a height, never a flex container: as one it squeezed mdrev into
a shrink-to-fit column, which the case now catches by hit-testing the heading.

`src/codex-ui/{reference.css,reference-shell.html,icons.js}` are **generated**, extracted
byte-for-byte from `design/agent-monitor-codex-demo.html` by
`scripts/extract-agent-monitor-demo.mjs` and checked by two tests. Never hand-edit them: change
the demo and re-run the script. Production-only chrome (the session filter, the compose box's image
controls) is layered on at runtime by the shell's own scripts and `production.css`, so the
extraction stays exact. **The page loads neither `reference.css` nor `production.css`** (#s429 stage
5b): the same script DERIVES `app-shell.css` (the app's chrome and the page's), `session-list.css`
(the session list's, every rule hung on `#sessionList`, linked between the two, #s430 stage 3) and
`session-view.css` (the session view's, every rule hung on `#sessionView`) from those two, through
`scripts/session-view-css.mjs`, and the contract requires the byte match. A rule is still written in
`production.css`; then run the script. A new class the app draws goes in one of the classifier's
lists, which the contract checks against `app-mount.js` and the shell (which the mount draws from
`app-shell-markup.js`, generated beside `app-shell.html` and held to it byte for byte). **The view draws no class the
collaboration app styles in its own page** (#s438, where the view sits in a pane and a host's
`.primary{…}` would reach ours by class): the view's are `sv-session-main`, `sv-task-card` and its
`sv-task-card-*` family, `sv-pinned` and `sv-primary` (the app's confirm button keeps `.primary`),
and it draws no `.hint` (the app's ⌘K hint keeps it) and no `.crumbs`; `ui.rs` refuses the six bare
names in `session-view.css`, and the contract refuses them in the view's modules.
**Beside a large guest, one text change can restyle the whole page** (#s731, measured with mdrev's
view of a 1,500-line file, 54,000 elements: about 280ms a time). Chrome does it at ANY text change,
and at any element added, while some `:has()` rules are in the page: mdrev's eight on their own
(mdviewer #s3149), and ours, `….header-searchbox:has(…) input::placeholder`, together with the
app's `:root:has(…)` rules, while other `:has()` rules short of their subject cost nothing. Which
ones do it is measured, never read off the selector: `a_text_change_beside_a_large_page_restyles_only_what_it_touched`
holds the page's own stylesheets to it (ours is a sibling selector now). And a poll that changes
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
`a_task_card_opens_beside_its_row_when_the_tap_redrew_it`).

**Shared frontend modules live in `claude-replay-html/src/html/shared/`** (seam 0 of
`design/monitor-shell-duplication.md`, v1.140.0): ONE source, consumed two ways — the monitor
serves each unchanged as an ES module at `/monitor-ui/shared/<name>.js` (`ui::asset()`), and the
html crate INLINES each into its self-contained pages ahead of `export.js`
(`html_export/shared.rs`), where export.js reads it as `window.__shared.<name>`. The inliner is
textual, so a shared module keeps two conventions, held by tests: no imports, and exactly one
trailing `export { … };` line. A new module is one row in `SHARED` (`shared.rs`); the monitor's
import-closure test and the html crate's convention test cover the rest. `claude-monitor/src/codex-ui/shared` is a SYMLINK to that directory, there so
node (the contract test imports `components.js`, which imports `./shared/…`) and editors resolve the
relative paths; the served bytes still come from the html crate through `ui::asset()`.

**The kit** (#s432, `design/embedding.md` "Delivery"): each release publishes
`agent-monitor-kit-<version>.tar.gz` and its `.sha256` (`scripts/kit.sh`, run by the Release
workflow), the two components for a host to mount from a pinned release. Its `bundle/` is
`claude-monitor/kit/index.js` and every module that imports, walked from it and taken from `ui::asset()`
byte for byte (`src/kit.rs`), so a new import joins the kit by itself; the walk also starts from
`kit/native-app.js`, the second entry (#s551): `mountApp`, the whole web app for the native app,
which `package.json` does not export and nothing declares (`APP_WITHHELD` in `kit.rs`, kept in step
with the mount's own `MOUNT_OPTIONS`), with `app-shell.css` beside the two components' stylesheets; a new mount option or optional
control goes in `kit/index.d.ts` too (`the_declarations_follow_each_components_options` refuses one
missing), and the guide (`kit/embedding-guide.md`) says it for a host. The kit offers only what the
owner ruled a host may change and what mounting needs: an option it withholds (`VIEW_WITHHELD`,
`LIST_WITHHELD`, `DETACHED_WITHHELD` and `HANDLE_WITHHELD` in `kit.rs`: the frame, the app's own
chrome, `keyboard`'s `"page"` mode, a tab's `assets` and `frame` (#s817), the handle's `local`
(#s816), each the native app's) is offered only once the owner rules on it.

`claude-monitor/tests/ui_contract.mjs` holds the frontend contract that only JS can answer.
It runs from `cargo test` (via `tests/ui_contract.rs`, which SKIPS when node is missing) and as
its own mandatory CI step.

**Anything under `design/` is PUBLIC.** `.gitignore` keeps real session content out via `*.jsonl`
and it cannot enforce that on an `.html` — a demo page carrying a real prompt timeline reached
review this way. Design fixtures are written by hand.

## Serving local files
A served page's file links are **capability-stamped**: the renderer signs each offered path
with an HMAC (key at `<state>/file-sig-key`, 0600), and `/file` and `/__reveal` act only on a
path carrying the stamp for THAT capability. So a route acts only on what was offered, and a
reveal link cannot be edited into a byte read. `claude-replay-html/src/html_export/sig.rs` is
the whole story. Tests never touch the key or the policies on disk: the html crate's own get fixed
values under `cfg(test)`, and claude-monitor's, which link it without that, get the same through
its `hermetic-tests` feature, enabled from claude-monitor's dev-dependencies only (#s321: the
first stamp of a run minted a real key into whichever test's state dir the process-wide variable
named, racing that test's cleanup). No shipped build enables it; with it every stamp is forgeable.

**Which paths may RENDER is a setting**, `<state>/render-policy.json`:
`{"mode": "allowlist", "dirs": ["~/personal", "~/code"]}` — `mode` is `never`, `offered` (the
default when the file is absent) or `allowlist`. It governs rendering bytes into the page, not
revealing in the file manager: reveal hands over nothing and is the only thing a click can do
on the pages that render nothing inline. The effective policy is folded into `render_flavor`,
so changing it re-renders rather than leaving cached pages stamped under the old one.
The policy decides which paths get a FILE stamp, and **under an allowlist the stamp is the
authorization and the allowlist the ceiling** (#s7, the owner: "we should allow access to anything
explicitly mentioned in a transcript (and within a ceiling)"): `/file` serves a stamped path that is
still there and still under the allowlist — re-asked at serve time, since a stamp carries no policy —
wherever the session ran. Containment used to be required too, and refused the owner a file a session
in `~/code/knack` had just edited in its linked worktree `~/code/knack-work/wt-b40`. It is now the
ceiling only under `offered` (no allowlist, the default, which therefore does not widen) and the
relocation fallback (`remap_reveal`). Containment asks whether a hosted session
EXPLAINS the path (containment: its cwd, its project, its transcript's directory, and — #283 — the
agent's own scratch for that project, `TranscriptAdapter::scratch_dirs`: for Claude
`/tmp/claude-<uid>/<project slug>/`, where a session's spawned agents keep theirs too; `<uid>` is
the transcript owner's, `CLAUDE_SCRATCH_ROOT` moves it for tests). **A background session also
explains its own job workspace** (#291): Claude Code gives every daemon-hosted session
`<claude home>/jobs/<first 8 chars of its id>/tmp`, and an agent uses it as a scratch — one session
had built git worktrees and logs there, named on 749 of its transcript's lines. The eight
characters are a PREFIX, so the job's `state.json` must name that session (`sessionId` or
`resumeSessionId`) before its tmp counts; a sub-agent gets its ROOT session's, which is where its
parent works. The home comes from the transcript's own path — the parent of the store holding the
project slugs — never from `$HOME`, so a relocated store is followed and a test's store stays
hermetic. **A session explains its pasted images' originals too** (#324): Claude Code 2.1.283 saves
each to `<claude home>/uploads/<whole session id>/` and names the paths in an `inlined_image_paths`
record a record or two after the prompt; the fold puts each path on its image, in order and only when
the counts agree (the inline copy is a re-encoded, downscaled JPEG — 921×2000 against a 1320×2868
PNG, measured), so the image gets reveal and the app shell's pane opens the original, falling back
to the embedded copy, with a note saying so, if the original is gone. A sub-agent gets its root's uploads. A refusal says
which (`Unservable`, #s7): 410 for a file that is gone, 403 with the ceiling's words for one held
back, 404 only for a path the page never offered; the preview pane shows them as they are. A path that is gone
when the page is drawn is still offered under an allowlist, judged by its nearest existing ancestor
(`sig::resolved`, #s24): it used to get no file stamp, so a phone could only copy it. A file that went
with a Claude worktree removed after the session (`<repo>/.claude/worktrees/<name>/…`, the usual end
of a worktree whose work merged) is answered 410 naming the worktree (`X-Gone-Worktree`), and the pane
says so; nothing is shown in its place (the owner: "just say it's gone").

**A file the transcript HANDS to the reader is served wherever it lives** (#374, the owner): what an
agent sent with `SendUserFile` (unless the send failed or was declined) and what the user attached to
a prompt (`TranscriptAdapter::hands_over` — Claude: an `@`-mentioned file, a pasted image's original;
Codex: an attached image, a file declared with the prompt) carry a `Cap::Handed` stamp in
`fsig`/`att_fsig`, minted under every render policy but `never` — an allowlist narrows what a
transcript MENTIONS, and sending a file is not a mention. `/file` and mdrev's routes share one rule,
`SessionService::serve_decision`: a `File` stamp under the ceiling, or a `Handed` stamp alone, which is its
own authorization as a reveal stamp is (#79). Measured before it on the owner's machine: 35 of 88
delivered files (a film in `~/Movies`, a demo repo the session never worked in) and 10 of 10 pasted
originals (`uploads` was not allowlisted) could only be revealed or copied, which a phone cannot use.
And `/file` no longer refuses a file over its 8 MB viewer cap: it STREAMS it from disk as a download
(`HttpResponse::stream`), never shown — except that a client the mask policy covers is refused one
that reads as text (its first 64 KB decode as UTF-8), since a stream cannot be masked.

**Which Claude file the person gave is read from the fold, not the record** (#s836, #s838): Claude
Code writes the same `file` attachment record, with the same keys (measured on 2.1.336), for a file
a prompt names after an `@` and for each file it reads back into context after a compaction,
`/compact`'s included — and `hands_over` took every one for the person's, so a re-read was served
past the allowlist. On two Macs, 0 of 10,975 file attachments were named with an `@`: every one was
a re-read. So the Claude decoder ends a record THE PERSON TYPED with the names they gave
(`Message::Mentions`, which draws nothing), and the fold marks `Attachment::given` on a `File` that
follows that prompt's block with nothing but attachments between and that one of the names names
(`Attachment::named_by`); `hands_over` requires `given`, which is false in a cache from before it.
A record the person typed is a `user` record or a queued prompt's pickup that no sub-agent wrote
(`isSidechain`), of no origin but a person's, not meta, with no `turnOrigin` but a person's and no
`sdk` entrypoint (a one-shot's prompt is as often an agent's), and whose prompt holds no element
another tool typed into the pane (`agent-monitor relay`'s envelope, a relayed message or a notice
whose signature did not verify). A reply gives the person's own words alone, never the passages it
quotes, and a prompt laid out as a reply that the reply parser did not take gives nothing, since
its quotes cannot be told from its words. Every rule costs at most a file the person did give,
which falls back to the allowlist. The `Cap::Handed` signing domain moved twice (`handed2`, then
`handed3`), so every stamp minted under an older rule verifies as nothing and the route reads it as
never offered; `FOLD_VERSION` and `RECORD_SCHEMA` moved with each, so folds and rendered records
are made again. The cases are
`agents::claude::model::tests::only_a_prompt_the_person_wrote_gives_a_file_on_both_parse_paths`
(every record class, both parse paths), `tests/given_files.rs` (cold and resumed at every point, and
a cache from before the field), the stamp and route tests refusing either older domain, and the
phone case `a_phone_downloads_what_the_session_handed_over_wherever_it_lives`, which serves a named
file outside the allowlist and refuses a compaction's re-read.

**What leaves the machine can have its secrets masked** (#365, opt-in, `html_export/mask.rs`):
`<state>/mask-policy.json` beside `render-policy.json` — `{"mode": "remote"}` masks every JSON and
plain-text response to a client whose `Host` is not the loopback (the phone over the tailnet, the
same test as gzip), `always` masks the desktop too, `off` is the default — and `--mask-secrets`
masks a `--dump-html`/`--dump-all-html` file. Applied to what is SERVED, never to the transcript
or the cache, so the desktop and the phone read one cache. The rules are prefix scans (provider
keys, JWTs, bearer tokens, a private key's body, a URL's password), each at a word's start — which in
JSON's raw bytes includes the end of an escape (`\n`, `\\n` in JSON a tool printed, `\uXXXX`), of a
terminal code (`\u001b[32m`, a progress bar's `\r\u001b[K`, `ESC ( B`, ESC printed as `\033` or `\e`) and
a diff's `-`, or a key alone on a line went out whole (#s288) — replacing the secret with `*` of
the SAME length — `/records` range-reads by byte offset, and a JSON string stays one — never
touching an escape (a backslash and the byte after it, or a whole `\uXXXX`: a colour code inside a
private key's span once read `\u****`, which is not JSON, #s286), nor a `data:` URI or a long base64
run (a pasted image).
The cases are `a_phone_over_the_tailnet_sees_secrets_masked_and_the_desktop_does_not` and
`tests/dump_html_mask.rs`; their fake keys are assembled at run time because CI runs gitleaks over
every line.

**Every file view offers BOTH halves** (#272, the owner: "offering both for now"): showing the file
in the page — or downloading it, for bytes the page does not show (`/file`'s `Content-Disposition:
attachment`) — AND revealing it in the file manager, wherever the server offered each stamp
(`canReveal` in `shared/capabilities.js` is the one rule: a path and the REVEAL stamp, never the
file stamp standing in). In the app shell the preview pane — where every "show me the file" click
lands — carries ONE reveal control in its head for whatever it shows (image, page, Markdown, text,
a download, an error), and a prompt card carries a reveal beside its own action, as the
Only for a reader at THIS machine (#s29, the owner: "only offer reveal in file manager when
accessing locally and offer download the file when accessing remotely"): `revealHere()`
(`shared/capabilities.js`) is LOCALITY — the page loaded from a loopback host, the server's own test
for gzip and masking — and `besideAction` puts, beside a file's own action, the file manager for a
reader here and the file as a download for one elsewhere (a phone over the tailnet, another
desktop), each where the server offered what it needs; a reveal-only path is COPIED elsewhere. It
was the 760px breakpoint (#335), which missed a remote desktop and a narrow local window both; the
width still decides what a phone's LAYOUT withholds (`onPhone()`: the pane's ↗, whose page has no
way back) and offers (the review sheet). **A download on a touch-first device is the system share sheet** (#s36, the
owner: Photos, Files, or an app, where Safari showed a preview box): `attachment-viewer.js` hands the
file to `navigator.share` on `pointer: coarse` (a phone or a tablet; never a desktop, whose share sheet
is not a download), keeps it ready for the next tap when iOS says the tap expired during the fetch,
and streams anything over 64 MB (`?inMemoryMax=` for a case) to the browser's own download from
`/file`; a desktop saves to Downloads as before
(`a_phone_download_opens_the_share_sheet_and_a_desktop_saves`). Every control whose tap does that
says so (#s730, Hong on a real iPhone: "the button shows like a down arrow which is not ideal"):
`handOver` gives it the share glyph and the word Share where `shareHere` holds, ↓ and Download
elsewhere and for a file it knows is too large to hold
(`a_phone_shares_where_a_desktop_downloads`). `a_phone_is_never_offered_the_file_manager` is the audit:
a remote phone clicks every kind of offered path in the app shell and meets no reveal and sends no
`/__reveal`; a local narrow window keeps its reveal. A case about what a REMOTE reader is offered
opens the monitor as one (`Monitor::spawn_remote`, `harness::remote_phone`, `open_remote`).
Nothing reveals automatically, not even on a refusal (v2's fallback did):
a reveal is a side effect on the reader's desktop. Reveal is interim — a web file browser will
replace it — so no new reveal-only path is added (mdrev's `/reveal` answers 501 for this reason).
Three rules keep the offer honest (#275). A PATH is offered as an image exactly when `/file` serves
it as one — `RASTER_FILE` in `shared/capabilities.js` is held to `raster_type` by a test, and an
SVG is never one from this origin (its source is shown as text; embedded SVG bytes still draw).
A path offered with NO stamp (a server with no usable key) is COPIED on both pages, never sent to
`/__reveal` unsigned, which is refused every time. And every file a multi-file `SendUserFile`
delivered is offered (`ToolUse::delivered` → `head.files`), not only the first the header names.

## Test the TUI without a TTY
- **Deterministic (preferred):** drive `view::View` under ratatui **`TestBackend`**
  — render to an in-memory buffer, call the view's methods, assert cells. See the
  `#[cfg(test)]` tests in `src/view.rs` for the pattern. All viewer state lives in
  `View`, separate from the terminal wiring in `app.rs`, precisely so it's testable
  this way. Add a `TestBackend` test for any new interactive behavior.
- **End-to-end:** `tests/tmux_smoke.rs` runs the real binary inside a private
  `tmux -L` server with no controlling TTY and drives it via `send-keys` /
  `capture-pane` (`tmux new-session -d` works without a TTY). `#[ignore]`d; run
  `cargo test --test tmux_smoke -- --ignored`.
- **Browser (real Chrome):** `claude-replay-browser-tests/` drives the pages in headless Chrome
  over CDP — the follow/anchor viewport contract lives in renderer-fired scroll events, layout
  clamping and native scroll anchoring, which only a real engine has, and twice in one day a
  shell that failed to LINK passed every static gate and was caught only here. Everything is
  `#[ignore]`d; the gate is
  `cargo build --release -p claude-monitor --features claude-monitor/codex-native && cargo test -p claude-replay-browser-tests -- --ignored --skip known_red`
  (a local Chrome; CI runs the same split into five `browser` legs on separate runners, #s448, whose one result is the check `browser (real Chrome)`).
  **The suite runs on Linux, and a Mac runs only the cases with a macOS half** (#s833, the owner,
  2026-12-04: headless Chrome on Linux, the Mac's cases once a day). `scripts/browser-suite.sh`
  runs every binary at once, each a lock of its own (`harness::serial`), so the suite takes as long
  as its longest binary; on Linux, where `target/` is too deep a path for Chrome's singleton socket
  (`TMPDIR` holds it there, 107 bytes at most), the cases' scratch goes in a folder of its own
  under `/tmp` (root's and sticky, as Codex native mode requires of a socket's every ancestor),
  removed at the end once a failed case's root is moved to `target/browser-suite/kept/`. It prints each
  binary's result and the failing cases' names, and an interrupt ends every binary's processes.
  `scripts/browser-mac-only.sh` runs the cases whose macOS half no Linux run checks (`--list` names
  them, and `every_case_with_a_macos_half_is_listed_for_the_mac`, a plain test CI's `cargo test
  --all` runs, holds that list to the cases that name a `target_os`, both ways); they run once a
  day on main (the recurring task #s837), and for a change to macOS-specific code.
  `tests/harness/mod.rs` is the kit
  every case uses: `Stores` (a hermetic world of agent stores under the case's scratch root —
  nothing a case measures comes from this machine's sessions), record builders and
  `long_session`, `Monitor::spawn` (`agent-monitor` on the case's fixed port, reaped on drop; a missing binary
  PANICS naming the build — never a silent skip, which is how a blank shell once passed as
  13/16; a port another listener holds moves the monitor to one the kernel has free, with a
  stderr line naming the holder, and the spawn waits for the monitor's own "serving" line, so a
  case reads its address from the handle — `url`, `remote_url`, `port` — and never writes the
  number into one, which `no_case_writes_a_monitor_port_into_an_address` checks; scratch stays
  named for the number asked, #s495; a restart under an open page is `Monitor::respawn`, which
  brings the same monitor, its environment and arguments, back on the port the page is on, or
  fails at once naming that port's holder: a second `Monitor::spawn` on the case's number would
  move again, away from the tab), `chrome_tab()` — a browser with timer throttling off AND its first tab, the one way a
  case opens one (#343: `first_tab` launches again, up to four times with a stderr line each,
  when a fresh browser gives no tab — ~220 of ~230 failures across fifteen suite runs were that
  one error, "The event waited for never came", in runs of up to 22 cases; such a browser is
  dead, not slow, so waiting longer on it cannot help) — `track_idle` (#351, installed by every
  scenario page before its scripts: it knows every timer, interval, frame callback, fetch and body
  read the page has pending, and `window.__settle(ms)` resolves once nothing is due before the
  deadline AND two frames have passed since the last change; scenarios' `settle()` waits on it,
  capped at the old 700 ms — validated over 1,488 settles with no change after an early return; a
  tab rendering lazily, #204, gives no frames and so waits the full 700 ms as before;
  `CR_SETTLE_CHECK=<file>` re-runs that validation, `CR_PROFILE=<file>` times the settles) — `until`
  (panics with what it saw), and the
  two-surface vocabulary (`Surface::{Classic, AppShell}`, `turn_at_top`, `at_tail`, `scroll_by`,
  `jump_to_end`, `open_last_fold`, `LiveGrowth`). `tests/browser_follow.rs` holds the
  structural cases (the html server's viewport contract; `the_app_shell_*` on ports 2831–2836). `tests/files.rs` holds #272's file affordances on the app shell (2811–2814) and #374's handed
  files on a phone (2933), and
  `tests/unsigned.rs` the unstamped-path case on both pages (2815) — its own binary, because the
  signing key is read once per process and that case needs none; a case
  that clicks a reveal wraps the page's `fetch` so `/__reveal` is recorded, never sent — `open -R`
  must never run on the machine the suite runs on. `tests/scenarios.rs` holds scenarios written ONCE and run against BOTH pages —
  the classic page (the html server's `export.js`) is the reference, the app shell is held to
  the same assertions (ports 2851+). `tests/rendering_audit.rs` is the #174 rendering-control
  audit (ports 2951+), and it is a different instrument from a scenario: it serves the DERIVED
  corpus (`html_export::audit::audit_jsonl`, every `BlockKind` variant and every body part),
  snapshots EVERY longhand computed property of EVERY element under a record root, toggles one
  control, and diffs — so a control's reach is MEASURED rather than read off the stylesheet, and
  a rendering nobody remembered is inside the quantifier by construction. Its claims are written
  as predicates ("`−` changes `font-size` on every element inside a `[data-code]` container and
  on no element outside one"), never as selector lists, and each is verified by mutation in both
  directions. It also compares the two pages as a SET DIFFERENCE over cells keyed
  `<record id>|<group>` (a cell both pages draw where only one page's control reaches it is an
  equivalence gap, and the failure names the record, the role and the page that missed it), and
  asserts that a press whose effect set is EMPTY does not move the reader — at two widths and two
  themes, because cascade bugs hide at a narrow window and colour rules hide in the other theme.
  Arming PROVES the page is quiet first: a page still settling moves properties on its own, and
  the instrument cannot tell that from a control. Run it alone with `cargo test -p
  claude-replay-browser-tests --test rendering_audit -- --ignored`. A case on EITHER surface whose failure is a QUEUED bug carries
  `known_red_<task>` in its name: the gate skips it, the fix removes the marker, and the case
  is never weakened (the classic page is the reference, not an oracle — #71 is a classic-page
  bug the harness found). Scroll/viewport changes to `export.js` or `codex-ui/` extend the
  scenarios; a served module the shell imports must be registered in `ui::asset()` (an
  import-closure test walks the graph and checks every named import exists). The crate sits
  OUTSIDE `default-members` — its `headless_chrome` dep is the heaviest thing the workspace
  compiles, so the LOCAL root gates (`cargo test`, `cargo clippy --all-targets`) never resolve
  it; CI's `cargo test --all` compiles it, its clippy step lints it with `--all` (#318), and the
  `browser` job runs it (its one result, `browser (real Chrome)`, is a required check on main
  since 2026-11-30, Hong's choice on #s787 after #s770 measured it). Read Chrome's console
  before diagnosing a "timed out waiting for …" on a shell:
  `chrome --headless=new --enable-logging=stderr --v=0 <url>` prints `CONSOLE … Uncaught …`.
  **The width study (#s517)** is a study, not a gate: `cargo run -p claude-replay-browser-tests
  --example study_widths -- [--only <text>]` (after the release build above; port 3517) drives the
  app shell at a row of window sizes and the session view at a row of host-pane sizes, mouse and
  touch, the right pane shut and open, on the harness's hermetic world, and writes
  `target/study-widths/<run>/`: `report.md` (per cell the layout classes, each part's box, the
  chrome's controls a pointer cannot reach, how far what the view draws reaches past its edges, the
  text column), `contact.html` and an MP4 sweep per surface, which needs `ffmpeg` (without one the
  run says so at its start and skips only the videos). Each cell starts from a neutral page of the
  monitor's origin with storage cleared; a control in a layer parked by its own state (the shut
  pane, the shut drawer) is not checked and is listed in the cell's
  JSON. A cell the probe could not measure is flagged everywhere and the run exits 1. It is an
  example so the suite's `--ignored` runs never take it in; run it before and after a layout change
  to see what moved.
  **The viewport trace (#192)** is how a scroll/blank-space report carries its own geometry:
  open either page with `?trace=viewport` (or set `localStorage.viewportTrace = "1"` to keep it
  across reloads) and the shared engine records every decision it makes — one entry per
  TRANSACTION under its cause (`update`, `records`, `converge`, `measure`, `displaced`, `grown`,
  `estimates`, `remeasure`, `render`, and the moves the reader asked for — `jump`, `move`, `reveal`,
  `hold`, each carrying whether the page stamped intent and whether it was smooth: the position it
  started from, whether and how it placed, the range it mounted and how it chose it; #196) and the
  seams inside them: each `reconciled` mount, every `place` (the source it wrote from, the offset,
  the correction, the reader's drift, and `smooth` for the browser's own animation) or
  `place:unmounted`, the scroll verdict (`scroll`, and `scroll:own` for the engine's own write coming
  back as an event — every event of a smooth write until `arrived`), estimate application (`estimates:pending` / `estimates:applied` — the sums take
  a new estimate only at rest, #194), a tail placement waiting for rest (`tail:deferred`) and the
  `rest` that runs what waited, `reshaped` and `measured`, and a `violation` for an invariant the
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
  Save" in the shell's Reading popover — is the bug report: the frame's parameters, the session's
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
  running or it is finished. **A pane its filter emptied offers to undo it from where the reader is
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
  **A case that reads the session TREE must say so**: the builders stamp a fixture in a fixed past
  hour, so it lands in the Idle bucket and the app shell's default filter (Active recently +
  Blocked, #202) leaves it out — `harness::show_every_session(&tab, url)` writes the shell's own
  remembered set and reloads. Fixtures that must be placed relative to now use `harness::at`,
  `rfc3339` and `rfc3339_secs_ago`; `CR_FIXTURE_DAY=YYYY-MM-DDTHH` pins the clock for a bisect.
  Waiting on the outline's drawers is `harness::until_drawers_settle` — the app's own settled
  signal (each open body painted at the height it declared), because `drawers-animating` clears
  260 ms after a toggle while the paint can land a second later, which reads exactly like a
  drawer that never opened.
  **A case that narrows the window past 1180px waits for `harness::until_preview_parked`** before
  it hit-tests anything: below that width the preview panel stops being a grid column and becomes
  a fixed overlay at z-index 50 that parks itself off-screen over a .22s transition, and a resize
  can start that transition late — measured, 600 ms after a resize to 820px the panel still sat at
  `translateX(0)` across the middle of the window, so a control under it (the transcript filter
  popover is z-index 48) failed its hit test and read as a control something had painted over
  (#211). Wait for the window to reach the new width first, or the wait answers about the old
  layout.
  **A CDP key press the page does not `preventDefault` never comes back up** (#270): with this
  headless Chrome one unhandled `x` became 2,177 trusted keydowns in 300 ms and kept repeating into
  fields typed later, whatever the keyUp carried and with no page code involved. A case asserting a
  key did NOTHING calls `harness::quiet_keys` first; a case typing INTO a field asserts `contains`.
  A killed run used to leave its browsers behind — a SIGKILL runs no `Drop` and macOS has no
  PDEATHSIG — and sixty such processes once exhausted the machine and took the session's
  background jobs with them. `chrome()` now names each profile `cr-browser-chrome-<launching
  pid>-<n>` under the workspace scratch and reaps, at launch, any marked process whose owner pid
  is gone. Both halves of the mark are required, so a suite running in parallel is never in range
  and the developer's own Chrome cannot be (#141). The profiles live under the scratch's
  `chrome.noindex/` (`harness::browser_profiles_root`, #s391), because Spotlight skips a folder
  named `.noindex` and read every write a browser case makes otherwise: over the 15 `files.rs`
  cases `mds_stores` and `mds` spent 118 s of CPU with the profiles straight under `target/`, and
  19 s under `chrome.noindex/`, about what an idle window of the same length costs.
  **A case's browser is a `harness::Chrome`** (#s614), headless_chrome's `Browser` behind a
  guard: Chrome keeps a singleton folder in the system temp folder (`getconf DARWIN_USER_TEMP_DIR`,
  whatever `TMPDIR` says) and removes it only when it exits on its own, and the crate's own drop
  SIGKILLs it, so every launch left one (75,886 on one Mac). The guard sends SIGTERM and waits for
  the process to exit before that drop (Chrome removes the folder first; on Linux it keeps it, in
  `TMPDIR`, the workspace's scratch, where `scripts/sweep-scratch.sh`'s age rule clears it), and the
  reapers SIGTERM a browser before they SIGKILL it.
  A launch through `harness::first_tab` is one whatever launched it; `CR_PROFILE` rows say how each
  end went.
- **Quick plain check:** `agent-replay <path|--latest> --dump -` renders to stdout
  (no TUI) — good for verifying parsing/markdown/diffs in a pipe. (`--dump <stem>` or
  bare `--dump` instead write `<stem>.txt` + `<stem>.ansi` at the terminal width or
  `--width N`; bare `--dump` deduces the stem.) `--dump` renders through the View
  pipeline and applies the TUI's default fold policy (add `--full` to expand all).
  `--dump - --json` instead emits the structured block stream (#34): JSON Lines, `kind`
  from the shared classification, per-TURN timestamps, tool `status`/`exit`/`ms` — the
  content half of the shell-out vocabulary (`--paths --all` is the discovery half).
  `--cache` (#10, `src/dump_cache.rs`) makes that dump resumable for a collector's daily sweep:
  the same bytes, from a `json` entry in the durable cache, folding only what was appended since
  the last cached dump. The entry holds BLOCKS in the TUI's format and the stream is projected at
  emission, so the one version that can make it stale is `FOLD_VERSION` — which therefore has a
  PROGRAM consumer now: an un-bumped change to what a block carries reaches a script as silently
  as it reaches a page. Opt-in, because the plain dump is read-only and lock-free; a held entry,
  an unwritable cache or a transcript caught mid-line gets the plain dump.

## When the transcript format moves
**`agent-replay --unknown` is the ten-second check** (#264). It parses transcripts and prints
every shape the adapters did not recognise — a top-level record `type`, a `message.content[]`
type, or a key inside `toolUseResult` — one row per shape with a count, the client version that
wrote the first one and a session to open. Silence is the good answer.

It exists because the format moved and we found out by eye, a week late: Claude Code began
recording `toolUseResult.bashEditDiff` on 2026-09-13 (client 2.1.270) — a real unified diff for
every file-editing Bash command — and `git log -S bashEditDiff` was empty, so 975 records across
thirteen sessions carried a diff the page dropped in silence (#263).

**The reporting rule is an ALLOW-LIST, and that is the whole design.** A census of the twelve
largest sessions found **125 distinct top-level `toolUseResult` keys**; the Claude adapter read
eight. "Report any key no code reads" would have fired on 117 on its first run — `isImage` 80,791
times — and a log nobody can read is a log nobody reads. So `TOOL_RESULT_READ` and
`TOOL_RESULT_KNOWN_IGNORED` (`agents/claude/model.rs`) are a snapshot of the vocabulary as of
2026-09-20, and only a key outside both is reported. **Adding a key to the ignored list is a
deliberate act** — it says "looked at it, it carries nothing we render" — and belongs in the same
commit as the look that decided so, never in a sweep to quieten the output. That claim can be
wrong: `answers` and `annotations` sat on the ignored list while the `AskUserQuestion` card read
the reply out of the result's prose, which cannot carry a typed answer or a note, and the owner
found an answer missing from the card (#280). They are read now, and so is `afkTimeoutMs` (#281:
the card called a question the client had stopped waiting on "waiting"), so the list holds eleven.

**A new top-level KEY on a record we read is a category too** (#361, `record.key`, named
`<type>.<key>`): Claude Code's `promptId` sat on nearly every user record for weeks and no category
could see it. The census is `RECORD_KEYS_COMMON`/`RECORD_KEYS_BY_TYPE` in the Claude adapter, scoped
per record type (many keys are generic words), and the QoderWork family's own keys are known to its
adapters and the Qoder store's alone (`FAMILY_RECORD_KEYS`). It walks every record's keys, so it
runs only while the sweep asks (`unknown::watch_keys`): an ordinary parse pays nothing. (`promptId`
itself was measured as a turn key and refused, #362: it groups the client's prompt cycles, not the
reader's prompts.) The keys inside `message.usage` have a census of their own (#s882,
`USAGE_KEYS_READ`/`USAGE_KEYS_KNOWN_IGNORED`, the family's in `FAMILY_USAGE_KEYS`), reported as
`<type>.usage.<key>` beside `<type>.usage.iterations.<kind>`, so a money key a client adds is heard
the day it arrives; three keys are known only for the values measured or priced, since another
would be money the cost does not price: `fallback_credit` while null, `inference_geo` while
`global`, `not_available`, `us` or null, `server_tool_use` while its counts are 0
(`usage_value_known`; `an_unknown_usage_key_reports_and_the_known_ones_do_not`,
`a_new_usage_key_is_a_record_key_row_only_while_the_sweep_watches`). **A US-only answer pays the
data-residency surcharge** (#s883): Anthropic bills `inference_geo` "us" at 1.1x on every token
class for Claude 4.6 and later, on top of the long rates, the 1-hour write and fast mode (the
pricing page's Data residency pricing section). The Claude fold keeps such an answer's tokens in
`TokenCounts::us_inference`, a subset with its own long part, for any model, and `pricing.json`'s
`data_residency` rule lists the ids that pay it; `TokenCounts::price_with` and
`RequestPricing::price_with` both add it. Every Claude id the catalog prices is either listed or
left out on purpose (`every_claude_id_in_the_catalog_is_decided`), so a new model's row decides
it; another region stays news.

**Text the client wraps in tags is read from the record, not shown raw** (#s79, the owner: "claude
now differentiates messages from another session, or including copy/pasted contents"). A message
from ANOTHER Claude Code session is a `user` record (`isMeta`, `turnOrigin: peer`) — or, picked up
mid-turn, a `queued_command` attachment — with a structured `origin` (`kind: peer`, `name`,
`fromMode`, `body`), its text wrapping the body in `<cross-session-message>` between a preamble and
a paragraph addressed to the model. It folds to `Block::PeerText` (`peer` on the wire): a turn — the
Turns pane, the sticky strip and every turn count include it (`Block::opens_turn` is the ONE turn
predicate) — but never the person's: no `❯`, no right-hand bubble, not in `u:` (`directMask`
claims no class for it), drawn as a card from the LEFT under `⇄` and the sender's name (the owner's
choice), the message alone as Markdown. In the app shell each sender has a hue of its own (#s138,
Hong: tell agent turns from the person's and one agent from another, in the Turns pane): `peerHue`
(`view-model.js`, FNV-1a over the name, so stable everywhere) colours the card's rule and name and
the sender's chip on its Turns pane row, the label going on after the name (`peerLabelRest`).
`origin.body` is read, never the prose; the tag is read only for a meta record with no `origin`
(none measured), so a person QUOTING the tag keeps their prompt. Either way the card leaves out the
notice Claude Code (2.1.322+) appends when the sender has handled others' Artifact content (a blank
line, `<artifact-content-authored-by-others/>` on a line of its own and its fixed sentence, matched
whole and word for word, so words after it are shown: the client's word to the model, #s699, #s717;
the tag ends its line in every record, #s726). The mid-turn one used to render as the person's own prompt. A peer enqueue draws no `⧗
queued` marker (that marker means the person typed it) but stays in the queue, popped at pickup by
its raw text. Text the person PASTED is `<pasted_content id="X">…</pasted_content id="X">`; the
adapter rewrites it as a fence labelled `pasted` (one backtick longer than any run inside), applied
identically to the prompt, its queued attachment and the queue operation so the #52 content match
holds: a labelled verbatim card on both pages, a `┌ pasted` box in the TUI, `[pasted]` in a turn's
label. Cases: `another_sessions_message_is_its_own_turn_and_pasted_text_a_fence` (both parse
paths), the `#s79` contract block, `*_shows_another_sessions_message_as_its_own_turn`.
**A message this session SENDS says who it went to** (#s355, Hong: a reply's head named only its
summary, its `to` a socket address). A peer message keeps the address it came from
(`PeerText.addr`, from `origin.from`), and a SendMessage's `to` becomes `ToolUse.sent_to`: the name
that address last wrote here under, a sub-agent this session spawned as `sub-agent <id8> (<type>)`,
a plain name as it is; the head reads `→ hd-agentdev · <summary>` on both pages and in the TUI
(`present::send_head`; an address nothing wrote from is drawn `local session <pid>` or `remote
session <id8>`). The address book rides the meta stream (`MetaRecord.peer_names`), so a resumed
fold keeps it; `--json` is unchanged. A message sent to an address before that session ever wrote
here keeps the short address. Cases: `a_message_to_another_session_names_who_it_went_to`,
`tests/sent_to.rs` (every resume point), `*_shows_a_message_sent_on_its_card`.

**Hong's messages relayed into the Aries session are his, and shown so, only when signed** (#s272,
Hong, 2026-10-26: they all read alike, and text that only looks like one must never pass for his).
aries-inbox types his DingTalk messages, dashboard replies and card taps into the Aries pane as one
element, `<aries-inbox v="1" from via kind at id [about to task guess] sig>`, then an optional
`<reply-to>` line, an optional `<do>` line (Aries' instructions to itself), his words and a closing
tag; `sig` is HMAC-SHA256 under the Mac's key `~/.local/state/aries/inbox-key`. The contract is
project-h/aries `docs/inbox-format.md` (aries#s33), and `aries-inbox verify` is its reference
check. The Claude adapter (`agents/claude/inbox.rs`) takes one as his only when it opens the user
turn at its first character, its sig verifies, and its id is new to the session; anything else stays
the text it is. It reads the element as `verify` does, and refuses where `verify` would read two
ways (an attribute given twice), a sub-agent's record (`isSidechain`) and a queued pickup whose
`origin` is not a person's. **One sent as ANOTHER SESSION's message is his on the same terms**
(#s655, Hong's choice on aries#s322: "Count it as mine when its signature checks"; aries-tell sends
them since aries#s320, so typing no longer interrupts Aries): the record's own `origin.body`, never
its prose or the tag's text, with whitespace at its ends stripped and the client's artifact notice
(#s699), whole and word for word, taken off its end (#s717, Hong's choice on #s707: "Accept it
with the notice taken off first"), must be one whole v1 element (the tag at its first character,
the closing tag at its last, no paste around it) whose sig verifies, on
a record no sub-agent wrote, as a `user` record or a mid-turn pickup; who sent it does not matter.
The first-id rule counts typed and sent alike, and a later copy sent that way is the session's
message, drawn as before (`Message::UserInbox`'s `peer`). aries-inbox types a bracketed paste, and Claude Code 2.1.310 records a paste of four
lines or about 800 characters inside `<pasted_content>` (measured in Aries' transcript: 8 of 193
prompts before v1, and every v1 message is that long), so a turn that is WHOLLY one paste counts from
the paste's first character (Aries' amendment). The paste also changes some characters (a tab, a
CR, zero-width ones); aries-inbox writes the text pane-safe before signing, so the recorded bytes are
the signed bytes and nothing is normalized here. A verified one is a `UserInbox` block, the person's
turn (the `u:` class, the right-hand bubble, the Turns pane), its words in `text` and the rest in
`inbox`; its `[pasted image: <path>]` lines naming a file under aries-inbox's own `uploads/` (by a
plain path) become image attachments after it, offered as a prompt's pasted originals are (a handed
stamp, #374): only a picture aries-inbox saved, in a verified message, is a file handed over, and any
other such line (a path he typed or forwarded) is his words. `<reply-to>` and `<do>` are one line
each, so a quote holding `</reply-to>` stays a quote. The card has no "show as typed": what was
typed is the element, which the transcript keeps. Most of
them arrive mid-turn, so the queued pickup is read too. The first-id rule is the fold's
(`Replayer::inbox_ids`), persisted through the meta stream (`MetaRecord::inbox_ids`) so a resumed
fold still reads a later copy as text. The fold reads no files: `agent-monitor`'s route handler and
`agent-replay` install the key's source (`$ARIES_STATE_DIR`, else `~/.local/state/aries`; a key file
others may write, or not 32 bytes, is refused with one stderr line), and with none installed nothing
verifies. The verdict is part of the cached fold, which nothing ties to the key: replacing the key
leaves cards already folded as they were until the cache is cleared or `FOLD_VERSION` moves. Both pages draw his card with the relay's chips (via, kind, issues, a
relay's agent and task, when sent; `shared/inbox.js`), the words he answers quoted above his, and
the instructions folded until asked; `--json` keeps `kind: "user"` and adds `inbox`. The apps
need nothing: each machine they list is read from that Mac's own monitor, which holds that Mac's
key. Cases:
`agents::claude::inbox::tests` (samples checked by `aries-inbox verify`, good and bad),
`a_relayed_message_is_the_persons_turn_once_and_only_where_it_opens_the_turn` (both parse paths),
`tests/relayed_messages.rs` (every resume point, a later poll) and
`*_shows_a_relayed_message_as_his_card_and_a_copy_as_text`; the browser harness points
`ARIES_STATE_DIR` into each case's stores, so no case reads this Mac's key.

**A notice agent-accounts types is the tool's, and shown so, only when signed** (#s754, Hong's
option 2 on #s752: a new format "designed carefully so that it has clean structure for
agent-monitor to parse and present (instead of relying on hard-coded pattern matching)").
agent-accounts types a notice into each agent's pane: a move is coming, this session moved, a move
was called off, no account has room, there is room again. Each is one element,
`<agent-accounts v="1" kind at id on [from] [to] [until] sig>`, then a headline, notes, quotes
(`of="draft"` or `of="answering"`) and asks, one line each, then the closing tag. `sig` is the
first 32 hex digits of HMAC-SHA256 under the Mac's key, `$AGENT_ACCOUNTS_STATE/notice-key`, else
`~/.local/state/agent-accounts/notice-key`. The contract is agentdev-toolbox's
`agent-tooling/agent-accounts/docs/notice-format.md` (v1, toolbox 3a088cf), and `agent-accounts
verify-notice` is its reference check: `agents/claude/notice.rs` is built on the doc's six samples
and gives its verdict, reason for reason, on 36 cases. The Claude adapter takes one as the tool's
on a relayed message's terms: it opens the user turn at its first character (a turn that is
wholly one paste counts from the paste's), or it is a queued pickup's whole prompt (measured on
Claude Code 2.1.332: the queue's `enqueue`, the `queued_command` pickup, the queue's `remove`
absorbed mid-turn); its sig verifies; no sub-agent wrote it and its origin is a person's; and its
id is new to the session (`Replayer::notice_ids`, through the meta stream). A verified one is
`Block::AccountNotice` (`--json` keeps kind `user` and adds `notice`). It opens no turn: the work
after it, its duration and its answer speed count toward the turn before. Its own duration is added
to that turn's, which otherwise keeps the client's last (`NoticeMark`). Which duration is its own
goes by when the work BEGAN, the duration's time less its milliseconds:
- work that began before the notice is the work it followed, folded as ever. Claude Code writes
  that work's duration just before a notice it delivers as the work ends (measured on 2.1.332, a
  queued `wait`: 28 ms ahead, with a `dequeue` that names nothing), and ordinary queued prompts
  show it just after (2 to 16 ms);
- the first duration whose work began with the notice or later is the notice's, however short. A
  turn's clock starts a few ms ahead of its prompt's record (measured over one Mac's transcripts:
  typed prompts 9 ms ahead at the median and 55 ms at the first percentile, queued ones 10 to
  38 ms), so the slack is half a second;
- a notice picked up mid-turn has no work of its own and changes no duration.

An answer to a notice that opens the session is the session's, in its answer speed, and no turn's.
It is in no search
scope class, so `u:` misses it and a plain search finds it. It is drawn as a compaction is: in the
TUI a dim rule over what it says, on the classic page a folded divider with a tick in the turn
list, in the app shell a folded step with a tick in the Turns pane (from the turn index's
`notices` while the head is out). A copy, an unsigned notice and every notice from before v1 stay
the person's text. `agent-replay` and the monitor's route handler install the key's source
(`claude_notice::install_key_source`), and the browser harness gives every case's stores the test
key. Cases: `agents::claude::notice::tests`, `tests/account_notices.rs` (every resume point, the
2.1.332 pickup in either order) and `*_shows_an_agent_accounts_notice_as_the_tools_divider`.

**A message `agent-monitor relay` typed is its sender's, another session's message** (#s890; Hong's
#s819 asked for it to read "the same as x-session messages", and on 2026-12-07 showed one drawn as
his own bubble around a `pasted` box of raw envelope). The relay's envelope (above) reaches the
session as the person's typed prompt: measured over the 70 on the Mac they reach (Claude Code 2.1.334
to 2.1.337), each a `user` record of a person's origin whose text is wholly one paste that is the
element; none was queued. `agents/claude/relay.rs` reads it where the inbox and the notice are read,
on their terms (the element opens the turn, or the turn is wholly one paste of it; no sub-agent wrote
it, its origin a person's or none; a typed record or a queued pickup), and further: a `from-name`, no
attribute twice, a newline after the tag, nothing after its first closing tag, a body that is not
empty. Its attributes are unescaped (`& < > "`), and so is the writer's `&lt;` before the element's
own tag name in the body. It is unsigned, so it is never his and never `verified_body`'s: it becomes
`Block::PeerText` from its `from-name`, its body as `text`, and `relay` (`Relay`: `from_box`, `to`,
`via`, `id`, `task`, `note`, `reply`, and `typed`, the turn as it would have been shown), popping a
queued copy by `typed` as a prompt is popped. Pages draw #s79's card, its head saying "relayed from
<box> via <transport>" in place of "another session", with the task as a chip whose title names the
signed note (`shared/inbox.js` `relayHead` for both pages, the TUI's header `relay_head` after it),
and a reply only where it is not a note on that task. `--json` states it as another session's
message (#s901, Hong's option 1 on #s892, "Kind peer, like x-session messages"): kind `peer`, `from`
the sender, `text` the body, and `relay` the envelope's other attributes (`from_box`, `to`, `via`,
`id`, `task`, `note`, `reply`; left out when the envelope gave none of them), never the turn as typed.
Before #s901 it was the person's prompt as typed, kind `user`. An envelope typed without being
recorded as a paste (none of the 70 measured was) whose body holds a client tag such as
`<command-name>` folded to that tag's block before #s890, and is a `peer` line now too (#s894).
Being unsigned, an envelope a person pastes whole (to ask about one) reads as its sender's card too.
`TYPED_BY_A_TOOL` still names the tag, so none of it gives a file. Cases:
`agents::claude::relay::tests`,
`a_message_agent_monitor_relay_typed_is_its_senders_on_both_parse_paths`,
`the_envelope_folds_back_to_the_senders_message` (the monitor's own `envelope`, through the fold),
`a_relayed_message_is_a_peer_line_as_another_sessions_is`,
`a_relayed_message_is_its_senders_card_saying_it_was_relayed` (TUI) and
`*_shows_a_relayed_message_as_its_senders_card`.

**`agent-replay --field-coverage` is the other half** (#363): `--unknown` catches a NEW shape, and
cannot catch a KNOWN field going empty after a client update — a usage block that stops arriving
makes the cost a silent lower bound. Each adapter declares the short list its cost and cards read
(`COVERAGE_FIELDS`; Claude Code, Codex, the Antigravity CLI, Qoder and the QoderWork family), and
the report gives each field's fill rate per client version, flagging the newest version that
writes one clearly (`coverage::DROP`, 20 points) less often than the best version before it. Run
over a window (`--since 14d`), a drop is the news: a client update stopped writing something the
cost or a card reads. **A version is judged against its own ENGINE LINE alone** (#s855, Hong's
choice on #s861): reading a version as one client's past holds while one agent means one client,
and stops holding for a family that pools engines — Qwenwork picks an engine per chat, so a chat
on its bundled opencode engine is mirrored under the ENGINE's version (45.4% of 4,246 answers
carry `assistant.message.usage`, engine 1.18.18-beta-26111701) beside native chats under the
CLIENT's (0 of 1,058, client 1.1.71), two lines of one agent that each read as the other's past.
No choice of DENOMINATOR fixes it, which is why the fix is not a declaration: the counts never
pooled, being keyed by version already, so the defect was in the COMPARISON. `TranscriptAdapter::
coverage_line` answers which line a transcript belongs to (`None`, the default, is the one line
every other agent has), `Tally::record` keeps its meaning and `record_in_line` carries a line, and
`rows()` groups by (agent, field, line); the line rides on `Row` but is never emitted, the
`--json` row being built key by key at its caller, so that stream keeps its keys and values, and
with no line named the grouping is what it always was, down to the order. Where a line IS named a
field can have a row per line, so `--json` is no longer unique per (agent, field, version) — two
lines stating one version string give two rows — and the daily review, which keys a dropped row
`<field>@<version>`, merges them. The family answers by PROVENANCE — a transcript under one of
the mirrors this crate writes — never by the shape of a version string, since the projector
writes the family's ordinary shapes precisely so every reader takes a mirror as any other
transcript. An adapter that
pools engines without naming them keeps the default and keeps the defect: the report cannot tell
apart lines the adapter does not. Today the engine line sorts newest (18 beats 1 at the second
component) so the pooled comparison ran harmlessly; it fires the moment a native line outranks the
engine's, which a client 1.19 would, and that is the direction the cases are written in. **The
person's table shows one row per agent, field and LINE**, the line named beside the agent
(`qwenwork/opencode`). **Every left column is as wide as the rows actually shown**, floored at the
width it printed before (#s865): AGENT at 18 where a line is named and 8 where none is, FIELD at 46,
NEWEST at 12. So a box whose cells all fit prints byte-identically — which is NOT every box, and the
exception is the point: an `antigravity` box's AGENT column goes from 8 to 11, because 8 never fitted
that name and the old output was the misaligned one. That one needs no engine line at all, and is
old code newly exposed rather than a defect anyone lived with: the 8-wide column dates from #363,
but #s850 and #s851 of 2026-12-05 are what gave that agent declared fields and `qoderwork` its 9.
Two of the three widenings are load-bearing and each is named by the case that catches it when
mutated alone (`the_table_columns_line_up_for_a_box_with_two_engine_lines` for NEWEST's 12 against
an engine version of 21, `…_for_a_box_whose_agents_are_named_differently` for AGENT's 8 against 11).
FIELD's is the one no case reaches, since the longest name the adapters declare is 43 — of 36
entries across their five `COVERAGE_FIELDS` blocks, 22 of them distinct — so its WIDENING is
prophylactic and is not claimed as more. Its floor is held like the other three:
`a_table_whose_cells_fit_prints_the_width_it_always_did` compares the whole header byte for byte, so
all four fail it when removed alone, because a widening that crept in unasked would be as wrong as
the misalignment and nothing else would catch it. Per line because the table's NEWEST column names
a version and across lines there is no newest: the first attempt kept one row per (agent, field) and picked
by map order, which with no drop anywhere showed the native line's 0.0% of 1,058 while the same
field was written 45.4% of 4,246 on the mirrored one. Within a line the row shown is always the
version JUDGED, every row ahead of it being thin, so no preference beyond thin-gives-way-to-
well-counted is needed. The cases are
`two_engine_lines_of_one_agent_are_never_each_others_past` (the lines apart, the same counts
pooled, and a drop inside one line judged against that line's own past, which is set BELOW the
other line's rate so the assertion can tell grouped from pooled),
`two_engine_lines_of_one_family_are_not_each_others_past`,
`a_drop_inside_one_engine_line_is_still_shown_to_a_person` and
`two_engine_lines_with_no_drop_both_reach_a_person` (the last three end-to-end through the binary
over a store holding both lines). **Which records a row is asked of decides what it can catch**
(#s850): a row
asked only of the records that already carry what it watches has nothing left to count when the
field stops arriving, and the row VANISHES, which reads exactly like an agent nobody ran — so
Antigravity asks every `PLANNER_RESPONSE` for `input_tokens` and `output_tokens`, whose rate then
falls to 0, and asks only a step that reports usage which model spent it and which part was
cached. **The rule applies to Claude's own list, and the measurement decides which way** (#s857):
the 1-hour/5-minute cache split was asked only of the answers that WROTE to the cache, a sibling
inside the same `usage` object, and is asked of every answer that reports usage now — because the
split turned out not to depend on the write at all (measured over 1,312,997 answers, client
2.1.218 to 2.1.337: present on every one, the 1,058 that a sweep minutes earlier saw reporting
usage and writing nothing included), so widening costs no precision, where widening Antigravity's
`model` would have read a rate below one with nothing changed in the client. The share the narrow
population kept is the test: 0.99919 here, moving 0.01000 across the versions carrying
`MIN_RECORDS` answers or more, against the 0.2 a drop fires on, so the rate stays a client
property rather than becoming a workload ratio. **An agent whose records state no version gets
fill rates and no flag**: an agy step names
no client version, so its rows all key under `?` and the newest-against-the-best comparison has
nothing to compare — of six conversations measured on two boxes, the five up to 2026-11-13 carry
no `model` and the one after it does, exactly the move this report cannot flag and `--unknown`
does report, per session, as `model.unpriced`. An adapter that declares nothing is not read at
all: before #s850, `--field-coverage` over an agy transcript answered `read 0 transcript(s)`,
which was the Qoder, QoderWork and Qwenwork families' state until #s851 declared theirs. Those
three share one list per family, so what each leg rests on differs: Qoder was measured on a real
store; Qwenwork on a native store on one box and, on the other, only on the MIRRORS this crate
writes, which measure the projector and not the client; and QoderWork is DECLARED but unmeasured —
neither box has such a store, so its rows are a reading of the fold, not of a client. A row there
watches the path the COST reads, never a nearer one that would read full while the fold got
nothing: Qoder's `assistant.requestId` sits at 0 of 28 (0 of 3,602 over both stores) because the
client writes its id at `requestTokenAnchor.requestId` instead, and that 0% is the finding — a
standing 0 cannot FLAG, since the comparison is against earlier versions, so it is a line to read
and not an alarm to wait for. The declaration is held by `tests/field_coverage.rs`, whose agy case
counts the records each row is asked of, since that is the whole claim. **The row and the fold are
held to ONE path** (#s860, `the_qwork_usage_row_and_the_fold_read_one_path`): the family's
`assistant.message.usage` row and the accumulator its adapter hands out both read
`/message/usage` and nothing nearer, and they answer the same of every answer this session is
billed for — an answer reporting tokens, one reporting none, the real anchored shape, Qoder's
zeroed counts beside `usage.credits`, which the fold prices and a TOKENS-only reading of it called
uncredited, and the mirror's `usage.cost_usd`, the family's other declared money row, whose
absence had left the helper's stated-cost leg holding nothing. So a reader who teaches the cost a
nearer path without moving the row — leaving the
row reading full while the cost gets nothing, or the row at 0% while the cost quietly counts —
goes red instead of drifting. **Since #s868 the path is in ONE place**: `MESSAGE_USAGE` and the
accessor `message_usage` in the Claude `metrics.rs`, with the money leaves beside them as consts
(`credits`, `cost_usd`, the `cache_creation` split, a compaction's `compactUsage`), and every
usage coverage row reads through the same accessor and keys, so moving the path for the cost
moves the rows. What a const cannot stop is the fold ADDING a second read beside it, which no
record can show; `the_fold_names_its_money_path_in_one_place` reads the fold's own code for that,
against the const: every `"/message/…` string literal there, in any form, must be `/message/model`,
`/message/id` or the const's one definition, so a new path of any name fails it (the #s860 word
list missed `/message/spend`), and so does a deeper read of the usage object written out, which
belongs on the accessor; both reverse #s860's census on purpose, and its doc comment says why. A
`get("message")` chain, a `pointer("/message")` then `.get(…)`, another file, non-test code below
the test module and a path built at run time still go unseen; a cut that moved up fails it, since
the scan must reach the fold's last reader and both non-money paths. It also ties
the rows' `--json` names to the consts. Where they are MEANT to differ is asserted with each reason, since the row asks what the
CLIENT WROTE and the fold what THIS SESSION owes: a copied reply (#s683) is written here and
billed there; a `usage` object holding nothing the cost reads is present for the sweep and worth
nothing to the bill; and `billable: false` beside credits is written and deducts nothing, by the
published rule that a failed call costs nothing. A fourth is a clause rather than an assert, since
no single record can carry it: within one call the client repeats a cumulative usage on each line,
so two lines both count as written while the fold credits only the growth.

**A NATIVE Qoder or Qwenwork answer reports no usage at all, and that is the client's doing**
(#s860): both clients compute the four counts per answer — input, output, cache read, cache
creation — and write them only into their own log segments (Qwenwork 813
`model.response.completed` and 16 `turn.finished`; Qoder 3 `turn.finished` and 2
`fork.agent.completed`), never into the transcript a reader reads, whose one usage-sounding key is
`requestTokenAnchor`, whose three sub-keys are the same three on every anchor in both stores
(`request` and `response`, fixed 64-character hashes, and a uuid `requestId`) and are identifiers
by measurement: of the 9,381 values those 3,127 anchors carry, none parses as JSON or holds a
usage word. Reading those logs is ruled
out by coverage, not by taste. Counting a log session folder as a depth-2 directory under
`<store>/logs/sessions`, Qwenwork has 2,486 of them and Qoder 8; 4 and 2 name a session that has a
transcript; and 6 files in 4 folders carry counts under Qwenwork's logs, 2 files in 2 folders
under Qoder's, with 2,484 of Qwenwork's folders holding exactly one segment. So a cost joined from
there would exist for a handful of sessions and be absent for every other. The folder tally needs
that definition stated, because it moves with what you count — 2,488 at depth 2 under `logs`,
2,486 at depth 3 or 4, 4,971 directories holding files — while the files-with-counts figure
reproduced identically under every walk, and it is what carries the argument. It holds across
every extension, not just the `.jsonl` segments: the 4,970 `.log` and `.json` files beside them in
Qwenwork's log tree (388 MB in all, the largest file 209 MB; 403 MB with that tree's segments
counted in) carry no count key, nor do Qoder's 8.
**So such a session reads UNPRICED** (#s869, Hong's decision on #s864: "Mark it unpriced when
answers reported no usage at all, data-driven, INV-2 narrowed to say so"): still `0 in · 0 out`
and no figure, but `cost_partial` is set, so the footer says `unpriced`, the page's usage carries
`cost_partial`, and the monitor's ledger gives the session an entry with no known cost and the
marker, which makes every project or day total holding it a lower bound (`≥$x`). Before, a silent
answer entered no usage branch, the per-model map stayed EMPTY, `total_cost` returned `(None,
false)` from a loop with nothing to iterate, and `CostSummary::from_parts` made no summary of that,
so the session had no ledger entry and a total that left out a whole agent's spend read as
complete. `cost_usd` never moves (`design/qoder-credits-usd.md` INV-2, narrowed): only the marker
does, and only here. The trigger is narrow, and both of its facts are taken in the Claude cost fold
(`claude/metrics.rs`), which every Claude-format family uses:
- the session produced an answer that NAMES A MODEL: a record of type `assistant`, not a copied
  reply (#s683), whose `/message/model` is neither empty nor `<synthetic>`, the client's own
  API-error record. This is what keeps the rule off Claude: every Claude answer carrying no usage
  names no model (41,123 of 41,123 over 400 transcripts), while every native answer names one;
- and the fold never took a key out of reported usage. That flag is set where the fold itself
  reads, not from a list beside it, so a figure cannot exist without it: a token count (the
  1-hour split included) `usage_tokens` found, even at zero, under a name that names a model
  (credited to its bucket through `credit_to`; a compaction's counts at zero open no bucket and
  are marked through `usage_reported_for`), from an answer's `/message/usage` (a record naming no model goes to
  the last one named), an `advisor_message` entry of its `usage.iterations`, or a compaction's
  `compactUsage`; or a `credits` key (an answer's or a compaction's) or an answer's stated
  `cost_usd`, whatever the model. Counts under an empty name or `<synthetic>` report nothing,
  since no price table names either, so a session whose only usage is the client's `<synthetic>`
  API error, at zero, beside a silent answer is unpriced; a `cost_usd` in `compactUsage` is read
  by nothing and reports nothing. It is key PRESENCE, never value, so a reported zero stays
  priced, and so do credits under `billable: false`. Usage that merely looks implausible is not
  this case.

Nothing else changed in the cost. Measured with the v1.616.0 fold and this one over all 7,287
transcripts the format sweeps would read on this box (287 Claude sessions and their 6,949
sub-agents, 13 Codex, 5 Antigravity, 1 Qoder, 9 Qwenwork and their 23 sub-agents), each fold
reading every byte, the 8 that grew meanwhile folded again from one snapshot: 33 changed, the
Qoder session, the 9 Qwenwork sessions and their 23 sub-agents, each from no marker to unpriced
with no figure on either side, and no other cost, marker or token count moved. Codex and the
Antigravity CLI are out of reach, as they write no `type: assistant` record. (Antigravity's 5 read
unpriced under both folds, for a step that names no model, which is older and not this rule.) The
byte gate's frozen corpus has no session that fires. The two facts ride in the accumulator's
state, and `FOLD_VERSION` moved to 117 with them, so a metrics cursor, a durable session entry or a
ledger entry from before (the ledger's version holds the fold's) is folded again rather than
served. A cursor without the two keys would fall back to the pair that cannot fire. The cases are
`each_usage_shape_decides_whether_a_session_reported_anything` (absent, counts, zeros, empty and
no-count usage, each the others' control), `only_a_session_that_answered_reads_unpriced_for_reporting_nothing`,
`a_session_whose_only_answers_are_copies_has_not_answered`,
`one_reporting_answer_keeps_a_session_priced`, the three `reported_usage_*` cases (an advisor
iteration alone, which once tripped `finish`'s assert; counts under a real model against
`<synthetic>` and an empty name; and what a compaction reports), `tests/reported_nothing.rs` (a metrics cursor at
every line and a session restored from its own records at every resume point, through the Claude
and the Qwenwork adapters), and in the ledger
`a_session_that_answered_and_reported_nothing_is_a_lower_bound`, which also replaces an entry as
the 1.616.0 ledger wrote it.

The channel is `claude-replay-engine/src/unknown.rs`, re-exported through `engine/seam.rs` as
`note_unknown`/`UnknownAt` so all three families and any third-party adapter report the same way.
It costs nothing when nothing is new: a recognised shape never reaches it, because the adapter's
own `match` answers first. It never holds content — a kind, a name, a count, a version and one
locator, safe to paste into an issue.

**It sweeps every store, whatever directory it runs from** (#276 — it used the viewer's cwd-scoped
discovery and scanned nothing from `/tmp`): the newest 200 transcripts machine-wide, or with
`--since 1d` every one modified in that window, and `--json` gives one object per row
(`agent, count, where, name, version, example`). Sub-agent transcripts are swept beside the
sessions (#s370; `--field-coverage` too): half the refusal notes and sandbox attachments one
machine held were in sub-agents alone, where a 2.1.310 shape went unreported for two weeks. A
Claude sub-agent's row names its ROOT session as the example. It also names every MODEL that produced tokens
with no price in `claude-replay-engine/pricing.json` (`where: model.unpriced`, counted in sessions):
that session's cost silently becomes a lower bound. A model its adapter calls deliberately unpriced
is left out (`TranscriptAdapter::deliberately_unpriced`, #s671: Qwenwork's routing modes, `mode-` and
32 hex digits, which its gateway resolves to a model it never names); its cost still reads unpriced.
And every FILE a store holds that no reader can
open (`where: store.unread`, #s385, Hong's choice on #s384): a Codex rollout with an ending nothing
reads, named by that ending, or a `.jsonl.zst` that does not decode, counted in files, the example
its path. Codex compressed 3,416 of one machine's sessions to `.jsonl.zst` (#s383), and discovery
passed over every one for a month without a word. **The person's table lines up as
`--field-coverage`'s does** (#s875): the agent, name and version columns are as wide as the rows
shown, floored at the 10, 28 and 10 they always printed, so a box whose cells fit prints what it
printed before; WHERE keeps its 18, a closed set whose longest word is 17. Three cells overflowed:
`antigravity` (11), that adapter's own names (up to 46) and an opencode mirror's engine version
(21). No program parses that text (the daily review and the canary read `--json`, which this left
byte-identical; the byte gate renders no sweep; the two older cases that read it use `contains`), so
the floors are kept for the reader, and they also keep each header word in its column over a column
of `-`. Mutated one at a time, in `tests/unknown_sweep.rs`:
`the_table_columns_line_up_for_a_box_whose_agents_are_named_differently` catches the agent and name
widenings, `…_for_an_engine_version_longer_than_its_column` the version's, and
`a_table_whose_cells_fit_prints_what_it_always_did` every floor.

An internal daily review reads both sweeps and queues what it finds; it is part of the owner's
process, not of this repository (its notes are imported at the end of *Releasing*).

## Test scratch
Tests build their scratch under `std::env::temp_dir()` — ~100 call sites across the
crates — and `.cargo/config.toml` points `TMPDIR` at the workspace's own `target/`,
so all of it stays inside the repo and `cargo clean` (or `scripts/sweep.sh`) clears it
(#164). It used to land in macOS's opaque `/var/folders/…`, which nothing sweeps: 8,014
directories and 267 MB had accumulated there. A full run leaves ~3.4 MB — except the browser
harness's roots (`cr-browser-follow-<pid>-<case>`, `cr-browser-state-<pid>`,
`chrome.noindex/cr-browser-chrome-<pid>-<n>`), one per case per run and ~0.3 GB for a walk over a long
session. A case that PASSES removes its own as its `serial()` guard goes (#s142: a day's suites
had left 741 of them, 13.6 GB); a failed case keeps its root for diagnosis, as `CR_KEEP_SCRATCH=1`
keeps every root (where `scripts/browser-suite.sh` moved the scratch under `/tmp`, it moves a
failed case's root to `target/browser-suite/kept/` before it removes that folder). The root holds each monitor's stderr (`monitor-<port>.stderr`, #s410): its
refusal lines, and every owner wait of Codex native mode that refused or took over a second (the
harness sets `AGENT_MONITOR_TRACE_OWNER`), which a native-mode case failing under load needs. What is left the sweep prunes by the LIVENESS of the pid in the name, not by
age (#205: the age rule had kept 43 GB of them after one day's runs); a running suite's roots are
never in range, so the sweep (or `scripts/sweep-scratch.sh` alone) is safe beside a live run. Everything else goes by age.
Scratch inside the repo is scratch inside a GIT repo, so the same file sets
`GIT_CEILING_DIRECTORIES=target` — a fixture that shells out to `git` sees no
repository, exactly as it did in the system temp. A test that spawns a `tmux`
server must hold the `Server` Drop guard (`tests/tmux_smoke.rs`), or a failed
assertion strands the server and whatever runs inside it.

## Releasing
After each completed CODE task (docs/design-only changes need no release), release with
**`scripts/release.sh <version> --subject "<what shipped>" [--message-file <body>]`** — the
one mechanical path (#200): a clean tree on main that origin/main is an ancestor of; the
version guard (`scripts/release-check.sh --next <version> --fetch`: refuses a version at or
below the highest tag on either side, or one already tagged, unless `--allow-backwards`, which
is printed); the bump of `[workspace.package] version` and nothing else (the SECTION — a naive
`^version` match hits `version.workspace = true` first, which is how a release once moved main
from 1.259.0 back to 1.258.0 while another tree was releasing); `cargo build` for Cargo.lock;
the gates; the release commit and the signed annotated tag, the commit verified before the tag
(a failed commit with the tag commands still running once shipped a tag pointing at the wrong
commit); the push to `origin main`, then the tag — the tag push triggers the Release workflow,
which publishes binaries and bumps the Homebrew tap (`tanghong123/tap`) — then the post-release
hook when this machine has one (below). `--dry-run` stops after the gates. CI's `version guard`
job runs the same check on every push to main (the workspace version never below the highest
tag; a release commit names its own version and owns its tag), and the Release workflow refuses a
tag that does not name the workspace version, so a release cut by hand is still refused where it
went wrong before.

**Then sweep: `scripts/sweep.sh`.** A version bump changes the metadata hash of every
crate and every test/example/bin target, so it mints a COMPLETE new set of artifacts and
orphans the previous one — and cargo never garbage-collects `target/`. Releasing per task
without sweeping is what grew `target/` to 64 GB (241 hash-variants of the engine rlib,
345 of the root test binary) against ~200 MB of live artifacts. The script asks cargo which
units the real gates need (`--message-format=json`, dev `--all-targets`, release, and `clippy
--all-targets -D warnings` with and without `--all`) and deletes only what none of them names:
files in `deps/` and `examples/`, each unit's folder under `build/` (#s840: cargo 1.100 keeps a
unit's whole output in `build/<package>/<hash>/`, which on denali was 54 GB of a 59 GB `target/`
the old sweep never saw), and each `.fingerprint/` folder whose hash no kept unit carries (never
by age: cargo dates the folder when it makes it). cargo names a binary, an example and a
workspace library's rlib only by its copy in `target/<profile>/`, a hard link on Linux and a COPY
on macOS, so its hashed file is found by inode or by its bytes (the sweep before dropped every
workspace rlib, and the next build compiled the workspace again). A profile whose build failed
is left whole, and each profile is pruned under cargo's own lock files. So those gates cost no
rebuild after it — run it right after the build and the next one is still warm. What they do not
build is not kept: the browser suite's `codex-native` monitor and its test binaries, `cargo doc`
and CI's `cargo test --all`. `--dry-run` first if in doubt.

`origin` (GitHub) is where the code is developed, where releases are cut, and where issues are
filed. Steps specific to the owner's environment are not in this repository: `release.sh` runs
`~/.claude/claude-replay/release-hook.sh` when it exists, and their notes are imported below. On
a machine without them, a release ends with GitHub and the public tap.

@~/.claude/claude-replay/internal.md

## Teammates' pull requests land without the owner
Most of this repository is the owner's; teammates contribute now and then by pull request (or by a
merge request on the owner's mirror, which the internal notes cover). **The owner is not in the
merge path** (owner, 2026-10-16): the owner's agent reviews a teammate's change and, when it is low
risk, approves and lands it under the owner's account without asking, once all three hold:

1. **Reviewed twice.** The agent's own review: the gates below, the browser cases the change
   touches, and an iOS Simulator walk for a phone UI change. Then an independent review of the exact
   head commit by a fresh subagent or another agent, never the session that lands it. Every thread
   on the change is answered. For a change to page code the whole browser suite runs ONCE, on
   Linux (`scripts/browser-suite.sh`), on the head that lands (main merged in), and a review round
   before that runs the cases the change touches there, or leans on CI's browser legs on the change
   (the owner, 2026-11-18, then 2026-12-04, #s833). The cases with a macOS half
   (`scripts/browser-mac-only.sh`) run on a Mac only for a change to macOS-specific code; the
   recurring task #s837 runs them on main once a day.
2. **Green.** CI passed on that exact head: `fmt · clippy · test`, `secrets · blocked emails`,
   `version guard` and `browser (real Chrome)`.
3. **Current.** main is merged in (or the branch rebased onto it), and the result is still green.

Then approve, land it fast-forward only under the landing lock, post a note on the change naming the
reviewed commit and the checks, and close its review task with what landed. One review task carries
the change from first review to landing, every task about it tagged `mr-<n>`: see the taskq skill's
`references/merge-requests.md`. Requested changes go to the author as findings on the change, never
to the owner; the owner hears of a disagreement only when a second round still has one. A change
that cannot land fast-forward gets main merged into its branch first, then lands fast-forward: never
a server-side merge commit.

**Still the owner's** (narrowed by the owner's ruling of 2026-11-20 on aries#s264: a reviewed,
green change lands unless it loosens access or a check, changes auth, secrets or a contract beyond
what the owner decided, or removes a feature). Review it, then bring it to the owner in one line
instead of landing:
- a change that loosens access or a check: one that opens a port or a network path, widens what an
  unpaired or remote client reaches, or loosens or removes a check in CI, a workflow or a gate
  (`.github/`, `scripts/gate/`, `.gitleaks.toml`) on a contract that is not changing. A change
  that only tightens access is the agent's;
- authentication, pairing, the file gate and its capability stamps, or secret masking, changed
  beyond what the owner decided;
- the public contract (CLI flags, the `--json` streams, the on-disk formats other tools read),
  changed beyond what the owner decided;
- removing a feature;
- releases, version numbers and the Homebrew formulas, which keep this repository's own rule.

**The owner's choice on a change covers landing it as chosen** (the same ruling): once an
independent reviewer approved the exact head and CI is green on it, note the decision on the change
and land it, with no second request to land.

**A first-time contributor's** fork PR needs its workflow runs approved in the GitHub UI: approve
them only after reading the diff for changes to workflows or anything that reaches secrets, which is
part of the review. CI must run and pass BEFORE the merge. Never `gh pr merge --admin` past pending
checks: the pre-push hook cannot see a server-side merge, so CI's guard job is the ONLY identity
check on that path (#16 leaked a work email exactly this way; the accepted commits are
sha-allowlisted in ci.yml).

## Gate every change on
`cargo fmt --check`, `cargo clippy --all-targets` (no new warnings), `cargo test`
(runs BOTH crates via workspace default-members; deterministic — no terminal needed;
the tmux e2e is opt-in), and `scripts/gate/gate.sh` printing `BYTE-IDENTICAL: PASS`
(fixture data lives in `$SC_GATE_DIR`, default `~/.cache/claude-replay-gate`; intentional output
changes are verified line-by-line then re-baselined — see `scripts/gate/README.md`).

For adapter event-mapping changes, also follow
`docs/adapter-rendering-validation.md`: render a minimal Claude-shaped reference and the target
agent transcript through the same binary/options, compare their semantics under default and
`--full`, and keep all agent-specific normalization inside the adapter.

## Layout
A Cargo **workspace** with eight library/binary crates, layered for multi-level reuse
(#71, #87): engine → agents → core (facade) → present → {tui, html} → the root binary
crate — plus `claude-replay-browser-tests/`, a member deliberately kept OUT of
`default-members` so its headless-Chrome dep never reaches an ordinary build — plus
`vendor/mdrev/`, the PINNED mdrev release (#274): data only, versioned as the release it holds,
and a dependency of `claude-monitor` alone — plus
**`claude-monitor/`** — the machine-wide session index (#98): a loopback web service whose
page is the app shell; scan/state/cards in `src/index.rs`; lazy population — a session's durable
entry (at the monitor's OWN root, `~/.cache/claude-monitor`) is written by VISITING it,
never by a sweep. It is **lib + bin**: `src/lib.rs` exposes `index` (the scan and the send
DECISIONS), `consent` (grants + the passcode), `cost`, `state`, `control` (the pairing
token and the two send transports, #133), and `routes` (THE route table, #47: the API arms,
the assets and the service fallthrough). Each
crate re-exports the lower layers' modules at its root (`crate::model`, `crate::present`,
…), so moved code reads unchanged. One shared version: bump `[workspace.package] version`
in the root Cargo.toml — the single spot per release.

**`claude-replay-engine/`** — the agent-FREE machinery (#87 step 3): the data model, the
fold, sessions/stores, the follower, the discovery vocabulary, the `TranscriptAdapter`
trait, and `seam` — the audited contract adapter code builds on. A third party adds an
agent against this crate alone.

**`claude-replay-agents/`** — the built-in adapter families (`agents/{claude,codex,
qoderwork}/{model,metrics,discover}.rs`), their `TranscriptAdapter` impls, and the
`REGISTRY` slice. The crate boundary + the `agents_import_only_the_seam` audit keep
family code on the seam. The machinery-with-real-adapters integration tests live in
`tests/engine_integration.rs` (a dev-dep cycle would compile two engines inside engine).

**`claude-replay-core/`** — the FACADE: engine wired to the agents' registry, presenting
the same API core always had (`adapter()`/`adapters()`, registry-driven discovery
(`detect_agent`/`resolve_any`/`candidates_all`), `Transcript`, the `parse_session*`
dispatchers; everything else re-exported from the engine). **No** TUI/HTML/CLI deps
(only `serde`/`serde_json` + `anyhow`, and `libc` on unix for the process probes); the crate
boundary enforces "core is presentation-agnostic".
**Which sessions a live process runs now is core's** (#s889, for agent-metrics' badge, agent-metrics
#s1754): `session_processes::SessionProcesses::scan()` looks once, through `probe` (the monitor's
bounded runner and its `ps`/`lsof` parsers, moved here so both share them, its `None` never read as
an empty answer), and `liveness(agent, id)` answers `Alive` (each process's pid and `lstart` start),
`Ended` or `Unknown`. A Claude process is tied by its verified record (`claude_registry`, moved here
from the monitor), a parked pane's record (#s294) to no session, and only while the job's engine is
seen running the session its eight digits begin; a Codex one by the rollout it holds open. A Claude
process is a `claude` in any case but the desktop app's own `…/Claude.app/Contents/MacOS/Claude`,
or an interpreter running a `claude` or Claude Code's `cli.js` (npm). `Ended` is earned: only
Claude answers it, and only when every probe answered (a starts `ps` that leaves out the look's own
pid gave no answer) and every Claude process that could run this user's sessions was tied (root's
counts; a look as root ends nothing), since one untied process could be running any session; Codex
is alive or unknown until its processes that run a session without holding its rollout open are
measured. `SessionProcesses::reads_ended(agent)` names the agents a look can end at all (#s898),
so a caller tells a look that could not tell (an untied process, a probe with no answer) from an
agent it never reads ended; a test holds it to what a look that tied everything answers for every
registered agent. `SessionProcesses::current_session()` names the session the calling process runs
in, from the variable its agent puts in every command's environment (`CLAUDE_CODE_SESSION_ID`,
`CODEX_THREAD_ID`), the nearest agent up the parent chain deciding where both are set (one bounded
`ps`; no answer is `None`), and `session_of(transcript)` the key a look answers a transcript's
session by: a Claude transcript's name, a Codex rollout's head through the look's own reading, none
for a Claude sub-agent, which runs in its root's process (#s898). Measured: the variable named the
nearest `claude`'s record, and 18 live records named sessions whose transcripts bear their names;
Codex's half is agent-metrics' reading, with no Codex on the machines measured.
- **Shared engine** (agent-neutral): `model.rs` the `Block` data-model vocabulary + block
  classification (`block_kind`/`fold_key`) · `engine/` `replay` (the L2 `Replayer`/`Shaping`
  fold + `parse_stream` driver that *builds* blocks) · `message` (L1↔L2 log) ·
  `session`/`index` (`Session<BV>`/`BlockStore`/`BlockAccess`/`SessionIndex`) · `tier_b`
  (off-heap/on-disk block backing) · `tasks` · `builder` (`SessionAccumulator`) · `path`/`time` ·
  `metrics.rs` the `Metrics` value + pricing · `discover.rs` the `Candidate` type +
  `detect_agent`/`session_cwd`/`session_id`/`subagent_source`/`resolve_any` ·
  `follow.rs` incremental `FollowParser` (drives `engine/elide.rs` + `LineSource` — the bounded eliding reader, #193) · `tail.rs` byte-offset tail · `agent.rs` the `Agent` enum ·
  `source.rs` a transcript's BYTES whatever form its store keeps (#s383: Codex compresses a rollout
  untouched for seven days to `rollout-….jsonl.zst` and decompresses it on resume) — every content
  read goes through `open`/`stream`/`len`, in the JSONL's offsets, and a session's id through `stem`;
  only a "did it change" check may read the file's own metadata ·
  `adapter.rs` the `TranscriptAdapter` trait + `adapter()`/`adapters()` registry (the one per-agent seam)
- **Per-agent adapter families** (`agents/<agent>/`, symmetric, each feeds the shared engine):
  `agents/{claude,codex}/model.rs` (tokenizer + `Shaping`) · `agents/{claude,codex}/metrics.rs`
  (token/cost folding) · `agents/{claude,codex,qoderwork}/discover.rs` (that agent's transcript
  store). A new agent = a `model`/`metrics`/`discover` family under `agents/<agent>/` + one
  `impl TranscriptAdapter` row in `adapter.rs`; the shared engine is never touched. Agent code
  may reach the rest of the crate ONLY through `engine/seam.rs` — the audited adapter contract
  (`agents_import_only_the_seam`); anything an adapter newly needs is added to the seam
  deliberately (#87). Each adapter owns its test suite (the byte-identical equivalence gates
  live in the `model` families); `model`'s tests are the agent-neutral ones only
  (`block_kind`/`fold_key`, `relativize`). **The QoderWork family serves an agent DERIVED from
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
  as any other transcript. The family's listing brings the mirrors up to date (at most every 2 s)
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

Also in core (beside the vocabulary they index): `fold.rs` the `FoldPolicy` (clap-free
`from_flags`; the CLI bridge is `Args::fold_policy`) and the agent-neutral diff-row model
`diff` (`DiffKind`/`DiffRow`/`DiffGroup`/`diff_row_groups`/`line_diff` + `base64_decode`).

**`claude-replay-present/`** — presentation SUPPORT, frontend-agnostic: `cache/` the session
residency cache (`SessionCache` over a client-built `Entries` provider (#167) — `PerSession` /
`SingleWriter` / `Transient` (`--no-cache`) — registry + TTL reaping, `SharedSession` + the
cursor-pull protocol, tier-b spill wiring) · `present.rs` the plain-text summary formatters (spawn
chips, tool display names, edit summaries; re-exports core's `summary` phrasing) · `highlight.rs`
the syntect highlighter (returns ratatui `Span`s — the shared span vocabulary; ratatui is a
types-only dep here, no terminal backend) · `sys.rs` (`deduce_stem`, `reveal_in_file_manager`, and
where a RUN puts its own directories — `run_dir`/`reclaim`, client-side on purpose: the cache owns
only the SHARED root) ·
`args.rs` the shared `Args` options type (plain data; the `cli` feature adds the clap derive —
library consumers stay clap-free).

**`claude-replay-tui/`** — the terminal frontend: `view.rs` state machine + draw
(TestBackend-testable) · `app.rs` terminal + input · `render.rs` blocks → styled ratatui lines ·
`markdown.rs` md → ratatui lines · `wrap.rs` wrapping · `theme.rs` styles · `picker.rs` fuzzy
session picker · `clipboard.rs`. Only `app`/`view` are public.

**`claude-replay-html/`** — the HTML frontend, no terminal deps: `html_export/` (`mod.rs`
render core · `bundle.rs` the `--dump-html`/`--dump-all-html` offline writers · `serve.rs` the
`--html` live server, which always tails; it serves over a loopback HTTP server since a
`file://` page can't `fetch`) → one self-contained `.html` (fixed shell + `html/export.{css,js}` embedded; Rust
emits a JSON block stream, the JS renders it). Every page reaches the browser's stores only through `crPageStore`
(`html/page-store.js`, emitted ahead of `export.js`); `--no-storage` swaps in `page-store-memory.js`
for a frame sandboxed without its origin, where every store throws and a host's lint flags the names,
and `a_no_storage_page_names_no_browser_store` holds every other page source to naming none (#s124).

The stream is **append-only almost always, and the exception matters** (#165). A live delta
carries `changed_from` — the index from which records were REWRITTEN — and the one thing that
routinely makes it non-zero is a QUEUED prompt being picked up: the marker for it disappears and
every marker still queued behind it shifts up a slot, so `[…, queue"second", queue"third"]`
becomes `[…, queue"third", user"second"]`. Record ids are `b{n}` from a positional counter, so
after that rewrite the SAME id names a DIFFERENT record — an anchor held across it resolves, to
the wrong thing, rather than failing loudly. Anything that assumes the tail only grows (a
viewport anchor, a height cache, an incremental index) has to survive this.

**A tail-first open is the other way the records change** (#314, `design/tail-first-open.md`, the
owner chose option A): the app shell's first pull asks for the last 512 KB of the committed log
(`tail=`, honoured on a log over twice that), draws it, and reads the head behind it. Until it lands,
the head's slots hold the one `PENDING` placeholder and the projection shows them as a short "Loading
earlier turns" card — the page goes no further up, as a chat app's history does. The head replaces
the placeholders IN PLACE (record indices never move), but the engine's items are UNITS, so the
landing is a PREPEND: `recordsChanged` takes `{from, shift}` and translates the reader's `P0` to the
moved index space (a reader on the card re-anchors on the turn below it). Without that, the anchor's
key is found at a new index, which reads as the #165 identity shift and falls back to a position
`shift` units wrong. The history records the shift, and the sandbox counts the landing as part of the
open. **The landing waits for a STILL view** (#340): on iOS a fling glides on for seconds after the
finger lifts — scroll events, no input — and an offset written into the glide does not stick (it
carries on from its old offset, which in the landed page is a turn near the start; the owner's export
read turn 4, then bounced to 82). So `updateRecords` holds a prepend, and every later snapshot with
it, until `Viewport.whenStill` (no scroll event for 200 ms, no finger down, and two reads 50 ms apart
agreeing); `a_phone_fling_keeps_its_turn_when_the_head_lands` emulates the glide on a 16 ms timer.
**The engine writes nothing into a touch glide** (#372, `design/virtual-window-framework.md` §4.3):
from the finger's first `touchmove` (#s25: a TAP is not a glide — it began at `touchstart`, and a tap
that opened the phone pane re-anchored the reader turns back) until `whenStill`, a correction is absorbed into the top pad (`padDebt`, carried by
`contentTop`) or, if the pad cannot hold it, yielded; estimates and the tail wait, and so does a
head landing (`updateRecords` holds on `viewport.touchGlide` as well as the scroll clock, which hears a
glide only as fast as its events arrive — `a_phone_fling_heard_late_still_holds_the_head`); one
`settle` write pays the debt once still. The owner's export (`fixtures/history/phone-jitter-app.json`, the turn
swinging 444↔405) replays in `sandbox_phone_jitter_app_replays`; a touch gesture replays as an
iOS-style glide (`harness::touch_glide`: offset writes from the glide's own position with a scroll
event per frame — without that event a headless tab hears the glide lazily, which invents failures).
The preview pane remeasures the transcript only when it changes the transcript's WIDTH (#s25,
`paneLayoutChanged` in `session-view.js`): on a phone and below 1180px it is an overlay, and a remeasure there
only threw every measured height away (`a_phone_reader_who_opens_a_file_and_closes_the_pane_…`).
While the head is still coming the phone's Turns count is the highest turn NUMBER drawn (#342). The
classic page never asks for a tail and is unchanged. **The head comes in ranges** (#s274, Hong on a
phone over the tailnet: the head climbed to 48% and fell back to 1%, again and again, because one
`/records` read of it restarted from the top after every drop): `RecordStore.loadHead` reads at most
`HEAD_PIECE_BYTES` (1 MiB; `?headPiece=` for a case) a range, parses each record as it completes and
starts the next range at the first record it has not finished, so the progress only climbs. **A
`/records` reply is always whole records** (`RecordStore::read_records`): an end inside a record is
carried on to its end and a start inside one is refused (400), because secret masking (#365) reads a
JSON string's quotes from the first byte of a reply; a reply cut inside a record carried a private
key's body to the phone unmasked (`a_masked_piece_of_the_record_log_shows_no_part_of_a_secret`). A
409, a head that does not parse or one whose count differs starts the session over
(`app_shell_head_cut_mid_transfer_goes_on_from_the_record_it_was_reading`). **The turn index**
(#s276, `design/slow-links.md` stage 1) is the log's map: a sidecar `records.index` beside
`records.jsonl`, one JSON line per committed record (its offset and a fingerprint; a turn opener's
number, kind, label, time, sender and quoted reply; its tool calls by name, nested ones included;
a compaction's head; the paths it offers with their stamps; its artifacts), read off the RENDERED
record by the page's own rules (`turn_index.rs`). It grows in `RecordStore::put` and is cut in
`cut_to`, the one seam every cut of the log goes through; a log from before it, or one that grew
while it lagged, is indexed from the log at the next read (117 MB in 0.22 s, measured). `/turn-index
?session=&epoch=&upto=` answers for the records BELOW `upto` exactly, since a turn can straddle the
head's boundary (409 on a stale epoch, masked and gzipped like `/records`). The page asks for it
beside the head and uses it only while the head is out: the Turns pane lists every turn and
compaction (those still coming marked `outline-turn-pending`, a tap on one held until it arrives,
unless the reader moves first), and the turn count, the tool letters and counts, the artifact
roster and a link to a file the head offered are the whole session's
(`app_shell_lists_the_whole_session_before_the_head_lands` reads them held, then landed, and
compares). Search still reads the records (stage 3). Without the index (a refusal, five failed
reads) the page reads the tail as before (`a_phone_tail_first_open_counts_the_whole_session`
refuses it). **Records by turn** (#s277, `design/slow-links.md` §6, Hong's #s279: stage 2) is every
reader's path: first a reader's across a network, and the desktop's too since #s769 (D3's second
half, §6.7); `?windowed=0` gives a case stage 1, which is also every page's fallback when the index
cannot be read. When the index lands, the card gives way to the units every earlier turn will
make, keyed as they will be: the index reply carries each record's kind, commentary bit and id
(`facts`), and the page's own `buildUnits` groups them (`Projection.stub`); a unit owes (`owed`)
until its last record is here, and is a PLACEHOLDER (`placeholderUnit`, `placeholderAt`), which the
engine draws at its height in the sums (margins included), never measures and never learns from,
refitting the mounted ones wherever the applied estimate moves — except a group of steps that reaches
into the tail (`live`: a tail that starts mid-turn holds no prompt), the live turn's, drawn with what
has arrived; the landing tells the engine its new key (`renamed`), found by its first record. The store reads the head turn by turn from the index's map
(`startReads`): a jump's turn first, then what the window shows (`wantWindow`, after every
transaction), then the rest from the tail backwards, in pieces of `headPiece` whose records must be the
ones the facts describe (else the session starts over), each waiting until the page takes it
(`takeFills`). A read in that background order takes the untouched turns before its own with it, one
range of at most `SPAN_BYTES` (256 KB; `?spanBytes=1` reads a turn at a time for a case), each ending
where the next begins (#s785: one request per turn made a session of 10,000 small turns 4,873
requests and over four minutes on a desktop); a turn the reader asks for is still read alone. A turn
is read as its last record lands, before the page is told, and the head ends once every turn is read
and every piece taken, whichever comes last (`endIfRead`, #s789: marked after the range's stream
ended, the last piece went in with its turn unread and the head never ended, so search stayed on
Enter). A fill is a rewrite in place of its own units (`Projection.fill`; a records change
naming its run, `{from, to}`, redraws only that run); one that would redraw a mounted unit at or above
the reader waits for a still view and no thumb held (D5). The pieces waiting go in in one pass, and
what they change beyond their units (the task and agent targets, a link or held jump that can land,
the panes, the filter and search) is worked out once for the pass (`afterFills`, #s769: a desktop
reads the whole head, and about 260 pieces of a 147 MB session each working out the task targets
over every record held were one 3.5 s task; `pieces_that_waited_go_in_together_and_the_targets_are_worked_out_once`
counts them). A turn tap lands at once on its placeholder;
a record jump (a task, an agent, an artifact, a link) reads its turn and lands when its unit is whole,
unless the reader moves first (`jumpOrFetch`, `owedRecordFor`). While the head is out the index answers
for the records below `upto` and the scans only for those above it (`scanFrom`). The pending card is
an estimator kind of its own (it used to teach the process mean). A measure the observer delivers late,
after the reader scrolled into a pad, mounts the window where they are. **A reader across a network
keeps about 16 MB of the head** (#s285, §6.6; Hong on #s290, for a phone's memory: "Read up to about
16 MB, then only what I visit"; a reader at the monitor's own machine reads the rest behind it, as it
held every record before #s769, `KEEP_BYTES_HERE`): the
background read stops before the turn that would take the head's reads past `KEEP_BYTES`
(`?keepBytes=` for a case), every ask lapses after each transaction except what the window shows and
the jump still waited on (`unwant`), a read starts once every ask made with it is in, and after each
fill the read turns farthest from the reader go back to `PENDING` (`dropFar`, the store's `drop`),
placeholders again under their keys at their measured heights: the sums do not move and nothing
mounted is redrawn. Never a turn within twice the window's reach, the read in flight, one with a piece
waiting to go in, or the head's last turn when the tail goes on with it. The counts, search and the
filter answer for those records from the index and the server, so a drop changes none of them; the
filter remembers what it opened (`filterSeen`). A task's "Go to the turn" trusts a held record only in
the tail and otherwise asks the server's search for the latest record naming it, by its subject or
`#<id>` (`findTaskRecord`; a TaskUpdate carries only the id). A
head under the budget is read whole, as before. The cases are `tests/records_by_turn.rs` (ports
2770–2779, 2782–2784, 2785–2789 and 2790, with a shim that queues the head's reads). **Search on
the server** (#s278, `design/slow-links.md` §7, stage 3): while a records-by-turn head is out, search
runs on Enter and the server answers for the records below `upto` (`/search?session&epoch&upto&q`,
the page's structured query — needle, whole words, class mask, resolved tools — never the box's
grammar, which stays the page's); the page counts the rest and sums (`remoteFound`: text and the
filter keep an answer each, dropped with the index; "Searching…" until it lands, and after five failed
asks, a 409 included, "earlier turns not searched"), the filter's matches include records still on
their way, a step onto an unfetched hit reads its turn and lands on its mark (`landHeldJump`), and a
step while the answer is out waits for that answer unless the reader moves or starts another search
(`stepWhenFound`); any search a control starts submits the box as it stands. The server's matcher
(`html_export/search_match.rs`) is `shared/search.js`'s matching half ported literally, and
`parity_with_the_page` runs both (node) over the rendering audit's corpus and edge records for 4,000+
queries; the reply quotes no text, and a client the mask policy covers (#365) is searched over masked
records (`Request::masked`), or its counts would read a masked secret back. The rest of the slow-link
work is `design/slow-links.md`.

**`claude-replay`** (root) — the thin assembly crate: clap CLI (`run_viewer`), `jdi/` the
**`agent-jdi`** binary (unattended-run supervisor; see `src/jdi/DESIGN.md`), and compat
re-exports so `claude_replay::model`, `claude_replay::tui::app`, … keep their old paths.

The viewer's phased plan (P0–P8) is **built** — see `DESIGN.md` for the design
notes and the open backlog. Borrowed ideas are credited in `ATTRIBUTION.md`.
