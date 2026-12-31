# How a session's records reach the page

The append-only stream and its one exception, the tail-first open, records by turn and the turn index, and search on the server. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

The stream is **append-only almost always, and the exception matters** (#165). A live delta
carries `changed_from` — the index from which records were REWRITTEN — and the one thing that
routinely makes it non-zero is a QUEUED prompt being picked up: the marker for it disappears and
every marker still queued behind it shifts up a slot, so `[…, queue"second", queue"third"]`
becomes `[…, queue"third", user"second"]`. Record ids are `b{n}` from a positional counter, so
after that rewrite the SAME id names a DIFFERENT record — an anchor held across it resolves, to
the wrong thing, rather than failing loudly. Anything that assumes the tail only grows (a
viewport anchor, a height cache, an incremental index) has to survive this.
**A session is let go half a minute after its last reader** (`TAIL_TTL_MS`) **and taken up again by the
next** (#s1442), with counters of its own. The open turn's generation starts at a fingerprint of that turn
(`open_turn_gen`, `cache/shared.rs`): its blocks, the turns' times and lengths, and how much is settled
before it. When it started from 0 each time, a session that had grown by a turn of the same length while
nobody looked was opened with the turn before it, since the server keeps the open turn as last drawn beside
the session, by those numbers; and a page back from half a minute away was told that nothing had changed.
Now such a page is sent the open turn once more where it changed, and nothing where it hasn't since the
session was last taken up: a hidden tab asks about once a minute, so its session is let go before every look.
A turn's length moves the generation as well, though it touches no block: it lands after the turn was drawn,
and a page that stayed on the session went without it until something else moved the count.
`a_session_let_go_and_taken_up_again_sends_its_newest_turn` and
`a_page_that_comes_back_holds_what_a_new_server_draws`, in `serve.rs`.
**The epoch names one settled part, and a page keeps it past the session** (#s1444). It started at 1 each time,
so where a file had been rewritten, not appended to, while its session was let go, a page that was away kept
its old turns above the new ones; `/records`, `/turn-index` and `/search` took its number too. Now:
- A session nothing is known of gets one made of its file's first line (`first_epoch`, `cache/admit.rs`). So
  after its cache was deleted, or in a new server with `--no-cache`, a page keeps what it has where the file
  still begins with that line, and starts over where it begins with another.
- The number is kept in the first line of the entry's `meta.jsonl` (`epoch`), and a resume goes on under it. A
  version before this one reads past it and serves 1, and an entry it wrote is served as 1.
- A cold start after another takes a number no session had, the microseconds since 1970, but the old one
  again where its first fold draws the whole old log again, byte for byte (`SharedSession::after`; the log's
  length and digest are taken before it is cleared). Most sessions in their first turn, and every one with
  `--no-cache`, start cold at each look, and a hidden tab looks once a minute: a new number each time would
  draw the whole page again.
- So a session that was only appended to is never drawn from the start again for its number. A page that a
  version before this one served with `--no-cache` is, once.

**A file written anew under its first line** was taken for one that had only grown, where it was no shorter
than the point a resume starts at, and a page opened then was sent the old settled turns above the new ones
(#s1461). So each write of an entry's stream keeps, on its last resume point, a digest of the 64 KiB below that
point (`window_at`; `Resume::window`), and both ways back to a session compare it: `recover`, and the witness of
a session let go and still resident (`stream_unchanged`, `cache/admit.rs`). One that differs starts cold.
- It costs one read of at most 64 KiB of the transcript for each write that commits, not one a record (#222
  took that out), one when a session is resumed, and one when a session let go is taken up again. That last
  also looks for the point in the stream's last 64 KiB, and further back only where it isn't there.
- A record without it resumes by the first line and the length, as every entry from before it does. A version
  before this one reads past the field.
- Not covered: a file rewritten while its session is resident and being followed. The follower reads on from
  where it was (a cut, or another first line, is what resets it), and the next write keeps the digest of the
  new file, so a later resume takes it. A rewrite that leaves the 64 KiB below the point as they were passes
  too, and so does an entry with no window.
- Qwenwork's mirrors don't meet the plain case: one built again over the old file begins with a head record
  dated then (`write_mirror`, `agents/qoderwork/opencode.rs`). One written where no file stands, after its
  mirror was removed or its chat moved, is dated by its first record, and begins as the first did.
And where the cache is gone too, a page that was away keeps its old turns, as it did before.
`a_page_away_while_the_file_was_rewritten_holds_what_a_fresh_one_does`,
`a_page_from_before_a_reset_a_lost_cache_or_another_fold_starts_over` and
`a_session_only_appended_to_is_not_drawn_from_the_start_again`, in `serve.rs`.
For the rewrite: `a_file_rewritten_under_its_first_line_is_drawn_from_its_start`,
`a_session_only_appended_to_is_resumed_every_time`, in `serve.rs`, and
`a_resume_compares_the_window_where_the_stream_kept_one` (`cache/admit.rs`).

**What the reader set goes with its block** (#s1376). A page keeps folds, "show more" and the like by
block id, and an id moves more often than at a pickup: the two runs of calls a queued marker stood
between become one group once it goes, and edits drawn as cards become rows of a group when another
call joins them, with no prompt queued. So where a pull rewrites the tail, `blockMoves`
(`html/shared/block-moves.js`) matches the blocks it replaces with the new ones, by what no later
record changes (a call's tool and what it was asked, how a text starts), and `moveKept` moves what
each page keeps. Calls and texts neither go nor change places, only groups and queue markers come and go
between them, so each of the three is matched among its own, and by order where the words changed: in
one list, a call and the pickup in one pull put a setting on the neighbour. The contract follows every
call through turns made up at random. What is kept: `keptByBlock` in `export.js`, `moveChoices` in `view-state.js`, where a unit's key
goes with the first of its records still here. What a gone block had is dropped, so the next block to
get its id starts fresh; where two groups become one, an open one stays open; a group that takes in a
card the reader opened opens (`openFormed`) unless they shut it themselves, or the card would go out of
their sight. A store added
to either page is named in its list: `ui_contract.mjs` reads the stores out of both pages' source and
fails for one that isn't. A marker with an
id outside the count would not have been enough, since a group that comes or goes moves ids too. Not
covered: choices remembered from an earlier visit (`am-view`, `cr:view`), whose old tail is gone.
`…_a_fold_stays_with_its_call_when_ids_move`, on both pages.
**The reader's place goes with its record** (#s1388). A reader below a queued prompt's marker, inside an
answer and not following, was thrown a whole record down the page at its pickup (1,360px in the case):
every record after the marker is one place up, so the record after theirs had the id and the index the
place was kept by. So `recordsChanged` takes `{from, went}` too: the page says where each item and each
record inside one went, how the page names a record and where its own text is drawn, and the engine's
`goAlong` finds what to hold, before the new records are drawn, and `onItsRow` puts it where it was once
they are. What is held is the row (or the item) the place was kept by, under the name it has now, but:
- the text across the bar where there is some, since a group's thoughts and its calls are drawn apart and
  a group that joins brings some of each. The later group's text is the end of the joined one's;
- the first call in view of a group that joined the one in front, whose head is the other's now, or that
  group's foot where none is (it is folded);
- the next record still here, where the one held is gone, as the marker is, or only the padding under a
  group's last row is in view.

A landing on a row (a link, a search's step) holds the row, whatever other text is across the bar; its own
text is asked only where the row's group joined another. One held by its item, as the offline page holds a
hit in a group's thoughts, and either page one opened again inside a group or a unit, is read like any other
place: the text across the bar, else the row there. A hidden view has no
lines to measure: the place only takes its new name. For this every row of the app's names its record
(`data-record-id`), a progress text too. Left as it was: a head landing that was held back and is joined
with a pickup goes by the number of records alone, and a thought that comes in the very pull that joins two
groups moves the later group's thoughts by its height.
`…_a_pickup_leaves_the_line_the_reader_is_on`, `…_a_pickup_leaves_the_text_the_reader_is_in` and
`…_a_pickup_leaves_a_landing_in_thoughts`, on both pages.
A search's and a filter's matches are places in the list of records, which move too, so each goes with
its record (`records` of `blockMoves`, #s1381): the current match stays the one the reader is on, and
the next step goes on from it. On the classic page, which steps from mark to mark, a record that joined
a group keeps the marks before it in the count, those of a record the filter hid until then too
(`marksOf`). That page draws a group's line first, then its calls, then all its thoughts (the app draws
the thoughts first, and steps from record to record), so a mark keeps its place among the marks of its
own part (#s1386). A run that is only a thought has no call to be known by:
it is where its words are, between the records on either side of it (`thoughtMoves`). By place alone the current
match was the neighbour, or none. The app's count of failed calls (`failCursor`) keeps its calls by id and moves with them.
`…_the_current_match_stays_when_ids_move`, on both pages, and
`app_shell_the_count_of_failed_calls_goes_on_when_ids_move`.
The classic page's turn hold (`stepLanded`, #s487, #s1038, #s1039) is one such anchor: it keeps a
record id, that record's top and the turn it names, and stays only while the record with that id is
still at that top. A pickup can pass the id to a record across a turn record and still at that top:
a queued marker exactly as tall as what lay between does it. So each time the bar reads the hold,
`landedTurn` walks back from the held record's index to the nearest turn record, and the hold lapses
when that is not the turn it kept (#s1040). The kept turn is only compared, never named: the hit
is still in it, so naming the held record's new turn would serve neither the landing nor the bar's
position rule, which then decides.

**A link is followed when its record arrives** (#s1305): both pages look for it again at each apply, the app shell in
`landOnHash`, the classic page in `landOnLink`, until it is here or the reader has gone on. The app shell let go of a link
only once an index named its record, so one to a turn not written yet took a reader who had moved on (#s1317). **What counts
as gone on** is one rule for every place a reader is still to be taken to (#s1336: a link, a turn or a hit on its way, a step
waiting for the server, a task's jump), the engine's `readerLeft`. They moved the view: by an input that can, by one that
did (a Tab to a control out of sight), or by a control that takes them elsewhere, which tells the engine so (`intent`; the
button to the end does). Or they picked out words of the text, wherever the drag began, which is noted as they do it: the
rows are drawn anew as records land, and the pick may be gone with them. A plain press moves nothing and leaves the place
to come. The classic page looked once,
150ms after it ran, and records that took longer left the reader at the top with the link lost. An exported bundle on a
plain file server reads its records with a fetch of its own, which looks for the link too.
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
step while the answer is out waits for that answer unless the reader goes on or starts another search
(`stepWhenFound`); any search a control starts submits the box as it stands. The server's matcher
(`html_export/search_match.rs`) is `shared/search.js`'s matching half ported literally, and
`parity_with_the_page` runs both (node) over the rendering audit's corpus and edge records for 4,000+
queries; the reply quotes no text, and a client the mask policy covers (#365) is searched over masked
records (`Request::masked`), or its counts would read a masked secret back. The rest of the slow-link
work is `design/slow-links.md`.
