# The app shell

How agent-monitor's page is built: the session view and the app around it, how they share a window, the sidebar head, the generated stylesheets, the shared modules, the kit and the node contract. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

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
the list at a width; the app's phone rules read `app-drawer` and `view-phone`,
the view's `pl-phone` said again on the page's root, #s1245); the app lays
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
**⌘K follows the list while it is open** (#s1424, `app-mount.js`): each answer of the index draws
it again (`redrawJump`), the choice kept by the row's key (the first row until an arrow moves it),
a focused row's focus too (the search box once that row is gone), and the scroll with them; typing
takes the results to their top. A drawing that reads the same writes nothing, and none the list
asks for is drawn under a finger or a held button, for up to 5 s (`page-performance.md`). Until a
list has come (`listHasCome`: any answer of one monitor; over several machines, one of them has
answered) it says it is reading, that no machine has answered, or that the reading failed
(`tests/jump_no_match.rs`; over two machines, `tests/kit.rs`).
Under the names it lists what was said in recent sessions, from a server that can search that (#s1437):
`docs/notes/search-in-conversations.md`.
**The app's toast is there to be read** (#s1423): it stays 1.9 s, then 60 ms more for each character
past 40, 12 s at most (`toast-time.js`), and is as wide as its words, up to the window less 16px a
side and 560px (`production.css`).
**The sidebar head is TWO LINES by construction** (#223): the brand takes the first, the controls
take the second and wrap within it. They never share a row, at any width. Below `SIDEBAR_TIGHT`
(272px) the shell wears `sidebar-tight`, which squeezes the head's padding, the gaps and the glyphs
so all five stay inside the sidebar at its 232px minimum (#210). Nothing is hidden at any width; a
new control in that row is measured against the minimum, not the default, and the case
(`the_app_shell_resizes_the_session_list`) hit-tests every control there rather than eyeballing it.

**In the app's own page an Escape that closed something is marked as used** (`preventDefault`), and one that closed
nothing is not (agent-monitor-app#s481). WebKit hands a key the page left unmarked on to macOS, and macOS leaves full
screen on Escape: the Mac app's search box closed, and its full screen with it. The app keeps no list of what is open. A
layer that closes on Escape calls `tookEscape(event)` where it closes, in the view and in the list, and the app's own
layers mark it themselves. The drawer waits while ⌘K's box or a dialog is over it, so there one press closes one layer,
and a dialog's Escape is left unmarked, as the browser closes it. Layers that each listen for themselves close together:
one press closes ⌘K's box and a pinned Info under it, or Info and the Reading menu beside it. A page that embeds the view
or the list (`keyboard: "engaged"`) hears Escape unmarked (#s535, #s559), but for two places that always mark it: the
session's search field, with its drop-down, and the review sheet. The list's rail flyout and its section menu stop the
key instead, so the host's page does not hear it at all (#s1482).
`the_app_marks_an_escape_as_used_when_it_closed_something_and_only_then` opens eight of the layers and holds both
halves.

`src/codex-ui/{reference.css,reference-shell.html,icons.js}` are **generated**, extracted
byte-for-byte from `design/agent-monitor-codex-demo.html` by
`scripts/extract-agent-monitor-demo.mjs` and checked by two tests. Never hand-edit them: change
the demo and re-run the script. Production-only chrome (the session filter, the compose box's image
controls) is layered on at runtime by the shell's own scripts and `production.css`, so the
extraction stays exact. **The page loads neither `reference.css` nor `production.css`** (#s429 stage
5b): the same script DERIVES `app-shell.css` (the app's chrome and the page's), `session-list.css`
(the session list's, every rule hung on `#sessionList`, linked between the two, #s430 stage 3) and
`session-view.css` (the session view's, every rule hung on `#sessionView`) from those two, through
`scripts/session-view-css.mjs`, and the contract requires the byte match. The view's file takes one
rewrite (#s911): in a compound naming a unit of the virtual window (a `.turn` or a
`.process-surface`), `:first-child` becomes `:first-child:where(:not([data-prev-type]))` and
`:last-child` becomes `:last-child:where(:not([data-next-type]))`. The window's first child is the
first unit it mounted, not the session's first, so the demo's `.turn:first-child{padding-top:8px}`
made a peer card 10px shorter at the window's top edge than in place, and Hong's session flipped by
one unit on every scroll event. A unit's height must not depend on where the window starts or ends
(#201): the contract holds the rewrite (`report.unitEdges`), and
`scenario_a_unit_height_does_not_depend_on_the_window_edge` holds the heights on both pages, on a
fixture with peer cards. The app's file takes one rewrite too (#s1358): `.app` becomes
`.app:where(#app)`, of the same weight, so the rule passes by a guest whose root is a `.app` as well
(`phone.md`). A rule is still written in
`production.css`; then run the script. A new class the app draws goes in one of the classifier's
lists, which the contract checks against `app-mount.js` and the shell (which the mount draws from
`app-shell-markup.js`, generated beside `app-shell.html` and held to it byte for byte). **The view draws no class the
collaboration app styles in its own page** (#s438, where the view sits in a pane and a host's
`.primary{…}` would reach ours by class): the view's are `sv-session-main`, `sv-task-card` and its
`sv-task-card-*` family, `sv-pinned` and `sv-primary` (the app's confirm button keeps `.primary`),
and it draws no `.hint` (the app's ⌘K hint keeps it) and no `.crumbs`; `ui.rs` refuses the six bare
names in `session-view.css`, and the contract refuses them in the view's modules.

**A call's head: the pill and the badge column.** The server sends a head's chips with a class
where one is more than state (`html_export/mod.rs`). The classic page draws every chip as it comes
(`chips()` in `export.js`, styled `.chip.<class>`). The session view folds the unclassed ones into
its state pill, which a narrow view (620px or less) hides, and draws the classes in
`BADGE_CLASSES` (`view-model.js`) in a badge column after the target (`changeBadgeHtml`), which
every width keeps: a change's counts (#s23), the sandbox mark (#s381), a failure the exit code hid
(#s827), and since #s1107 the muted `wait` note ("waited 1.60s", a call that waited a second or
more before it ran), drawn last with no badge background (`production.css`). Its word keeps
`tool-head.js` from reading it as the time. The note never takes the command's room (the iPhone
walk: a Bash call outside the sandbox that waited, the common case since such a call asks first,
gave its command 0px upright): its box counts for nothing in the head's sizing and takes only the
leftover the head now gives the badge column, and its words wrap out of its clipped box where that
leftover is too narrow, so it shows whole beside a whole command or not at all (the spacer that
holds its first line is a whole line tall: a 0px one let the wrapped words sit at the box's top, cut
at its edge). A head whose hidden-failure mark sits beside another badge keeps #s827's columns, which
give the badge column no leftover: there the note shows only where the badges stack, and is hidden
from about 560px up, even at 1000px (the coordinator's call on #s1107's review: the command and the
head's height are right, so it stays). A narrow view
(620px or less) hides it with the pill and the time it qualifies. That a hook, not the person, allowed
the call (#s1398, "allowed by a hook") is a note of the same class, in the same box ahead of the wait:
each shows whole or not at all, the wait's going first, with the dot before it (#s1410), and a phone hides both. The classic
page shows them by the same rule in its flex row (`.chip.wait`, last among the chips), on a phone too where
the row has room: at a phone's width its command was already 0px with the sandbox mark alone, and there the note
no longer shows beside it. A phone held sideways beside
the open pane hides it too (#s1238), as a head with a badge column gives the pill its whole width, and
beside a name of 17 characters or more the pill ended past the row. Where the note is hidden the row is
laid out as one that did not wait. A row that shows its target in full keeps the note, on the badges'
own line, and there the pill gives way as in a row without a badge. A call with another badge had its
state past the row there too, with any name (#s1239: "outside the sandbox" is 130px). Such a head is a
flex row there, whose parts give way in turn, by shares far apart: the command, down to nothing; the
state, down to its failure's word; then the badge, which ends in an ellipsis. A long badge beside a
change's counts goes under them where the command would be cut. A row with room for all of them is drawn
as the grid drew it. A send with Open all has no column for the note at any width: it is drawn as one
that did not wait, and the state's hover says it. A rule here that has a `:has()` ends in a class, never
in a bare `span`: any text that changed then restyled every span of the page (`ui_contract.mjs` looks for
that shape, and `a_text_change_beside_a_large_page_restyles_only_what_it_touched` measures it). Cases:
`*_gives_a_command_room_before_a_wait_note`, `app_shell_a_folded_rows_pill_covers_none_of_its_title`,
`app_shell_a_row_with_a_badge_ends_where_it_ends_beside_the_pane` and, for a send with Open all (#s1252),
`app_shell_a_send_of_several_files_gives_its_full_target_a_row` in `scenarios.rs`.
Rows nest, so a rule about one row's own head is written with `>`: the demo's rule that hides a Thinking row's word
("reasoning") was a descendant one, and hid how every row inside it had ended (#s1262). A call makes its run an
Activity one, so what a Thinking run holds is the ends of background commands and tasks' notices
(`app_shell_a_row_in_a_thinking_run_says_how_it_ended`).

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
(#s816), the view's `version`, which `mountApp` passes on for the viewport history (#s1135), each the
native app's) is offered only once the owner rules on it.

`claude-monitor/tests/ui_contract.mjs` holds the frontend contract that only JS can answer.
It runs from `cargo test` (via `tests/ui_contract.rs`, which SKIPS when node is missing) and as
its own mandatory CI step.

**A file of the page names neither the owner nor a machine or an agent of theirs**, in a comment either: write
"the owner". The kit ships these files as they are written, and the Mac app's public build is searched
for people's and machines' names before it goes out (agent-monitor-app #s388), so one such comment
stops it. `no_file_of_the_page_names_the_owner_or_a_machine` (`ui.rs`) holds it; the words stay as
they are everywhere else in the repository.
