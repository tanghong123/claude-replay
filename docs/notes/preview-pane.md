# The preview pane and tabs of their own

Text in mdrev's viewer as a guest, the pinned mdrev release, images, tabs of their own, print and shared review. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**Text in the preview pane is mdrev's viewer, as a guest** (#270,
`design/mdrev-in-the-preview-pane.md`; every text file since #s13), and **mdrev is PINNED** (#274, the owner: "only depend on
static version of mdrev, similar to how agent-monitor depends on crates in claude-replay. Future
upgrades will be triggered explicitly and manually"). `vendor/mdrev` is a crate holding ONE public
mdrev release's embedding kit, unmodified (`release/`: `bundle/`, `mdrev-cli.js` + `package.json`,
`docs/*.md`); its version IS the release's (`vendor/mdrev/README.md` names it), `release.sha256`
is checked by its tests (never hand-edit a vendored file), and its build script embeds `bundle/` as a table. Only `claude-monitor`
depends on it, and `routes::handler` — the one constructor the monitor goes through — installs it
into the html crate (`install_mdrev`), so `agent-replay` carries none of it. Nothing installed on
the machine is looked at. **The pin moves only by `scripts/vendor-mdrev.sh <version>`** (the public
release's `mdrev-embed-<version>.tar.gz`, checked against the digest the release publishes; refuses
< 1.1.6, whose guest ignores the `toolbar`/`review`/`annotate` options), then gates, the full browser
suite and a commit of its own. mdrev's source repository is private: only its public release may
enter this repository. The bundle, its licence notices included (#s1251), is served from memory at `/mdrev/<version>/` (immutable, since the prefix
names the version) and the page learns the version from `data-mdrev`. A new pin may ask for a route the monitor lacks,
which shows as an error in the console and nowhere else; `the_viewer_asks_for_no_route_the_host_lacks` names one asked as a document opens in the pane. A page outlives its monitor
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
**A picture the pane can't show says so** (#s1393). Since mdrev 1.1.107 words stand in its place with
the file's name; before, a wait ran there without end. It reads "This picture cannot be shown here"
for one that is gone as for one that is refused: `resolve` stamps only a file that is there and may
be served, and answers null for any other, which mdrev draws as a refusal. A picture whose path
climbs out of the checkout mdrev refuses itself and never asks for, even where the file is there.
Markdown a transcript carries has no folder, so every relative picture in it is refused. The case is
`a_picture_the_pane_cannot_show_says_so_and_names_its_file`. Since 1.1.108 (#s1428) a `resolve` or a
picture that gets no answer, a 5xx, a 408 or a 429 is asked for again by itself for about a minute
(in Safari such a picture still isn't drawn until the page is loaded again, while a `resolve` asked again
brings its pictures), and any other 4xx is final: so a refusal here is a `null` or such a 4xx, never a
5xx. One call names up to 500 targets in up to 256 KiB, a picture's path twice, so `resolve` has a body limit of its own
(`RESOLVE_BODY_LIMIT`): over it every picture and link of the call reads as refused
(`a_document_with_hundreds_of_pictures_keeps_them_and_its_links`).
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
Since mdrev 1.1.109 (#s1458) a store swapped for another at the notes' address is the reader's to accept:
`review status` answers `otherStore`, which `GET review` hands on as it is, and their press is `review/fetch`
with `{rightStore}` (the tip they were shown, or null for none), passed as `--right-store <tip>|none`; any
other value is a 400 that runs nothing (`the_detached_tab_answers_draft_8`,
`the_detached_tab_takes_the_reader_s_yes_to_a_swapped_store`).
**The detached tab offers mdrev's auto-push** (#s1460, mdrev 1.1.109+, the contract's "Auto-push, the reader's
own standing instruction"): a switch in the push list, off until its reader ticks it, with which their plain notes
and replies go to the store by themselves about a minute after the last save, while the page is open. The setting
is mdrev's own, one person's on this machine (`auto-push.json` in mdrev's state directory), so a terminal's
`mdrev --review-auto-push` and mdrev's own page read and write the same one. `POST review/auto-push` takes `{on}`
(`review auto-push --on|--off --viewer`) and `{unticked, page}`, what one page's open list took out, which
mdrev-cli holds back from every page's timer; the answer is the state after it. An id in `unticked` that can't be
read refuses the whole set, since a record missing from it is one the next automatic push sends. `review/push` with
`auto: true` runs `review push --ids … --auto --viewer`, on which mdrev-cli splits off what still waits for a press
(an agent's words, a mention, a resolve, code). mdrev-cli does NOT ask there whether the switch is on, so this
host asks `review status` first and answers 409 where it is off: a page that heard "on" a minute ago sends nothing
once it was turned off elsewhere. Such a push names its records and takes no `withCode`, or it is a 400.
The pane answers all of it 404, and a page that may not write 401
(`the_detached_tab_keeps_the_reader_s_auto_push_switch`,
`the_detached_tab_sends_by_itself_only_while_its_reader_has_auto_push_on`,
`the_pane_sends_nothing_by_itself_though_auto_push_is_on`). The phone's review sheet is on the same prefix, so it
has the switch too, and sends only while it is open: closing it unmounts mdrev, whose page runs the timer
(`a_phone_review_sheet_sends_by_itself_only_while_it_is_open`).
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
On a touch screen what the sheet holds, and what the pane holds while it shows a document (#s1255), ends
above an on-screen keyboard while a field inside has the focus, and mdrev's note card is brought into
view (`keepAboveKeyboard`, #s627). The layer's padding raises its content and the layer stays where it
is, or what lies behind it shows under Safari's bar over the keyboard
(`a_phone_pane_keeps_a_note_above_the_keyboard`, `a_phone_review_sheet_keeps_a_note_above_the_keyboard`).
The fit counts the layer's `top` and its margin: on an iPad the pane stands 10px in, by its `top` where it
lies over the session and by its margin where it is a column
(`an_ipad_pane_over_the_session_keeps_a_note_above_the_keyboard`, `an_ipad_pane_beside_…`).
The iOS app has no keyboard over its page: its web view is made shorter, and the note is brought into view as
the sheet is laid out at its new height. Since mdrev 1.1.104 a card goes above its line where there is no room
below, and mdrev 1.1.105 scrolls the sheet itself as the page shrinks, so the cases named so far stay green with
our scrolling (`revealInSheet`) taken out. What needs ours is the way back from a pinch: the note is brought into
view again, once, at a scale of 1. Two cases hold that, with a note on a line below the page's new foot (one higher
up needs no scrolling at all): `an_ipad_app_whose_page_shrinks_for_the_keyboard_…` (at once, with no resize event)
and `an_ipad_app_whose_page_shrinks_in_steps_…` (in six steps; #s1288). Under mdrev 1.1.101 the first was red without
ours at the shrink itself. Ours keeps the 12px under a card that mdrev keeps, or the page hops 4px after it; no case
tells the two apart.
Since mdrev 1.1.106 a note being written has up to a page's height of room under it, so at a phone sheet's very end
the top of the note's field is under mdrev's own bar; the phone's pinch case stops where the whole note still shows. It is
green under 1.1.105 and 1.1.106 without our way back from the pinch too: only the two iPad cases hold that (#s1355).
When the focus leaves its fields, or comes to something that is no field, the layer fits again in the
next frame, never at once (#s1253): a tap on Save takes the focus at its mousedown, and a sheet grown
back before the mouseup clamped a document scrolled to its end, moved the note's card from under the
finger, and Save got no click (`a_phone_review_sheet_saves_a_note_at_the_documents_end_on_one_tap`, and
`…_on_one_tap_that_focuses_save` for Chrome on Android, which focuses the button it presses).
The mount element is a flex ITEM with a height, never a flex container: as one it squeezed mdrev into
a shrink-to-fit column, which the case now catches by hit-testing the heading.
