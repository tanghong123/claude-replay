# The virtual window as a framework: the model, its invariants, and what holds them (#195)

*Written 2026-09-12 for the owner, after #194 and #199. The engine's arithmetic was extracted and
shared in #107; the class and the classic page's port followed (`design/virtual-window.md`,
`design/one-engine-two-pages.md`). The directive it answers: "look at the
virtual dom design, and scrutinize simply on the design and make sure it is air-tight (make it a
framework with clean abstractions that the rest of the viewer logic would build on); then look at
the implementation, and make sure the implementation is clean and invariances are strictly
enforced. … This should not be a patch work or guess work." This document is the design; #196 is
the implementation; #197 the diagnostics. Every claim about today's engine was read in
`claude-replay-html/src/html/shared/virtual-window.js` (1,153 lines at c2cbd9c), its two consumers
(`claude-monitor/src/codex-ui/viewport.js`, `claude-replay-html/src/html/export.js` from line 1829)
and the sixteen viewport bugs on record.*

---

## 0. The one sentence

**The reader's position is a value in the model, and `scrollTop` is derived from it — never the
other way round.** Every bug on the list below is a place where the engine treated the browser's
number as the truth and repaired it after the fact, and the repair was skipped, deferred, dropped,
or computed from sums that had just moved. The framework removes the repairs by removing the thing
they repair: there is one position, one function that writes the scroll offset from it, and every
change to the sums is a transaction that ends by calling that function.

---

## 1. The model

The engine knows numbers and elements; it knows nothing about records. A page tells it what a
record is through the seams in §3. Everything below is engine state.

### 1.1 Records

- **`count`** — how many there are. Read from the page (a getter), never cached.
- **Index** `i ∈ [0, count)` — position in the stream. Indices are NOT stable: a live rewrite
  re-emits records at the same indices with different content (#165, `changed_from`).
- **Identity** `identityAt(i)` — a string stable across a rewrite that re-emits the same positions
  (the classic page's `b{n}` id; the app shell's unit key). Identity is what an anchor holds and
  what reconcile reuses a mounted element by. Identity is not stable across a rewrite that DROPS a
  record (a queued prompt picked up shifts every marker behind it): the same id then names a
  different record, and the model must survive that (§2, I12).
- **Skip** `skipAt(i)` — a record the page hides (the classic page under a filter). A skipped
  record has height 0 in the sums and is never mounted. Asked before the height, because a falsy
  height falls through to the estimate.

### 1.2 Heights

A record's height is one of two things, and the model always knows which:

- **measured** — `heightFor(i)` returned a number: the border box plus margins of the element
  that rendered it (`itemHeight`, rule 8: the ONE measure, #140), remembered by the page across
  eviction. A width change scales it (#132 step 4); a session change clears it.
- **estimated** — `estimateAt(i)`: the APPLIED estimate for that record's kind (§1.3). Never the
  live one.

`heightOf(i) = skipAt(i) ? 0 : heightFor(i) || estimateAt(i)`. That is the whole of it; the sums
read nothing else.

### 1.3 The estimator

One `HeightGuess` per kind (the app shell: prompt, note, process; the classic page: one). Each is a
running mean over DISTINCT records: `learn(height, previousShare)` returns the record's share, and
a record measured again replaces its share rather than adding one; `forget(share)` withdraws a
record that is gone (#194). A sample under the floor teaches nothing; above `minSamples` a sample
is clamped to `outlier × mean` rather than dropped (#184).

The estimator has TWO values, and the distinction is the #194 rule: **`value()` is the live mean,
`estimate()` is the APPLIED one, and the sums read only the applied one.** `apply()` moves the
applied value to the live one and reports whether it moved. Why two: a never-measured record's
height IS the estimate, so a change to the estimate is a change to every never-measured record at
once — thousands of records above a reader who opened at the tail, thousands of pixels of page
above them (measured: a fraction of a pixel across 8,500 records was 7.8k px).

Since #196 stage 3 (2026-09-12) the engine owns it: the page supplies `kindOf(i)` and a floor per
kind (`floors`, with `defaultKind` for a kind it has no floor for), and the engine keeps one
`HeightGuess` per kind and one share per identity — `learn(i, h)` around the page's `setHeight`,
`forget(key)` / `forgetFrom(i)` for identities that vanish, `applyEstimates()` from the estimates
transaction only, `scaleGuesses(ratio)` / `resetGuesses()` beside the page's own `scaleHeights` /
`clearHeights`. One implementation, not two; the pages' `recShares[]` and `this.shares` are gone,
and the `HeightGuess` docblock now describes the class below it (§4.9).

### 1.4 The sums

`prefix[i] = Σ_{j<i} heightOf(j)`, `prefix[count]` the total. **A pure function of the heights,
the applied estimates and the skips** — rebuilt from them, never patched. The classic page keeps
them lazy (marked dirty, paid at the next read: a live apply pushes records one at a time); the
app shell rebuilds eagerly. Both are the same function.

`indexAt(y)` is the binary search over them (clamped on the app shell, unclamped on the classic
page where "past the end" is a real answer under a filter). `documentTopOf(i) = contentTop() +
prefix[i]` is where the MODEL says record `i` begins in the scroller's coordinate; it is exact
only when every height before `i` is measured.

### 1.5 The pads and the window

Only `[lo, hi)` is in the DOM, contiguous, one element per unskipped index, each stamped with its
index and identity. Two pads stand in for the rest: `top = prefix[lo]`, `bottom = prefix[count] −
prefix[hi]`. **The pads are the page's height** (#179): they are written BEFORE anything forces
layout in a reconcile, or the page is shorter than it was for the length of one task and the
browser clamps `scrollTop` to it — the bounce between two positions that was #179.

`contentTop()` is where the sums' coordinate begins in the scroller's: the top pad's rect against
the viewport plus `scrollTop`. Scroll-invariant by construction, and the engine's own pad writes
never move it — which is what makes it safe for `displaced()` to watch (#140 step 4).

### 1.6 The reader

Three things are the reader's, and only the reader's:

- **Intent** — has the reader touched anything in the last `userIntentMs`? Two clocks: handler
  time answers "how long since", the event's own stamp is what a scroll event is classified against
  (#156: a 908ms handler lag turned the reader's own scroll into displacement).
- **Drag** — the scrollbar thumb is held (#98): the pointer owns the position outright; no anchor,
  no write, until release.
- **Follow** — pinned to the tail (#103 hysteresis: acquiring needs the true end, keeping it only
  the hold slack, and through a move UP the reader makes the true end too, the owner's #s542; a
  scroll with no input behind it that leaves the tail is healed, not honoured).
  Follow is DROPPED only by the reader: their scroll past the hold slack, or up from the true end
  (#s524), or their reshape of the page (#185: growth they asked for is not the tail moving away).
  A move up that ends a stretch past the end is the rubber band springing back, not the reader: up
  to the lowest end seen while the view was past it (`springEnd`), it is no move up, so a turn that
  lands under the finger and leaves the spring-back short of the new end keeps the pin within the
  hold, as it did before #s524. A transaction that meets the spring-back before its event reads it
  the same way (`springsBack`). The old end lasts for the gesture that made it, a finger that pulls on
  after the turn landed included: the reader coming to rest (`rest`, which the app shell runs once a
  touch glide is still), a new first finger, a key or a wheel up (not a wheel down, which may be the
  momentum that pulled past the end), any write of the engine's, or a move above that
  end ends it, so a reader who comes back down to a raised end later and moves up is leaving it.
  One commanded move is held to the acquire rule even while following: a TURN STEP (`[`/`]`, `pin: "acquire"`, #s487, the owner's
  #s502) keeps the pin only where it lands at the true end, as a jump to the end would take it. A
  step back from the end of a session whose last turns are short lands within the hold slack, and a
  pin kept there let the tail's converge take the reader straight back to the end.
  The true end a reader not following acquires is the furthest the offset can go (`furthestTop`), not
  the box's end (#s989): zoomed in on iOS the document scrolls past the box's end, and a spread at the
  end of a session moved the offset 119px past it while the visual viewport stayed 80px short of the
  document's end (iPhone 17 Pro, 1.79). Read against the box's end, the finger that spread acquired
  the end and the next turn carried a search hit held there off the top. A follower's gaps, which the
  tail writes, and the commanded moves above (a turn step, a jump) read `endTop()`: zoomed in, that is
  the furthest end too (#s995), so the tail keeps a follower on the document's end, with the keyboard
  up or not; at scale 1 with the keyboard up it is the box's.
  Nor does a PINCH acquire the end, wherever it leaves the offset (`pinching`, `pinchAfter`, #s989):
  with the fingers at the foot of the screen the zoomed view stays on the document's end, and the
  Simulator walk's spread there read 1px short of the furthest end on its first scroll (scale 1.057).
  Where the fingers are decides that reach (15 to 44px for a spread high on the screen, 1 at the
  foot), so only the fingers tell a pinch from a scroll to the end. Two fingers make the gesture a
  pinch (a touch event with two touches, or iOS's `gesturestart`); a first finger down, a key or a
  wheel starts another gesture, and the next one-finger scroll to the end acquires it. A follower's
  pinch is judged by where it leaves the view, within the hold, whichever way it moves (#s995):
  zooming back out at the end moves the offset up with the view's bottom held on the document's end,
  and against the acquire slack an `innerHeight` a frame behind would let go.

### 1.7 The position

**`P`** — where the reader is. One value, three sources, one meaning:

| source | value | when |
|---|---|---|
| **anchor** | `{key, top, block, blockTop}` — a mounted record's identity, its offset from the viewport top, and the first visible ROW inside it when the record straddles the top edge (#98, #177, #178); never a PLACEHOLDER straddling the top while the record after it begins on screen, whose top is out of sight and whose height a fill replaces (#s291) | the ordinary case: something mounted is on screen |
| **model** | `{index, offset}` — the record whose span the scroll offset falls in, and how far into it, signed (#191) | nothing mounted is on screen — the reader is in a pad after a fling or a released thumb |
| **tail** | — | following: the position is the end, whatever the end is |
| **offset** | `{y}` — a raw scroll offset the reader asked for | a page key (`pageBy`), a restore by offset when the remembered record is gone, the drag-select band's nudge; it lives only until the next transaction re-reads an anchor |

The anchor form is exact (it is read from a rect); the model form is exact only through measured
heights. `P` is captured from the DOM (`captureDomAnchor`, or `modelAnchor` when that returns
null) and written back through `place()` (§2, I2). **Before #196 `P` was not stored: it was captured
and restored around each mutation, and between mutations the browser's `scrollTop` was the
position.** That was the structural fact every bug below traced to. Since stage 2 (§4.8) `P` is the
stored state, and it carries the offset it was read at (`at`): between transactions only the reader
moves the offset, so `P` plus the drift since it was read IS where they are, exactly, without a DOM
read — which is what a change that has already moved the DOM needs. A transaction the engine is
about to make re-reads `P` from the DOM when the offset moved since (the view it reads is still the
reader's own), unless the page has been laid out anew since `P` was read (#s886): a remeasure, or a
column that is no longer the width `P` was read at. There the record at the old offset is whichever
one the records above the reader grew over (on CI, five units above them, 2,000px from the tail), so
`P` is taken as stored, and a move since it was read is added only where an input of the reader's
that can move the view (a wheel, a finger's move, a drag, or a key the browser scrolls with: an
arrow, Page Up or Down, Home, End, or Space anywhere but on a button, a summary, a select or a `role=button`, so on a link too; never a press, a tap, or any other key,
#s905: a shortcut that relays the page without scrolling it, `o` folding the outline, is none, and
one that moves the view does it through a commanded move that stamps its own intent:
`inputMovesView`) came after
it, or is still under way (a held thumb, the intent window, the app shell's touch glide); without
one, the browser moved the offset (a clamp as the page got shorter), and so it did, input or none,
where the move is up and ends on the page's end (#s1387). Across a change of the
column's width the record the reader is inside reflows too, so the pixels of it above the view name
other text: a `P` read from the page records its row's height (and its item's), and the transaction
places the share above the view at the height the row has now (#s913, `rescaled`; only a row that
begins above the view, and never a model position, which records no height). A command's landing
takes its item's height once placed (`readLanding`, #s979), and its row's where a row holds it
(#s1002), so a landing is scaled too. Held on its row's top line, a search hit revealed 2800px into a
long Read output rose 110px as a smaller code size shrank the lines above it. The share kept is the
one above the view's top, so the hit itself moves by its own line's share of the change.
Kept in pixels, a wider column put a reader 163px into a record that became 123px wholly past it,
and the next record took the top. A code-size step rescales the same way (#s982, `sizeStepped`:
the page says so with `rescale`), since a pane's lines take height in proportion to the size; held
by its line, a pane whose foot alone was in view kept its top 3000px above the view and the reply
below it went out of sight. It is a fresh layout too (`relaid`), so a clamp near the end, which no
input of the reader's made, is not added to the placement. A remeasure at the same width (wrapping, a text size) does not
reflow a record in proportion and keeps the row's line as before, unless the page noted what the
reader could see before it moved (#s985, `noteReflow`, the transaction's `reflow`): then the first
thing that begins in sight below the band, a code line where one does, keeps its line (`relined`).
A wrap step and the app shell's size step take that note. One that
reports a change that already moved the DOM never re-reads `P` either (the view it would
read has already moved). Reading it per scroll EVENT would be a rect per mounted child per event,
the cost #98 avoided by reading once per scroll batch; leaving it un-read until a transaction needs
it is what keeps it both cheap and never stale when it is used.
The observer's report is the one use that can come too early (#s1369): `P` then names a record the
reader may have scrolled past since, by a frame as a rule, and by many where the page is busy and
the task that reads it again is late. Held by that record, with the drift added, they were moved by
whatever grew between it and them: a row that had just gone out of view moved the screen by its
whole growth (86px, measured). So a measure that heard a change asks which record the reader was on
when it ran (`passedAnchor`). Where the records from `P`'s own on stood is noted as `P` is read, from the
same boxes (`noteAfter`): less what the reader has moved since, the first that ended below the band is the
one they are on, and it is held where it stood. A copy of `P` carries no note, nor does what is saved of
it, and a `P` kept while the browser echoes a write loses it: those hold as before. The note is asked and
not the page, which has the change in it by then. The boxes after the measure, put back by what the sums
had changed by, were asked first: a growth that an update had put right before the report told of it was in
the page and not yet in the sums, and was put right a second time, by its whole height. Nor are the sums
asked, which count a record's margins: on the offline page a reader in the gap under a record was still on
it by the sums, and moved with its growth. It costs no box more than reading `P` does, save for a landing
that is held, and goes one view below the view: a reader who went further since is held as before. It is
asked for a reader who has moved down since `P`, by no command, in a column of the same width. One who moved
up is held by `P`'s record, with the drift: a record above it that has come into view since, and grows
before the task runs, moves what is over it. After a code-size step
the move that brought them there stays theirs, and its event is heard as theirs (`ownOffset` is not told).
What is noted is a record and not a row inside one: where `P` holds an earlier row of the very record the
reader is in, a growth between the two still moves them, for as long as the task is late.
What `P` holds, and where, is one answer (`held`, #s977), read by the placement and by the check
alike. The anchor's row is held only while it is laid out; a closed fold leaves its nested rows in
the classic page's DOM with a rect of zeros, and the item holds the reader then. An item held by its
top that has folded under the reader is put at the page's landing line (`headLine`: the classic
page's `GOTO_Y`, below its fixed top bar; the app shell's `landing`). Folded means that at its old
top it would end at or above the view's top, and that it lost at least as much as lay above the
view. Collapse-all closing the record the reader is inside does both; held at its old top, it sat
426px to 396px above the view, and the reader was left among the records after it. A record
showing a sliver that a smaller code size shrinks by less than lay above the view keeps its top: the
reader was reading the record after it.
A landing is judged the same way (#s979). Once placed, a held landing is read at the layout its
placement left (`readLanding`): its item's height, and for one held by a row, the item's own top above
that row (`itemTop`), which only the fold test reads. Its `top` stays the row's line, where the item's
head lands when the row goes and the item did not fold: a nested record jumped to on the line, then
collapse-all, shows its record's head on that line, as before. Without the height, a session reopened
inside an open record, then collapse-all, left the record's head wholly above the view on both pages. A landing the placement folded is held from there
by its head on the line, its row dropped: judged again at its folded height, the check would want it
at its old top and the next transaction would put it back there. The app shell's collapse-all is
pressed outside the transcript, so a landing is still held when the fold is placed. A landing held by
a row that survives a fold keeps its row, and its record that row's line: when the record opens
again, the row is put back on the line.

What the reader can see begins below any bar the page lays over the view's top (#s986, `coveredBand`,
default none). The classic page's fixed top bar covers the view to its bottom edge, and its turn bar
(`#stickybar`) to the bottom it has where it sticks, counted at every scroll position: in its place
above the stream it sits above every record, so it hides none, and a band that counted it only while
stuck changed with the scroll, so a fold under the reader read before a head landing and after it
could get two answers (the review of 4f087f90). The app shell's turn bar covers the view to the
bottom it has where it sticks, while it is drawn (a phone hides it): about 31px, not the 52px the
transcript declares as its `scroll-padding-top`, which leaves a gap below the bar for a landed record
where a head is in plain sight (the review of d4f13eb3). Each is read from the
page's layout, never from whether a turn bar is lit: a bar lights from the turn the engine's position
is in, and a band that followed it would move the anchor that lights it. The band is at most half the
view, so a short window still has something to hold. Two decisions read it:
- The capture: an item that ends under the bar is no anchor, and the descent refines while the thing
  held straddles the band's edge. Held by a record under the bar, a change to it moved what the reader
  was looking at: in hd-replay's #s977 walk (iPhone 17 Pro, classic page) expand-all opened a question
  card under the bar, and the record below it went from 120 to 238. Every top the anchor records is
  still measured from the view's own top, where the placement writes it; the band moves only which item
  and row are picked.
- The fold: "above the view" in `held` is above the band's edge. A record folded to end under the bar
  is as far out of sight as one folded wholly above the view; kept at its old top, its head sat hidden
  under the bar. It must also have lost at least as much as lay above the band's edge.
- The rescale (`rescaled`, a width change and a code-size step): the share kept is the one above the
  band's edge (#s1003), where the anchor was picked, so the line just below the bar, the first one
  the reader reads, keeps its place. A row that begins under the bar is scaled too, being out of
  sight; one that begins below it keeps its line. Scaled about the view's own top, as before, a
  code-size step moved the code line under the classic page's bars by the band's height times the
  change, and the reply below a pane whose foot was in view by the foot's height times it.
`headLine` is not the band: it lies below it, and a record between the bar and the line is in sight.

### 1.8 The tail

- `count` grows; the open turn's last records are REWRITTEN on every delta (`changed_from`, the
  four tail records re-rendered once a second on the app shell); a queued-prompt pickup rewrites
  the tail and SHIFTS identities (#165).
- Following means `P = tail`; the write is `scrollTop = scrollHeight`, made again after every
  height under it settles (today: up to seven `setTimeout(0)` passes; §4: observer-driven).
- Growth below a non-following reader changes `prefix[count]` and the bottom pad only; nothing
  above `P` moves (I9). Growth INSIDE the record under the reader is the anchor's ROW that holds
  (#98). A rewrite that keeps `P`'s identity keeps `P`; one that drops it falls back to the model
  form captured before the rewrite (I12).

---

## 2. The invariants

Numbered, each with the bug that motivated it, how the engine held it before #196 ("today" in the
table), and how the framework holds it. "Construction" means the code cannot express a violation;
"policy" means a timer or a guard decides; "tests" means only the browser suite would notice. Stage
2 (§4.8, 2026-09-12) moved I1, I4, I7, I8, I11 and I12 to construction and I2's engine half (one
write site); the pages' own writes are stage 4's.

| # | invariant | motivated by | today | framework |
|---|---|---|---|---|
| **I1** | **Only the reader sets `P`.** A scroll attributed to them MOVES it: `P` keeps the offset it was read at, the reader's scroll since is drift, and a transaction the engine is about to make re-reads `P` from the DOM first when the offset has moved (a spontaneous one — the observer's — takes it as stored, with the drift, save that a measure holds the record the reader has scrolled down to since, #s1369; so does one on a page laid out anew since `P` was read, with the drift only where an input of the reader's that can move the view came after it or is under way, #s886); a drag end, a jump they asked for, a follow acquired or released by their scroll assign it. Nothing else — not a measure, not an estimate, not a mount, not a rewrite. | #98, #132, #138, #194, #s886 | **policy** — `syncAnchor()` re-reads `P` after every path; `scheduleSettle` DROPS an owed correction and re-reads; a model anchor was written from shifted sums (#194) | **construction** — `P` is a field; the only assignments are in the reader's handlers (§4.1) |
| **I2** | **Every `scrollTop` write is `place()`, derived from `P`.** One call site in the engine, traced with the `P` it wrote from; a page that wants to move the reader asks the engine (`jumpTo`, `pageBy`, `reveal`), which sets `P` first. Ending a smooth write where it is (`stopFlight`, #s1411) moves nothing, and is none. | #180 ("not writing displaces them by the correction withheld"), #191, #194 | **not held** — three engine sites (`restoreDomAnchor`, `restoreModelAnchor`, `convergeBottom`), and the pages write the same scroller behind the engine's back: the app shell in four places (the jump's landing loop, `viewport.js:279`; a restore, a reveal and the page keys in `app.js`, plus `scrollIntoView` on a head), the classic page in about twelve (`window.scrollTo`/`scrollBy` on its jump, landing, restore, search, spy-click and drag-select paths). A page write carries no input stamp, so `onScroll` reads it as displacement — and heals it if following. | **construction** — `frame.scrollTo` is private to `place()`; the pages' writes become engine calls that set `P` |
| **I3** | **The sums are a pure function of (heights, applied estimates, skips).** Rebuilt, never patched. | #94, #165 | **construction** (`prefixSums`) | same |
| **I4** | **The applied estimate changes only inside a transaction that holds `P`.** The sums never read the live mean. | #194 | **policy** — `settleEstimates` applies at rest or arms a timer; the timer captures an anchor, applies, restores; with no anchor and not following it restores nothing (known gap) | **construction** — `apply()` is reachable only from `transact()` (§4.3) |
| **I5** | **A record contributes at most one share to the mean.** Measured again → the share is replaced; gone → withdrawn. | #194 | **construction** (`learn(height, previous)` / `forget`) — in two page implementations | construction, in the engine (§4.4) |
| **I6** | **The pads are written before any layout read in a reconcile.** The page's height never shrinks between a DOM mutation and its pad write. One write may wait (#s755): in a records transaction with a mount to follow, a bottom pad that only grows waits for the mount while the top pad does not shrink, since the pads then leave the page no shorter than it was; an estimates transaction or a return from hidden writes both at once, its mutation able to shrink what is mounted. In a glide, a remeasure scales the sums to a column's new width, or clears them, and the top pad keeps its height: what the sums above the window gave or took is debt at once, as the placement would make it a moment later (#s1379), so the page is no shorter by what the top pad would have lost. Where the pad can't hold the placement, it gives that debt back before it yields. | #179 | **construction** (the order in `reconcile`; a comment holds it) | construction, and the contract pins the order |
| **I7** | **A change that has already moved the DOM is placed synchronously, before paint — when `P` is an anchor.** A grown row, a mounted run, a re-rendered record above the reader: the write that puts `P` back lands in the same task, gesture or no gesture — not writing IS the displacement. When `P` is the tail the write is a convergence, not a correction: the growth is below the reader, and under a gesture it waits (#165 — a tail rewrite once a second slammed a reader crawling up inside the hold slack back to the end, seven times). | #132 (before paint), #180 (scroll path) | **policy** — immediate on the scroll path and inside the observer; DEFERRED as `owed` elsewhere and dropped by the next user scroll (#138) | **construction** — a transaction that touched the DOM cannot end without `place()` |
| **I8** | **A change that has NOT touched the DOM may wait for rest, as a whole.** An estimate application, a provisional height. Deferred as a transaction, never as a write: the sums do not move until the write can land with them. | #194 (the wheel dropped the correction, the sums had already moved) | **policy** — the estimates timer | policy, one timer (§4.2) — the browser gives no end-of-gesture event for a wheel or a trackpad; time is the only signal |
| **I9** | **Growth below `P` never moves a non-following reader.** | #98, #103 | **tests** (`scenario_unpinned_holds_to_the_pixel`, the growth scenarios) — true because I1/I3 hold on those paths | construction from I1 + I3 + I7: `P` is above the growth and the write is derived from `P` |
| **I10** | **A jump lands on content.** `P := (target, landing)`; the window is chosen around the target; `place()` puts it there. | #66, #191 | **construction** (`rangeAround`, the landing loop) — but a fling INTO a pad had no anchor at all until #191's model form | construction — the model form of `P` is the fallback source, always |
| **I11** | **The record under `P` is mounted after every transaction.** The window is chosen around `P`, never around the raw offset, whenever `P` has an anchor source. | #194 (the walk unmounted the record under the reader), #66 | **policy** — `updateWindow` ranges around the anchor; a delta's reconcile mounted above mid-gesture until the lo-hold patch | construction — `range = rangeFor(P)` in `transact()`: `rangeAround` for an anchor or model `P`, `rangeAtEnd` for the tail (stage 5); the lo-hold patch goes |
| **I12** | **A rewrite that moves `P`'s record takes `P` along; one that drops it falls back to the model form captured before the rewrite.** The page says where each item and row went (`went`, `goAlong`). An id naming a different record at another index is detected by index, not trusted; at the SAME index it isn't detectable, which is why the page has to say. | #165, #s1388 | **partly** — `indexOfIdentity` scans; a dropped key logs `restore:unmounted` and stays put | construction — `transact()` captures both forms before a rewrite; the anchor is validated by index+key |
| **I13** | **Follow is dropped only by the reader.** | #103, #165, #185, #213, #s524 | **construction** (`classifyScroll` on the reader's scroll, a move up keeping it only at the true end; `readerReshaped`; `confirmFollow` before a transaction begins, which applies the reader's own scroll when the browser delivered the event late) | same |
| **I14** | **Under a drag nothing is written; at release `P` is re-read from where the thumb left it.** | #98, #132 step 3 | construction (`beginDrag`/`endDrag`) | same |

**What today's engine holds by construction:** I3, I5, I6, I10 (mostly), I13, I14.

**I13 and the late scroll event (#213).** Follow is released in the scroll handler, and the browser
can deliver that event most of a second after the wheel (measured at the wheel's own clock: 6, 4,
1018, 1019, 939, 7 ms). Inside that window a transaction places at the tail, correctly by its own
lights, and the reader's scroll is then never classified at all — by the time the event arrives the
gap is 0 and `classifyScroll` reads "already following". `confirmFollow` closes it: at the start of
a transaction, if the offset is not where the engine last left it, the reader moved it, and the
same `classifyScroll` runs on what is true now. That holds only while the reader is moving the view
(input within the intent window, a held thumb, a touch glide; #s481). Otherwise the move may be the
browser's: a clamp lands at the bottom of the layout it happened in, which need not be the layout the
transaction reads. On an iPad the list's fold took the phone reader's foot pad a layout before the
transcript's box shrank, the offset clamped 150px above the end that followed, and a follower was left
191px above it. Nor does the order of input and transactions tell the two apart, since a move that
started with the reader's input can land after transactions that ran since it. The late event does:
its stamp is the move's (measured in Chrome, an event delivered 32ms late carried the time of the
offset change). So the transaction leaves follow as it is and the tail waits for that event
(`unheard`, at most two seconds), which the scroll handler classifies as it classifies any: the
reader's move drops follow, the browser's is healed to the end. While it waits the window stays
mounted at the end, so a move farther than the overscan with no input behind it (the browser's
find) shows blank until its event arrives. The test is the engine's BELIEF rather than the gap,
because a gap alone would unfollow on every growth — growth adds content below without moving the
offset. It runs BEFORE `following0` is read, since it is the deferred half of the scroll handler
rather than a decision the transaction makes; with the call inside that window the check fired
exactly as it should have, one I13 `{from: true, to: false}` on a `records` transaction in two runs
of three of the runaway replay. Where no write says where the offset is and no event is coming that will, the
engine takes the offset as it is for its belief (`knowOffset`): a transaction that leaves the model
empty (a session's records replaced, the browser clamping to what is left), and a wait that lapsed. Kept
at the old belief, the new session's records read the clamp as a move nobody heard and its tail waited
for the event (#s431), and the converge after a lapse read the same move as unheard again and waited
again, every two seconds, for as long as no event came. While the tail waits for that event, the
follower is held by what is on screen, as any reader is (`holdTail` in `transact`; never under a held
thumb or a smooth write in flight, and a measure that heard nothing new stays quiet), and the tail is
placed when the wait ends. Left as the tail, a prepend of
the session's earlier turns landed under an offset that stayed in pixels, and the event, once it came,
left the reader on turn 7 of 60 (#s431). The event awaited is then classified even at the offset the
hold wrote, since it is still the move's (`unheard.held`).
**By policy (timers/guards):** I1, I4, I7, I8, I11.
**Only by tests:** I9, I12 (half).
**Not held:** I2 — and this is the count to keep in view: 3 write sites in the engine, ~16 more in the two pages, every one of them a place where `scrollTop` moves without `P` knowing.

**The case that holds each, today** (all in `claude-replay-browser-tests/tests/scenarios.rs`, run on
both surfaces unless named otherwise):

- I1 — `scenario_unpinned_holds_to_the_pixel`, `scenario_scrolling_back_during_growth_holds_between_scrolls`,
  `scenario_a_reader_above_a_growing_tail_moves_only_by_their_wheel` (#194).
- I2 — nothing holds it today: `scenario_the_trace_records_what_the_engine_did` records each write
  but asserts no single path; the node contract will pin the one call site once it exists.
- I3, I5 — the node contract (`prefixSums`; the #194 `HeightGuess` block).
- I4, I8, I11 — `scenario_a_reader_above_a_growing_tail_moves_only_by_their_wheel` (red before #194),
  `scenario_a_gradual_walk_forward_keeps_its_place` (forward only), `scenario_the_page_stops_growing_once_it_knows_what_a_record_costs`.
- I6 — `scenario_the_tail_is_a_wall` (#179), `scenario_a_clicked_control_at_the_tail_does_not_strand_the_reader`.
- I7 — `scenario_growth_above_is_corrected_before_paint`, `scenario_a_growth_in_a_nested_record_holds_the_reader`
  (#176), `scenario_a_growth_in_a_visible_records_head_holds_it` (#178), `scenario_a_growth_around_the_run_displaces_the_reader`
  (#140 step 4), `scenario_a_landing_holds_through_a_growth_above_it`,
  `scenario_collapse_all_inside_a_nested_record` (#s977: what the placement held, and a record folded under the reader),
  `scenario_collapse_all_after_reopening_inside_a_nested_record` (#s979: a landing folded under the reader, held on the line),
  `scenario_collapse_all_after_a_deep_link_into_a_nested_record` (the review of #s979: a landing held by a row keeps its line),
  `scenario_expand_all_keeps_the_record_below_one_under_the_bar` and
  `scenario_collapse_all_folds_a_record_to_end_under_the_bar` (#s986: what lies under a bar over the view's top is out of sight).
- I9 — `scenario_holds_when_unpinned`, `scenario_unpinned_inside_an_open_turn_holds_to_the_pixel`,
  `scenario_growth_above_the_reader_in_the_same_turn_holds`, `scenario_learning_heights_only_grows_the_page` (#184).
- I10 — `scenario_a_long_jump_lands_on_content` (#191), `scenario_deep_jump_then_page_and_step`, `scenario_step_and_page`.
- I12 — `scenario_reading_inside_a_long_open_turn_holds_through_rewrites`, `scenario_queued_prompt_shows_its_text` (#165),
  `scenario_a_pickup_leaves_the_line_the_reader_is_on`, which `…_a_pickup_leaves_the_text_the_reader_is_in` runs too (#s1388).
- I13 — `scenario_follows_the_tail_when_pinned`, `scenario_a_nudge_keeps_the_tail` (#127), `scenario_a_fold_opened_at_the_tail_does_not_snap_back`
  (#185), `scenario_folding_near_the_tail_keeps_the_scroll` (#190), `scenario_resize_while_pinned`.
- I14 — `scenario_a_press_in_the_gutter_is_not_a_thumb` (#140 step 4), and `app_shell_lets_the_thumb_own_the_position_while_dragged` (app shell only — the case that proved the code path with a synthetic pointer, #98).

The three policies are three timers — `settleTimer`, `estimatesTimer`, `bottomTimer` — plus the
`owed` debt that connects them. Each was right for the bug it closed and each has a documented
interaction with the others (#138 drops what #132 owes; #194 had to route around both). §4 replaces
them with one state and one timer.

---

## 3. The seams

What a page implements (the contract), and what the engine owns outright.

### 3.1 The page implements

| seam | contract |
|---|---|
| `count` | getter; the stream's length now |
| `identityAt(i)` | a string stable across a rewrite that re-emits the same positions; never empty (the classic page prefixes `@i` as a defensive fallback) |
| `kindOf(i)` (§4.4, stage 3) | the estimator kind for record `i` (the app shell: `user`/`assistant`/`process`; the classic page: one kind, `record`); with a floor per kind passed at construction (`floors`, `defaultKind`) |
| `heightFor(i)` / `setHeight(i, h)` / `clearHeights()` / `scaleHeights(ratio)` | where measured heights live — persistence only (the app shell keeps them per session, the classic page in an array): the engine learns from every measure before it hands the height over; `scaleHeights` keeps rule 5's floor |
| `skipAt(i)` | default none; a skipped record has no height and is never mounted |
| `renderAll()` | default never; mount everything (the classic page's small filtered set) |
| `renderItem(i)` | index → a detached element stamped with its identity (`data-unit-key`) and, for the anchor's row form, `[data-block-index]` rows |
| `keepsEqualUnits` | default false; true where a unit is all markup (no handler closes over data it does not draw), so a unit drawn again into the markup it has keeps its node rather than being swapped for its copy (#s755: the app shell, whose `renderItem` paints a fresh unit as `afterRender` paints the window before the compare). A kept unit skips `fitPlaceholders` (a placeholder carries its height and is never equal) and still goes through `afterMount` with the fresh ones, so a prompt that fit at the old width is clamped at the new one |
| `afterMount(units)` | the units a mount drew again, attached, before measurement: the fresh ones and any it kept (`keepsEqualUnits`). Both pages clamp long prompts here, and the app shell draws diagrams; a pass must write nothing where it decides nothing has changed |
| `afterRender()` / `afterScroll()` / `afterTransaction()` / `followChanged()` / `remember()` | the page's hooks. **A spy that reads the DOM belongs in `afterTransaction`** (#209), not in the other two: a transaction mounts, measures, then PLACES, and both of those fire before the placement, so a spy that ran there can hold a reading from a window the place has since moved. Measured on the walk fixture — the sums swung ±15k px as estimates landed, the offset was corrected by ±5k to hold the reader's record still, and the app shell's turn bar sat three turns behind the engine's own belief until a one-pixel nudge repainted it. `afterTransaction` fires once, after the last of a queued run, and never while a smooth write travels — the arrival calls it instead. **What runs there must not read layout**: the app shell repaints its bar from the engine's own belief (the position's key), because forcing a rect read at the boundary moved the reader by 190px in the smooth-step case, and the classic page — whose spy has only rects to measure — keeps its spy on the scroll frame. |
| `following` | a get/set pair over the page's own flag |
| `frame` | `{scrollTop, scrollTo, clientHeight, scrollHeight, viewportTop, on, onKey, isScrollbarTarget, laidOut}` — the element scroller or the document. `onKey` is where the reader's keys are heard, and a frame without it hears them through `on`. The element frame hears them on the scroller, as every other input, and at the window for a key on the page's body: a click on the transcript's text leaves the focus there, and the browser still scrolls the box with a key from there (it scrolls the box the last press landed in), but that key never passes through the box. A follower's Page Up was read as the browser's move and undone (#s431). A key on the body is the reader's only when the browser scrolls with it (the arrows, Page Up and Down, Home, End, Space), the last press on the page landed in the scroller, and no handler took it (`defaultPrevented`, read in the bubble phase). Any other key there (the page's `+`, `\` folding the list), one after a press elsewhere (the browser scrolls that box, or nothing) and one a host's keymap took are no move of the reader's in this box. **With the scroller itself focused the same rule holds** (#s488): the app shell focuses its transcript on a mouse's press, since WebKit sends a key from a pressed node a redraw has since replaced to the frame and scrolls nothing, so a key whose target is the scroller is the reader's only when it is one the browser scrolls with and nothing prevented it; a key on a control inside the box is heard as before. `laidOut()` says whether the scroller has a box (#s464: a host can hide the view, and a hidden scroller reads every item as its margins and its offset as 0); while it has none the engine measures nothing, reads no `P` and writes none, a transaction changes the model alone (a prepend's translation of `P` is kept as the new `P`, and an anchor on the item after the prepended run takes its top from the sums), a jump drops the pin (the end is `follow`, which reads no gap), a move from the raw offset (a page key) moves nothing, and what was mounted waits for the page's pass and its placeholder fit; the first transaction with the box back runs those, drops a smooth write the hide stopped and a wait for a late event, mounts the window for `P` at the viewport it came back with and places `P` with no drift. The document is always laid out; a frame without `laidOut` is read as laid out |
| `mount` | `{top, window, bottom, content}` — the pads, the run, and what to watch for chrome growth |
| parameters | `overscan`, `slacks {acquire, hold, heal}`, `userIntentMs`, `rememberMs`, `clampIndex`, `landing` |

Removed from the contract by stage 3: `estimateAt`, `liveEstimateAt`, `applyEstimates` (the
engine owns the estimator), and the pages' share bookkeeping.

### 3.2 The engine owns

The window and its pads; the sums; the estimator; `P` and `place()`; the reader state (intent,
drag, follow) and its one timer; the observers (per item, the run, the chrome) and the measure
they drive; reconcile (mount/unmount/reuse by identity and index); the jump; the tail converge;
the trace. The page never touches `scrollTop`, the pads, or the sums.

### 3.3 What the page calls

| call | today | framework |
|---|---|---|
| records changed | `applyWindow(dirty)` (classic), `setUnits(units, changedUnit)` (shell) — two implementations of the same thing | `recordsChanged(mutate)` (stage 5, §4.11) — one transaction: `P0` read, the page's mutation, the window `P0` asks for, one placement |
| jump | `jumpToRecord(index, reveal)` (shell), `goTo`/`landOn` (classic) | `jumpTo(index, landing)` (stage 4) — `P := (index, landing)`; transaction |
| to the tail | `toBottom()` / `convergeBottom(commanded)` | `follow()` (stage 4) — `P := tail`; transaction |
| the reader reshaped the page | `readerReshaped()` | same (drops follow, clears intent — a click is not a scroll, #190) |
| the layout changed | `remeasure()` | same, as a transaction |
| re-render in place | `render()`, `replaceMounted(i)` | `rerender()` (stage 5, §4.11) — the same transaction, `dirtyFrom: 0` |

---

## 4. What changes (the #196 refactors)

Each item names the code it replaces and the invariant it converts from policy to construction.

The stages, as the work is cut (each a commit with its contract pins, held to the probes and the full
suite): **0** the design and the contract's vocabulary; **1** `P` stored and `place()` the only engine
write (§4.1, §4.8); **2** transactions, the one timer, the trace as the transaction log (§4.2, §4.3,
§4.5, §4.6, §4.8); **3** the estimator into the engine (§4.4, §4.9); **4** the pages' own scroll
writes become engine calls — jump, page, reveal, follow, the landing loops, and smooth motion the
engine owns (§4.10); **5** `recordsChanged(mutate)` / `rerender()`: one transaction where
`applyWindow`, `setUnits`, `replaceMounted` and `render` are today, and no page names a window (§3.3, §4.11); **6** the invariant check
mode (`violation` trace entries) and its no-violation scenario on both surfaces.

### 4.1 `P` becomes stored state, and `place()` the only write

- A `Position` value `{source: "anchor"|"model"|"tail", key, index, top, block, blockTop, offset,
  at, fallback}` held in `this.position` — `at` the offset it was read at, `fallback` the model form
  read alongside an anchor from the same sums (I12). Assigned at the START of a transaction the
  engine is about to make when the offset moved since it was read (`P := captureDomAnchor() ??
  modelAnchor()`), at the END of every transaction (the same position, where the transaction left the
  reader), by `endDrag` (nulled; the next update re-reads it where the thumb left it) and by the
  follow transitions. `onScroll` does nothing to it at all: a reader's scroll does not compute
  anything, and it does not erase anything either — the scroll is theirs, and `P` plus what they
  scrolled since it was read is where they are (stage 2 changed this from "marks it stale": see
  §4.8, the fling case).
- `place(P, drift)`: computes `want` from `P` — the anchor's rect when its record is mounted
  (exact), the model sums when not (`documentTopOf(index) + offset`), `scrollHeight` for the tail —
  plus the reader's `drift` since `P` was read, and writes it through the one `frame.scrollTo` call,
  traced as `place` with `{source, key/index, want, delta, drift}`. The drift is the transaction's
  to compute, once, at its start: nothing the reader does can land inside a synchronous transaction,
  so an offset change after its start is a clamp or the engine's own write, never theirs. Replaces
  `restoreDomAnchor`, `restoreModelAnchor` and `convergeBottom`'s write (stage 1–2); the jump
  landing loop's write is stage 4's. **I2 by construction in the engine.**
- The pages' own writes become engine calls: `jumpTo(index, landing)` (the shell's landing loop
  and the classic page's `goTo`/`landOn`), `pageBy(fraction)` (the page keys), `reveal(element)`
  (a search hit, a head brought into view — today `scrollIntoView` on the shell and a `scrollBy`
  on the classic page) and `restore(memory)`. Each sets `P` and places; a page never touches
  `scrollTop` again, and the contract greps for it.
- `indexOfIdentity` is an O(n) scan per call today; `recordsChanged` rebuilds a key → index map
  once per delta and every anchor lookup reads it.
- `readerReshaped` no longer has to clear the input stamp (#190): a DOM change is placed whatever the
  reader's state, so a click's intent window cannot withhold the correction. It still drops follow
  (#185).
- **The engine's own writes fire scroll events**, and they must not read as the reader's: a
  placement's scroll event lands inside the intent window, so `classifyScroll` would take it for
  the reader (a placement that changes the gap could flip follow) and it would mark `P` stale on
  every transaction. `place()` records the offset it wrote; `onScroll` treats an event whose
  offset is within a pixel of that record as the engine's own — no staleness, no classification,
  no window update — and clears it. A smooth placement (the classic page's local `goTo` and
  `stepHead` keep their ease: it is reference behaviour) records its TARGET instead and owns
  every event until the offset arrives within a pixel of it or the reader's next input, whichever
  comes first; the frame's `scrollTo` takes the behaviour flag, so it is still the one write path.
- **The browser may report an EARLIER own write after a later one** (#s568). iOS WebKit scrolls on a
  thread of its own, and after two instant writes close together it can hand the page the first
  again, the offset and the layout at it, through every read (the getter, a scroll event, a frame),
  before it reports the second. Measured on the 11-inch iPad Simulator (90 trials of two writes
  0-50ms apart): the first read back for up to 26ms after the second, whose own event came by 55ms;
  never once that event had come; every trial rested at the second. Taken as the reader's scroll,
  that event released a jump's hold, and the next transaction re-read `P` where the layout briefly
  stood: a reader who jumped to turn 307 was left on 306. So `place()` keeps the instant writes made
  within `ECHO_MS` (120ms, about twice the measure) of each other, and until a scroll event reports
  the latest, an offset at one of the earlier ones is an ECHO (`echoOf`): `onScroll` ignores it, and
  the questions that ask whether the reader moved (`positionFor`, `syncPosition`, a transaction's
  drift, `place()`'s correction, a landing's decision, I1) read the latest write in its place
  (`readTop`). The layout IS at the echo, so what is read on screen while it lasts is moved by the
  difference to describe the view at the latest write: a captured anchor (`captureDomAnchor`, which
  judges what is visible against the viewport moved there, and `anchorAfter`) and a model position
  (`modelAnchor`) carry the latest write as their offset, the window chosen from the offset
  (`rangeForScroll`) is the one there, and the checks that read the screen (I7, I10) read it there
  too. Read as it stood, a capture named the echo's offset and the next placement wrote it for real,
  or chose an item the reader could not see; a fallback mount missed the reader; and every
  transaction during an echo reported the echo's distance as an I7 displacement. The node contract
  holds the capture and the window over a frame that reads the earlier write. The record is forgotten wherever `wrote` is
  (the reader's input, a drag, a hide, an event that was theirs), a smooth write keeps none, an event
  delivered more than `ECHO_MS` after the latest write is no echo whatever its stamp, and nothing is
  written again: the browser rests at the latest write by itself. Chrome never echoes; the scenarios
  `*_keeps_a_jump_through_an_echoed_write` and `*_checks_itself_through_an_echoed_write` play one
  through a `scrollTop` setter shim, the second with a transaction while the echo shows.
- `transact()` is guarded against re-entry: an observer delivery or a page callback from
  `renderItem`/`afterMount` that reaches it while one is running is queued and run after, never
  nested.
- `owed`, `scheduleSettle`, `settleTimer`: deleted. There is no debt because nothing is dropped:
  a deferred transaction re-projects the CURRENT `P`, which the reader's own scrolls keep fresh.
  This is the #138 fix stated positively — the position that was "replayed late" was a stale
  capture; `P` is never stale because I1 gives the reader's scroll the write to it.

### 4.2 One reader state, one timer

The state is DERIVED from the clocks, never stored beside them: `readerOwnsPosition()` is
"dragging, or an input in the last `userIntentMs`" (as it always was), and the one timer
(`armRest`/`rest`) exists only to run what waited once that stops being true — re-armed by
`rest()` itself while it is still true, and by `endDrag`. Two things wait: a placement on the tail
(`pendingTail`, #165) and the sums taking a moved estimate (`estimatesPending`, #194). At rest the
estimates transaction runs first (it moves the sums, with `P` held across the shift), then the
converge. The estimates transaction measures the mounted window before the late apply (#s269): it
runs on a timer, and a size change the observer has not delivered yet (it delivers only in a frame,
and a headless tab draws lazily) is in the DOM but not the sums. The anchor's placement reads its
rect and held the reader, but the coverage test (§4.3, a placement that leaves the viewport on
unmounted territory) judged by sums without the growth, re-mounted around the raw offset and lost
the anchor. A measure that moves the mean applies it there, traced `late: false`, but for the size
observer's own: inside its report the estimate waits for the next task (#s1345), as moving the pads
there makes Safari raise a `ResizeObserver loop` error at the window. `applyAfterReport` takes it
then, traced `late: true`, or leaves it to the rest timer where a hand is on the page by then. Its
timer waits for that task alone, never for the reader. The three timers
(`settleTimer`, `estimatesTimer`, `bottomTimer`) became this one; `owed` and the settle's drop are
gone with them (§4.8). A page that stamps `lastUserInput` itself
(the shell's keys, until stage 4) is covered: the timer re-checks the clock when it fires.

**Why a timer remains (I8):** wheel and trackpad gestures end without an event. A fling is a
sequence of scroll events with no input behind them; the only way to know the reader has stopped
is that no input has arrived for a while. That is one policy, stated once, and it decides only
WHEN a model-only transaction runs — never whether a position is written.

### 4.3 Transactions

```
transact(cause, { mutate, range, measure, position, spontaneous, relaid, tail, commanded })
  startTop = scrollTop
  P0 = positionFor(…)          // the tail while following (unless the reader's own scroll batch);
                               // nothing while dragging (I14) or for a jump; a page's own capture;
                               // the stored P as is for a spontaneous change, and for a page laid
                               // out anew since P was read (a remeasure, or a column whose width is
                               // not P's, #s886); else re-read when the offset moved since (I1)
  drift = P0.at != null ? startTop - P0.at : 0                        // the reader's scroll since
                               // — none across a relayout with no move of theirs since P or under
                               // way (#s886, `movedByReader`), nor for a move up that ends on the
                               // furthest offset there: the browser's pull as the page got shorter (#s1387)
  mutate()                     // heights, estimates, skips, records
  rebuildPrefix()              // I3
  if mutate: updatePads()      // the pads follow the sums BEFORE a mount decides it has nothing to do;
                               // in a records transaction before a mount, a bottom pad that only grows
                               // waits for it while the top does not shrink (#s755: an append wrote its
                               // estimate there and the mount took it back out)
  mount(range(P0)) | measure() // pads first (I6), then the DOM, then the measure
                               // a measure that heard a change holds the record the reader has scrolled
                               // down to since P, where it stood, with no drift (#s1369)
  if mutate and mount: updatePads()   // what a mount that kept its range left unwritten
  if reflow: P0 = relined(P0, reflow)   // the first line in sight before the step keeps its line (#s985)
  else if width changed since P0 or rescale: P0 = rescaled(P0)   // its share above the view at the row's height now (#s913; a code-size step, #s982)
  placed = P0.tail ? (commanded || resting ? place(tail) : defer("tail"))   // #165
                   : place(P0, drift)                                        // I2, I7
  if placed && viewport shows unmounted territory: mount(rangeForScroll()); place again   // #191
  syncPosition(P0 if placed, no drift)   // P re-read where the transaction left the reader, less the remainder of P0's placement
  trace(cause, …)
```

Deferral is per KIND, not per transaction: the DOM and the sums always change now; only a tail
placement and an estimate application wait for rest (I8), on the one timer (§4.2). The
"deferrable reconcile when a delta mounts above a moving reader" branch and the lo-hold patch it
stood for are gone: with the placement synchronous, a mount above a moving reader is placed back in
the same task (the fling case measures exactly that), and there is nothing to hold off.

Every path that changes the sums goes through it: the observers' measure (not deferrable — the
DOM already moved; the write is deferrable only when `P` is the tail, above), reconcile (not deferrable when it mounts on the reader's own scroll path;
deferrable when a delta wants to mount above a moving reader — the lo-hold patch goes, the
transaction simply waits), estimate application (deferrable), `recordsChanged` (not deferrable —
the tail must render — but its estimate application inside is), `remeasure` (not deferrable),
`jumpTo` and `follow` (never deferred: they are the reader's).

**I1, I4, I7, I11 by construction.** The "no anchor and not following" gap in the old
`scheduleEstimates` cannot exist: `P` always has a source — `syncPosition` stores the model form
when nothing mounted is on screen.

**Why a write under a gesture is safe to rely on.** The engine has written `scrollTop` under the
wheel on every scroll batch since #180 (`updateWindow(null, true)`), and trackpad momentum is
delivered as wheel events, so the walk and the growing-tail scenarios (#194) are already evidence
that a placement during a fling neither stutters nor dies. What #132 step 3's deferral protected was
a STALE position — a capture from before the reader moved — not the act of writing; with `P`
re-read at the start of every transaction there is no stale position to replay. #196's step 0 is
the one case that pins this before anything else moves: growth above the reader during a momentum
fling, both surfaces, holding to the pixel. Written and measured on 2026-09-12
(`scenario_growth_above_the_reader_during_a_fling_holds`, `known_red_196`): a 300px growth above
the reader at the fourth of twelve decaying wheels moved them 503px for 780px of wheel on the app
shell and 484px on the classic page — the growth, never placed back.

**…but not under a TOUCH glide (#372).** All of the above is true of momentum that arrives as wheel
events, which honour a write. A fling on iOS does not: after the finger lifts the page glides on with
no input behind it — only scroll events — and an offset written into that glide does not stick; the
glide carries on from its own position (#340 found it for the tail-first head landing). The engine's
rest clock sees only input, so 320ms into a glide it believed the reader at rest: it applied a moved
estimate (the sums shifted by tens of thousands of pixels) and wrote corrections, and the glide threw
them away. The next transaction read the glide's offset as the reader somewhere the window did not
cover (I11, I10) and placed again: the owner's export shows the turn under the reader swinging between
444 and 405, 25 violations in 46 seconds (`tests/fixtures/history/phone-jitter-app.json`). So a page
that knows a touch glide is under way says so (`absorbCorrections`; the app shell from the finger's
first `touchmove` until `whenStill` confirms a still view — never from `touchstart`, #s25: a TAP is
not a glide, and a pane a tap had opened re-anchored the reader inside that window; a finger is
counted down until its touch ends, heard at the window, wherever the touch began, and on the
element it began on too, since a touch's events go to that element wherever it is by then: the
live turn redrawn under the finger took its touchend out of the page, the glide never ended and
the tail waited for good, #s431), and while it lasts:
- **a correction is absorbed, not written**: the top pad gives up (or takes) exactly the shift, and the
  model's origin moves with it (`padDebt`, carried by `contentTop`, so every offset ↔ record conversion
  stays exact); the reader's content stays where the screen shows it. Inside a size report the bottom pad
  takes what the top one gives until the next task (`padHeld`, #s1351), so the content stays as high as
  the browser just read it, and no `ResizeObserver loop` error comes. Where the browser has just pulled
  the offset onto the page's end, the pad gives only what the end allows, as a write goes (#s1387);
- **a correction the pad cannot hold is yielded**: no write, the reader is where the glide put them,
  the window mounts around that offset and `P` is re-read there (`placed: "yielded"`; one visible jump
  at worst — only where content above was estimated far too short with too little estimated above it).
  The session's top is where that happens, so the rows near it are measured beforehand, while the view is
  still (#s1361, `topRowsFrom`): within three overscans above the window, one overscan at a time. Only a
  height known before the glide helps: in it a write is lost, and the pad can't give what it hasn't got;
- **the window keeps the edge the reader heads toward** (`keepLeadingEdge`, #s961): a scroll update
  does not trim the first unit on the way up or the last on the way down. Units just mounted at an
  edge at the estimate and measured taller fill the overscan with fewer of them, and the next update
  gave the extra ones back, only for the glide to mount and measure them again a moment later (2 of
  60 slow classic drags at a phone's transcript width, #s957). The heading is the glide's own
  (#s978): taken once the offset has gone `GLIDE_TURN_PX` (24) one way from where the glide began
  (the offset before its first move), then measured from the furthest it went, and turned only when
  the offset comes back that far from there; until it has one the window trims neither edge. Taken
  from the offset's last move, a 3px read against a downward fling (a Simulator walk, as a live
  record arrived) kept the first unit for one update and let the last go
  (`classic_page_a_downward_glide_keeps_its_last_unit`, `app_shell_…`), and so did a glide whose
  first move was that read (`…_a_glide_s_first_step_back_keeps_its_last_unit`). A records change during the
  glide keeps the edge too (#s978, `leadingEdge`, applying the heading the updates sampled): with the
  plain window it gave the kept units back at each record that arrived, for the glide to mount them
  again (`…_a_record_in_a_downward_glide_keeps_its_last_unit`). Only for an append or a run rewritten
  in place, which leave every mounted index naming what it did; a prepend (`{from, shift}`) and a
  rewrite from inside the window take the plain window. A command's landing takes its own window,
  the destination's: the reader asked for that place, the glide's heading says nothing about it, and
  a jump far off would not overlap the mounted window anyway. A remeasure takes the plain window
  too: it rebuilds and measures every mounted unit at the new width, so a kept edge saves no measure
  and would be one sized for the old width. The edge behind trims as ever, so the window stays
  bounded. The glide's end mounts nothing (`settle` places, it chooses no
  range), so the window stays as the glide left it until the next transaction that chooses one: the
  estimates or the tail that waited for the glide, else the next scroll update;
- **the estimate and the tail wait** (`readerOwnsPosition` includes the glide);
- once still, **one write settles the debt** (`settleDebt`, a `settle` transaction) and `rest` runs what
  waited. A command's destination, a smooth write and the tail are written as ever. Since #s947 the
  classic page has the same glide, from the engine itself (`touchGlide`, `listenForGlides`), and
  since #s984 the app shell asks the engine for it too, in place of its own copy in `Viewport`, whose
  test is whether a finger landed in the transcript; on the classic page it is held by
  `a_phone_slow_drag_into_estimated_units_moves_the_classic_page_by_the_finger_alone` (its
  first-unit check by `a_phone_slow_drag_keeps_the_classic_page_first_unit`, #s961). There the
  frame is the window, which hears every touch, so `touchGlide` is the page's test of a touch's
  target (`pansDocument`, #s955): a finger moving a box that takes the pan for itself (the turn
  list, the task panel's list, a menu while it overflows, the image view, and on a phone the side
  list's open layer, which scrolls as a whole since #s957) starts no glide
  (`a_finger_held_on_the_classic_side_list_does_not_hold_the_tail`,
  `a_finger_scrolling_the_classic_phone_side_list_layer_does_not_hold_the_tail`), and one anywhere
  else pans the document and glides, the side list's head and usage lines included where the list is
  a column, which are no scroll box
  (`a_document_pan_from_the_classic_side_lists_usage_line_moves_the_page_by_the_finger_alone`). The
  same test, put once to each finger where it lands, decides which fingers the glide counts (#s960):
  a finger resting on the turn list held a glide another finger had begun on the transcript until it
  lifted too, long after the view was still
  (`a_finger_resting_on_the_classic_turn_list_does_not_hold_a_transcript_glide`); on the app shell
  a thumb resting on the session list did the same until #s984
  (`a_finger_resting_on_the_app_shell_session_list_does_not_hold_a_transcript_glide`). Stillness is
  timed with the engine's `GLIDE_STILL_MS` and `GLIDE_STILL_READ_MS`. On the app
  shell the glide is held by `a_phone_fling_over_under_estimated_answers_does_not_jitter`
  and `sandbox_phone_jitter_app_replays` (the owner's export: 76 engine writes into glides and 8 glides
  with a turn against them on 1.344.0, none after).

### 4.4 The estimator moves into the engine

`this.guesses = new Map(kind → HeightGuess(floor))`, `this.shares = new Map(key → {kind, share})`.
`setHeight` in the engine learns/forgets; the page's `setHeight` only persists. `recordsChanged`
forgets the shares of identities that vanished. **I5 in one place.** `apply()` is called only from
the estimate transaction. The classic page's `recShares[]` and the app shell's `this.shares` go.
Landed as stage 3 (§4.9); until stage 5's `recordsChanged`, the shell's `setUnits` calls
`forget(key)` and the classic `resetFrom` calls `forgetFrom(from)` before it truncates.

### 4.5 The tail converge is observer-driven

`follow()` sets `P := tail` and places. Every later transaction, while following, ends with
`place()` to the tail — including the ones the per-item and run observers raise when heights
settle after the mount. The seven `setTimeout(0)` passes go; `bottomTimer` goes. Under a gesture
while following, tail transactions are deferrable (the growth is below the reader; #165) and the
reader's scroll past the hold slack, or up from the true end (#s524), unfollows first (I13).

### 4.6 The trace becomes the transaction log

Each entry is one transaction: `{cause, P0, deferred, mutated: [index, from, to, kind], lo, hi,
pads, want, delta}` — the shape #197's action-and-state history records and replays.

### 4.8 Stage 2 as landed (2026-09-12)

What landed: `transact()` with the shape above; one reader timer; `place(P, drift)` as the engine's
one write with no policy of its own; the model form captured with every anchor and used when the
anchor's identity is gone or names another record by index (I12); the engine's own scroll events
recognised by the offset they wrote (`scroll:own`); the observer-driven converge (one pass per
transaction, the seven timed passes gone); `owed`, `scheduleSettle`, `settleTimer`,
`estimatesTimer`, `bottomTimer` and the #194 lo-hold deleted; `readerReshaped` no longer clears the
input stamp. The trace became the transaction log (§4.6; `docs/notes/viewport.md` has the vocabulary).

Three rules the design did not state, each found by a real-session probe on the day and each
worth stating because the suite was green through all of them:

1. **A reader's scroll moves `P`; it does not erase it.** The design said `onScroll` marks `P`
   stale and the next transaction re-reads it. For a change that has ALREADY moved the DOM — the
   fling case: a growth above the reader mid-fling — the observer fires in the same rendering
   update as the scroll event, and a re-read then describes the displaced view and corrects
   nothing: 503px of motion for 780px of wheel, unchanged by removing every deferral. `P` carries
   the offset it was read at, and the reader's scroll since is added to the placement (§1.7).
2. **The drift is computed once, at the transaction's start.** Measured from the current offset
   inside a transaction it counted the engine's own write as the reader's (a second mount in the
   same transaction placed the reader 4,589px past the anchor it had just put back) and a
   browser clamp too (the page shrank above a reader near its end when the sums took a smaller
   estimate: 1,882px of clamp, placed twice).
3. **The pads follow the sums before a mount decides it has nothing to do**, and a second mount
   in one transaction happens only when the viewport actually shows unmounted territory. An
   estimate transaction whose range came out unchanged wrote no pads, so the DOM and the sums
   disagreed and the coverage test read the new sums against the old page: a window 400 records
   above the reader on the classic page, and the owner's #194 walk cycling backward again on the
   shell. And the offset-based range disagrees with the one around `P` at its edges by
   construction; re-mounting on that alone mounted two windows per transaction, each measuring the
   shell's edge unit 11px differently. That was #201, fixed with stage 5: not the first-child rule
   this note first blamed (overridden for every production turn kind by a later rule of equal
   specificity) but two rules keyed on a mounted SIBLING — the demo's
   `.process-surface + .turn.assistant{padding-top:4px}` (15px at the window's top edge, 4px once
   the process above was mounted) and production's own `*:has(+ .process-surface){margin-bottom:8px}`
   at the bottom edge. The shell now stamps each unit root with its neighbours' types from the
   model and production carries each such rule again keyed on the stamps, so a unit's height is
   the unit's; `scenario_a_unit_height_does_not_depend_on_the_window_edge` holds it on both
   pages, margins included, eight edges up and eight down.
4. **A converge follows a change.** The observer's initial notification for every freshly observed
   element is a measure that changes nothing; a tail placed on it anyway snapped a following reader
   who had nudged up inside the hold slack straight back (#127's case, and the classic page's
   "leave the tail first" cases; since #s524 a nudge up lets go of the tail at once). An observer-driven measure that measured nothing new places
   nothing, as the old converge ran only on `changed`. And the tail's target is the furthest the
   offset can go, not `scrollHeight`: written as `scrollHeight` the browser clamps it and every
   placement reads as a full-viewport correction that was never made (twelve in a row on a quiet
   page, in the trace).
5. **A write under the wheel is not what fights the reader.** `scenario_the_readers_motion_is_never_fought`
   asserted the old policy (no write while the intent window is open). The case now asserts what
   the reader can measure — the same record at the same screen offset through the storm, to the
   pixel — and prints the count rather than asserting it; measured on the committed engine, both
   pages wrote none during the storm (one intermediate build wrote once on the classic page, and
   the case is written so that a write which undoes displacement passes).
6. **The rest timer fires exactly at the end of the intent window.** The old engine re-checked
   ownership `userIntentMs` after each deferral, at whatever phase that fell; the one timer arms
   for the remainder of the window after the last input. `scenario_a_converge_yields_to_the_reader`
   drives a 7px notch every 200ms from the harness, and a CDP round trip under load pushed that
   past the classic page's 300ms window (two of three runs alone: the converge landed, as the rule
   says it may once a hand pauses); the old engine caught the same lapse only when its check fell
   inside it. The case now drives the crawl from inside the page, at the cadence it describes.

Measured, before → after, on the owner's sessions (hermetic copies, both pages):
`scenario_growth_above_the_reader_during_a_fling_holds` 503px / 484px lost → 0 (the `known_red_196`
marker came off); the unfold probe near a live tail on the classic page, worst wheel 51px → 1px
(the same 51px on the stage-0 and stage-1 engines — the deferred-then-dropped correction, entries
312–321 of its trace); the walk and the runaway probes unchanged (no backward turn, no motion after
the hands come off); the full browser suite green on both pages.

### 4.9 Stage 3 as landed (2026-09-12)

A move with no behaviour change, held to the same acceptance as stage 1: the probes must read the
same numbers before and after. What moved, and what had to survive it:

- **The engine constructs the estimator** from `floors` (required: a page must say what a record
  costs at least) and `defaultKind` (the first floor unless named). `kindOf(i)` is the one seam a
  page overrides; the app shell's fallback — a unit of a type with no floor learns as a `process` —
  is `kindFor(i)` in the engine now, and the classic page's single kind is `record`.
- **Learning is in `measureMounted`**, `learn(i, h)` immediately before the page's `setHeight` —
  so the classic page's `replaceMounted`, which reaches `measureMounted` directly, still learns.
  The page's `setHeight` is persistence and nothing else.
- **`clearHeights` / `scaleHeights` split**: the page clears or scales the heights it stores
  (each floors them at its own value, which stays page-side), the engine resets or scales the means
  and the shares beside it, in the remeasure transaction's mutation step.
- **Vanished identities**: the shell's `setUnits` calls the engine's `forget(key)` (was its own
  `forgetShare`); the classic `resetFrom` calls `forgetFrom(from)` BEFORE truncating, while the
  dropped records' ids can still be read — the same shares it forgot by index before, now by
  identity.
- **The `HeightGuess` docblock** describes the class below it (the mean over distinct records) and
  says where the shares live.
- **The contract** pins the engine's `learn`/`forget`/`forgetFrom`/`applyEstimates` shapes, the
  `floors` requirement, both pages' persistence-only `setHeight`, and that neither page names
  `HeightGuess(`, `this.guesses`, `this.shares`, `recShares` or `estimator.` any more.

### 4.10 Stage 4: the pages' own writes become engine calls (design, 2026-09-12)

The first stage with policy in it. Stages 1–3 moved code; this one decides what a move the reader
ASKED for does to `P`, to the pin and to the window, and who owns a smooth scroll. Written before
the first edit, and the acceptance is the probes again — all three go through `jump_to_turn`, which
is exactly the path this stage changes, so the numbers may legitimately move here for the first
time since stage 2; a row that moves states the before, the after and the reason.

**Inventory.** Every write to the transcript scroller on either page today (the code pane's, the
outline pane's, the sidebar's and the task box's own scrolls are excluded — #173, a control moves
its own pane — and the contract says so):

| site | what it is | today | becomes |
|---|---|---|---|
| classic `setFilter` landing (`scrollTo(streamTop()+P()[ti]−anchorTop)`) | hold the anchored record across a filter change | instant, correction, no stamp today | `jumpTo({index: ti, top: anchorTop})` |
| classic `landOn(id, dy)` write + 3× re-land loop | a session restore to a record at an offset | instant, stamped today | `jumpTo({index: ti, top: dy}, {intent: true})` (as today); the loop goes |
| classic `applyPendingRestore` fallback (`scrollTo(0, st.y)`) | a restore to a raw offset | instant, stamped today | `scrollTo(st.y, {intent: true})` (as today) |
| classic drag-select tick (`markIntent(); scrollBy(0, −speed)`) | the reader dragging a selection into the band | instant, gesture, per 16ms | `scrollBy(−speed, {intent: true})` |
| classic `toggleFold` hold (`scrollBy(0, y1−y0)`) | keep the clicked head where it was through the fold's height change | instant, correction | `holdThrough(() => setFold(…))`: a `hold` transaction on the reader's own `P` (the head's position whenever the head is on screen; a head above the viewport held nothing — see the landed notes), no intent |
| classic `toggleFold` nudge (`r.top<96 && r.bottom>96 → scrollBy(r.top−104)`) | bring a head clicked on its sliver under the bars into view | instant, no intent (the audit reaches it by synthetic click) | `reveal(head, {top: 104})`, the page keeps the condition |
| classic `goTo(target, instant)` | land a turn / a stepped target at `GOTO_Y` | smooth unless `instant` | `reveal(target, {top: GOTO_Y, smooth: !instant})` |
| classic `goToId` unmounted fallback + 3× re-land loop + `holdLanding` (2s timer loop) | a jump to a record by id | instant, gesture | `jumpTo({index: ti, top: GOTO_Y}, {dirtyFrom: ti, intent: true})`, then `reveal(el, {top: GOTO_Y})` for a nested id; both loops and `holdLanding` go |
| classic `stepHead` | keyboard over fold heads | smooth, no stamp today | `reveal(head, {top: 160, smooth: true})`, the page keeps its on-screen test; stamped (`intent: true`) since #s905, when its key stopped counting as a move of the view |
| classic `setFollowing(true); toBottom(true)` ×3 | the pill, End, a session opening at its tail | commanded converge | `follow()` |
| shell `jumpToRecord` landing loop (`scrollTop += top − landing; updateWindow(index)` ×3) | every jump: hash, turn, search, filter, outline | instant, stamped today (`lastUserInput =`) | `jumpTo({index, block: recordIndex, top: this.landing}, {dirtyFrom: index, intent: true})`; the loop goes |
| shell memory restore (`this.place({source:"anchor", key, top})`) | a session reopening where it was | instant, no stamp | `jumpTo({key, top})` |
| shell `toBottom()` | the pill | commanded converge | `follow()` |
| app `landOnHash` nested row (`scrollTop += top`) | bring the nested record 18px under the top after the jump | instant | `reveal(nested, {top: 18})` |
| app `landOnCurrentMark` (`scrollTop += box.top − view.top − min(120, h/3)`) | a search mark below the fold after a jump | instant | `reveal(mark, {top: min(120, h/3)})`, the page keeps its visibility test |
| app `stepHead` (`lastUserInput = now; scrollIntoView({block:"nearest"})`) | keyboard over heads | instant (nearest), stamped | `reveal(head, {top: 160, smooth: true, intent: true})` with the classic page's on-screen test — parity with the reference, which is smooth here; a scenario pinning the nearest landing is restated with the reason, never weakened |
| app `pageTranscript` (`lastUserInput = now; scrollBy(0.85·clientHeight)`) | PageUp/PageDown | instant, stamped | `pageBy(direction, {intent: true})` |

**Decision one: a move the reader asked for is a transaction, not a correction.** `place()` today
yields a `scroll:own` event that skips classification, `scheduleRemember`, the follow decision and
the deferred `updateWindow` — right for a correction (its transaction already mounted around `P`),
wrong for a jump, a page, a drag tick or a filter landing, which need all four. So each of
`jumpTo`, `scrollTo`, `scrollBy`, `pageBy`, `reveal`, `holdThrough`, `follow` is a transaction
(`transact("jump" | "move" | "reveal" | "hold" | "converge", { position, commanded: true, … })`)
that: stamps intent ONLY when the page says `intent: true` — a commanded transaction never invents
one, because two of them are reached by the rendering audit's synthetic clicks (the fold hold and
the sliver nudge), and v1.254.0 is the record of what an invented stamp on that path does (six
audit cases red on CI); the page passes it exactly where the old code stamped (`lastUserInput =` in
`stepHead` / `pageTranscript`, `markIntent()` in the drag tick, `goToId`, `landOn`) and nowhere
else, save the classic page's `stepHead`, stamped since #s905, once its key stopped counting as a
move of the view by itself; drops the pin first (`positionFor` returns the tail while following, and a jump is the reader
choosing a place — I1); sets `P` to the destination, in the anchor form with the model form as
`fallback` (`{source:"model", index, offset: −top}`, which is what `streamTop()+P()[ti]−top`
computed); mounts around it (`rangeFor(P)`, with the caller's `dirtyFrom`); places through the one
`frame.scrollTo` site; then does the bookkeeping the swallowed scroll event would have done —
`syncPosition`, `scheduleRemember`, and the follow decision the classic page already states
(`following ? atBottom() : atEnd()`): keep the pin within the hold slack when it was held, acquire
it only at the true end otherwise (the owner's #s542 amends the reader's own scroll alone, §1.6: a
scroll up they make keeps the pin only at the true end; a commanded move keeps these rules, and a
fold's hold is no move of the reader's) — computed ONCE at the end, with `followChanged` called only if it
differs from where the transaction started, so a jump to the end does not flip the pill twice. The
one exception is a move the page passes `pin: "acquire"`, which only a turn step does (#s487, the
owner's #s502): it is decided by the acquire rule whether or not the pin was held, so a step that
lands within the hold slack of the end leaves following (see §1.6).

**Which turn a turn step counts from** (#s487, the owner's #s503) is the page's, not the engine's,
and both pages now use one rule: `[` goes to the turn before the one the turn bar names and `]` to
the one after. The classic page used to go by position (the last turn whose header is above its
landing line), and at the end of a session the turn before the last can be on screen below that
line, so its first `[` skipped a turn. Near the end, the bar's own rule (#89, #199: at the bottom
the LAST turn is current) would make a step that the end clamps count from the last turn again, so
each page keeps a memory of the turn its last step landed (`stepLanded`: the classic page's
`landedTurn()`, the app shell's `landedTurnIndex()`) and names it while that turn's header is still
where the step put it. The reader's input on the transcript ends it: a wheel or touch there or a
scroll key, on both pages; the app shell also listens for a pointer down on its scroller, while on
the classic page, whose scroller is the window, a scrollbar drag ends it through the position test
(the header no longer where the step put it). So do the jump to the latest, the next step, another
session and every commanded move to anything but a turn (a task, an agent, an artifact, a search or
filter landing, a deep link, a restore), since one that moves nothing leaves the header where it
was and would keep naming a turn the reader moved away from; a head step, which moves among the
rows inside the turns, ends it only where it moves the view. A commanded move to a
turn's own record (a click on a turn in the turn list or on the bar) SETS the memory to that turn
instead: the reader chose it, and where the end holds the view the click moves nothing, so the end
rule would otherwise name the last turn and the next `[` would land where the reader already is.
Input on a panel that scrolls itself (the classic sidebar, task panel and top bar menus, the app
shell's lists) does not end it.

`follow()` is the one that SETS the pin: `P := tail`, the commanded converge, `followChanged`,
remember. The classic page's `toBottom(commanded)` and the shell's `toBottom()` become it.

**A placement's remainder is not the reader's** (#s291). The offset is kept in whole pixels and a
write rounds to the nearest, so `place` writes no correction of half a pixel or less
(`PLACE_EPSILON`) and leaves up to that much behind. `syncPosition` re-reads `P` on whatever anchor
the reader now sees first, and adds back the remainder of the anchor the transaction placed (when
the reader did not drift and it is within a pixel, which a clamp is not), so `P` is where the
placement asked. Read as it stood, each remainder became the next `P`: a reader under a run of fills,
each moving the estimates above them by under a pixel, walked 1.3px over ten with a pixel's
threshold.

**The commanded position outlives its transaction.** `syncPosition` re-reads `P` from the DOM at
the end of every transaction; after a jump that would make `P` the first visible row, which sits
ABOVE a target landed at 120px, and every later measure would hold that row while the target
drifted — the reason both pages ran a re-land loop (and the classic page a 2s `holdLanding` timer).
Instead a position `jumpTo` or `reveal` set carries `commanded: true`, and `syncPosition` keeps it
while its anchor still resolves AT ITS INDEX (never through `fallback`: a held model form across
measures is #191 again), only refreshing `at`. Every later transaction — a measure, a growth, an
estimate application — places the TARGET where the reader put it. The hold is released on the
READER'S OWN SIGNAL, not on the offset: `onScroll`'s non-own path and `markIntent` clear
`commanded`, after which `syncPosition` re-reads as usual. The transaction's own read of `P`
(`positionFor`) keeps it too through a move of a pixel or less, the scroll handler's own echo, with
no drift: iOS settled a search step's write at the session's end a pixel up by itself, the next
transaction read `P` again from the offset onto the item above the hit, and that item's rewrite
carried the hit off the screen (#s767). A larger move no event has told of yet is read as before.
Not on the offset, because a spontaneous
transaction between the reader's wheel and the deferred `update` places with the drift (a no-op)
and would refresh `at` to the new offset — the `update` would then find `at === scrollTop`, keep
the held `top`, and the next growth above would put the target back where it landed, undoing the
reader's 300px. Offset moves (`scrollTo`, `scrollBy`, `pageBy`) never hold: their destination is a
model position, and the sums shift under one. The loops' semantics without the loops or the timer;
the scenario is a jump, a wheel, two growths above, and the reader keeps the wheel, on both
surfaces.

**Decision two: the engine owns smooth motion.** Two classic sites are smooth (`goTo` for short
moves, `stepHead`), and the shell's `stepHead` becomes smooth for parity with the reference. A
smooth write fires many scroll events, and `wrote` recognises one value; so for a smooth placement
`wrote` is a range `{from, to}` and an event inside it is the engine's own (`scroll:own`); at
`|scrollTop − to| ≤ 1` it collapses to the number and the arrival does what an instant placement's
transaction did — a window check (`viewportMounted() || updateWindow()`) and `scheduleRemember`.
`markIntent` clears it (stage 3), which is the right meaning: a wheel mid-flight is the reader
interrupting the animation, the engine ends it where it is (`stopFlight`, #s1411: this said the
browser cancels it on that input, and Chrome goes on with it over a real wheel; stopped short of the
end it was going to, it drops the following it took as it was asked for, and the last wheels of a flick
made before it leave it alone; a finger that drags ends it too, except in WebKit, #s1415), and the events after it are theirs; so does an own-range event moving AWAY from `to` (a cancelled animation must
not leave drift suspended and re-reads off until the next input). While a range is in flight the transaction rules bend two ways: the drift is
0 (the offset is moving because of the engine, not the reader) and the re-read before an engine-made
transaction is suspended (`P` is the destination, and it is kept); a placement that runs then is
issued smooth again toward the recomputed destination, so growth above a target mid-flight
re-targets the animation rather than cancelling it with an instant write. `want` is clamped to
`[0, frame.maxTop()]` before every write, smooth or instant, so `to` is reachable and the range
always collapses (#s767: iOS took an instant write past the end as a rubber band, and its scroll
events, inside the tap's input window, let go of a search step's hold). The clamp comes before the
comparison, so a hold the end keeps short of its line writes nothing until the page grows, and I7
still asks only of a write that was all of `want`. At an end the write was clamped to, a pixel
either way is the browser's own rounding of where that end is (iOS kept 178288 of a write of
178289), so nothing is written there. `maxTop` is `scrollHeight − clientHeight` on an
element, but the document on iOS scrolls by `innerHeight`, measured on iOS 27: zoomed out below 1
723px against the box's 714 (a write at the box's end went 9px past it), zoomed in 237 against
292, with the keyboard up sideways 223, and with Safari's bars collapsed 754 against 714 upright
and 402 against 292 sideways (#s987). A desktop's `innerHeight` holds a horizontal scrollbar the box
does not, so the box's height bounds it, or the visual viewport's where that is taller by more than
a pixel: zoomed out below 1, or where no scrollbar takes room (the window no wider than the box), the
browser's bars collapsed. Where one does take room the box decides at scale 1: Chrome's visual
viewport holds no scrollbar (one on the document: box 742, visual viewport 742, `innerHeight` 757),
and one that did would end the document a scrollbar short.
`clientHeight` stays the box's. The gaps, the tail's offset and the follow verdicts read `endTop()`:
the box's end, or the frame's where iOS ends the document first or the frame is zoomed in (#s987: with
the bars collapsed the box's end lay 40px past any scroll, the page read a gap of 40 at the true end,
stopped following and offered the jump to the end again). Where the frame's end lies past the box's,
zoomed in (the frame's `zoomedIn`, the visual viewport's scale over 1) the frame's end decides too
(#s995: at 3.714 the box's end left a follower 511px short of the document's end, and each turn moved
the view by that much); with the keyboard up the box's still decides, as it did, since `innerHeight`
there follows the finger through a drag. `frame.scrollTo(y, smooth)` is the one seam: `el.scrollTo({top, behavior: "smooth"})`
or the assignment; the frames' `scrollBy` goes, so the frame has one write and the "one
`frame.scrollTo(` site" pin means what it says. The inventory also covers the write forms a grep for
`scrollTo`/`scrollBy`/`scrollTop =` misses: `.scroll(`, `location.hash =` (the browser scrolls the
document to the fragment) and `.focus()` without `preventScroll` on an element inside the
transcript (focus scrolls).

**`reveal(element, {top, smooth})`** anchors on the element's item — `anchorOn(el)`: the
`[data-unit-key]` ancestor, its index, `block` = the `[data-block-index]` row containing the
element where there is one — and is otherwise `jumpTo`. Two details of the anchor form: `offsetOf`
reads `sat = blockTop` when `block` resolves and `top` otherwise, so a landing given with `block`
goes in `blockTop` (else the shell lands the unit's top, not the record row); and `offsetOf` places
the ROW, not the element, so for an element deep inside its row the landing is translated —
`blockTop = top − (element.top − row.top)` — or a search mark would leave the record's top at 120
and itself below the fold. The page keeps its own "already comfortably on screen" tests; the engine
writes or does not.

**`holdThrough(mutate)`** is the classic fold toggle's rule stated once: `P` where the reader is,
the page's mutation, a measure, the placement. The first draft anchored on the clicked HEAD, which
is the same thing whenever the head is on screen (its row is the reader's row or below it) and
wrong when it is above the viewport: a head's top does not move when its body grows below it, so
the page's `scrollBy(y1 − y0)` wrote zero there and the engine's measure held the reader's own row
— holding the head instead moved a reader parked under a nested record by its whole growth (299px,
the #176 case, caught by the suite).

**What does not change.** The engine's corrections (`place` from a measure, a growth, an estimate,
a reconcile) stay instant and stay `scroll:own`. `readerReshaped()` stays (a click is not a scroll,
#190). The excluded pane and sidebar scrolls stay page-side. The shell's `following` setter still
zeroes `newRecords`.

**Held by.** The contract: no page writes the transcript scroller (`window.scrollTo|scrollBy` absent
from `export.js`; `viewport.scroller.scroll*`, `this.scroller.scrollTop ±=` and `scrollIntoView(`
absent from `app.js` / `viewport.js`; the excluded pane writes named in the pin), still exactly one
`frame.scrollTo(` in the engine, the range form of `wrote` and its arrival, the commanded
transactions' bookkeeping, `holdLanding` and both re-land loops gone. Scenarios on both surfaces: a
smooth head-step interrupted by a wheel mid-flight, where the reader wins (the final offset is the
wheel's, the target is not re-landed); the deep-jump, landing-through-growth and page-step cases
already there. The probes: the classic must still land on 766 and the walk series must still
match; unfold and runaway as today; fling 0.

**As landed (2026-09-12).** The inventory above is the diff: every row's "becomes" column is the
code, and the three exclusions are pinned. Two behaviours the design implied without stating:

- **The sliver nudge holds.** `reveal(head, {top: 104})` is a commanded position, so a head clicked
  on its sliver stays at 104px through what settles under it until the reader moves — the old
  `scrollBy` wrote once and left it. And `readerReshaped()` releases a held landing before it
  re-reads `P`: a synthetic click fires no `pointerdown`, so without it the rendering audit's fold
  toggles would keep a stale jump target and every later measure would place that instead of the
  head just toggled.
- **`follow()` sets the pin on an empty page.** A live classic page opens before its first records
  arrive and pins itself then; a `follow` that bailed on `count === 0` left every fresh classic
  open unpinned (fourteen suite cases timed out waiting for the tail).
- **A placement mid-flight compares against the destination.** While a smooth write travels every
  offset differs from where it is going, and comparing against the offset re-issued the animation
  on each observer notification of the records the jump had just mounted; `place` reads
  `wrote.to` in flight and re-issues only when the recomputed destination differs. And a command
  issued from inside a transaction (a page callback) is queued, so its follow decision and memory
  run from the transaction's `after` hook, once it has actually run.

Measured on the owner's session against stage 3, one Chrome at a time: the walk turn series
identical on both pages with no backward jump and every wheel 400 ±1px (the classic run's first
pass, taken beside a second Chrome, went silent after step 21 — no scroll events reached the page
at all — and read clean alone: a tab casualty, not the engine); the unfold ≤1px over-movement, 0
unmounted, 0 wrong-way on all four variants; the runaway static variants 0 hands-off changes and 0
extra wheels, the live variants at the tail with following restored. The two new cases on both
surfaces: a held landing yields to the reader's wheel (a jump, a wheel with a growth above in the
same task, a second growth: the record under the reader moves by the wheel and by nothing else,
±2px for integer offsets against fractional rects); a smooth step yields to the reader's wheel (from
the tail, `j`, an instant scroll mid-flight twice a frame apart — a synthetic wheel never reaches
the compositor, which applies one more frame of its animation after the first, measured 56px —
and the record under the reader stays where they put it, the head is not re-landed, a growth above
holds it). Both cases say what the reader can see and never assert on `scrollTop`: an estimate
applied above the reader moves the offset while the content stays, which is what the first drafts
measured (18,833 → 19,565 for a 300px wheel and a 250px growth). (Since #s1411 the second case sends
a real wheel, over CDP, and compares where the record at the top of the view stood as it was heard with
where it stands at rest: Chrome runs the animation on over a real wheel, which the made-up one had hidden.)

The full suite on the final build: 235 cases in twelve chunks, at most two Chromes at a time, all
green (one connection-refused start and one 2.7px hold both clean on a rerun alone), after two
fixes the suite itself found: `follow()` had to set the pin on an empty page (fourteen classic cases
timed out at the tail), and the fold hold had to be on the reader, not the head (the #176 nested
case moved 299px). The node contract's stage-4 block pins the calls, the one write site, the range
form of `wrote`, the held landing and its release, the intent rule and the follow decision.

### 4.11 Stage 5: one records-change transaction, and no page names a window (design, 2026-09-13)

Stage 4 left every *scroll* write in the engine. What a page still does by itself is choose a
**window**: after its records change, each page reads the reader's position its own way, picks a
range from the sums its own way, and hands the range to the engine's `reconcile`. Two
implementations of the same step, and a third for the search walk. Stage 5 is a move: the same
outcomes, one transaction, and the page-facing range calls gone from the contract.

**Inventory.** Every way a page changes what is on the page today, and what each becomes.

| today | who calls it | what it does | becomes |
|---|---|---|---|
| `applyWindow(dirty)` (classic, from `postRender`) | the two transports, after a batch of `pushRecord`/`resetFrom` already applied OUTSIDE the engine | anchor := `captureDomAnchor()` unless following; window around the anchor's identity, else around the offset; `reconcile(lo, hi, dirty, false, anchor)`. No placement while following — the run observer's `grown` converges a delivery later — and none for a reader with no mounted item on screen | `recordsChanged(mutate)` — `mutate` IS the batch (the transport's apply loop and `postRender`'s refreshes), and returns the first rewritten index |
| `setUnits(units, changedUnit)` (shell) | the store's update | forget vanished keys; swap `units`; empty → `clearWindow()`; a remembered position → `jumpTo` (stage 4); following → `reconcile(around last, changedUnit, null)` **then** `convergeBottom()` — two transactions per delta; else `reconcile(around anchor, changedUnit, anchor)` | `recordsChanged(mutate)` with the swap and the forgetting as `mutate`; the memory restore stays the shell's, and stays the command it already is |
| `render()` (both — a fold, the raw view, a filter-opened fold) | `refreshWindow` / the `rerender` action | `transact("render", { range: the current window (the tail's while following), refresh: true })` | `rerender()` — the same transaction with `dirtyFrom: 0`. `refresh` and `dirtyFrom: 0` were one thing (`reusable` needs `index < dirtyFrom && !refresh`); the flag goes |
| `render(forceIndex)` | nobody since stage 4 | | removed |
| `replaceMounted(index)` (classic) | nobody since stage 4 (`goToId` jumps with `dirtyFrom`) | | removed |
| `setWindow(lo, hi)` → `reconcile(lo, hi, ∞, false, null)` (classic `matRecord`, the search-hit walk) | hit navigation, to read a record's marks before landing on one | a window the PAGE computed from the sums, mounted with no placement, then `goTo(mark)` | `jumpTo({ index, top: GOTO_Y })` — the record is the landing, mounted around and placed; `reveal(mark)` then refines within it. The end state is the mark at `GOTO_Y`, as now; the intermediate landing is inside the same task and never paints |
| `reconcile(lo, hi, dirtyFrom, refresh, anchor)` | the four above | | engine-internal, and only `recordsChanged` reaches it |
| `clearWindow()` | the shell, on an empty list | | inside `recordsChanged` (count 0 → cleared, `P := null`). The classic page never cleared on a reset to zero — `applyWindow` returned early on an empty count and the stale elements stayed until the next apply — and now does |
| `updateWindow(forceIndex)` | `forceIndex` by nobody since stage 4 | | parameter removed |
| `toBottom()` → `convergeBottom()` (classic, from `settleAfterApply` while following) | every apply, after `postRender` | the converge after the mount — the classic page's copy of the shell's `convergeBottom()` after `reconcile`: a second transaction per delta whose placement the first could have made | folded into `recordsChanged` (the tail is placed in the mount's own transaction); the function goes |

**The transaction.**

```
recordsChanged(mutate)                      // mutate: the page's model change; returns changedFrom
  transact("records", {
    mutate,                                  // runs AFTER P0 is read (I1) — the sums move inside
    dirtyFrom: changedFrom => changedFrom,   // a function of what `mutate` returned
    range: p0 => this.rangeFor(p0),          // the window P0 asks for (I11); count 0 → clearWindow
  })
```

- **Following:** `P0 = tail`, the end's window (`rangeAtEnd`: the last screenful and `overscan`
  above it — the landing shape around the last record is a screenful short, see the as-landed
  notes), and `placeAfter`'s own rule —
  placed now unless the reader owns the position, then deferred to rest (#165). That is exactly
  `convergeBottom`'s transaction, so the shell's two transactions per delta become one, and the
  classic page's `settleAfterApply` no longer converges a second time after the mount (its
  `toBottom()`, the same second transaction under another name).
- **Not following:** `P0` is the stored `P` when the offset has not moved since it was read — the
  common case, every transaction ends by re-reading it — else the DOM anchor or the model form,
  read NOW, before `mutate`. Where that differs from today: the classic page held nothing for a
  reader with no mounted item on screen, and the shell fell from a DOM anchor to the offset. Both
  now hold the model form, read from the sums before they moved and placed from the sums after —
  a no-op when nothing above the reader changed, a hold when it did.
- **The mutation is inside, on both pages.** The shell's is the units swap plus its estimator
  bookkeeping (`forget(key)` for each measured key absent from the new list — the heights are the
  page's, so the page says which are gone). The classic page's is the batch its transports run
  today before `postRender` — `consume`'s loop of `pushRecord`/`resetFrom`, the pull client's
  apply — followed by `postRender`'s own refreshes (the message row, the menus, the filter's hit
  map, which `skipAt` reads and so must precede the mount), returning the dirty index. Each
  transport becomes `vw.recordsChanged(function () { …apply…; return postRender(); })`.
  `resetFrom`'s `forgetFrom(from)` stays where it is (ids are read before the truncation); the
  per-push `rebuildPrefix()` marks stay (O(1)) — their comment's "an observer delivery can
  reconcile in between" cannot happen inside a synchronous transaction, and is corrected.
- **Never nested.** A records change inside a transaction — a transport running from an engine
  callback — is a page error, not a case: `transact` would queue the mutation and the page would
  read a model that has not changed yet. Neither page does it (both transports run from fetch and
  poll callbacks); stage 6's check mode traces it as a `violation`.
- **`rerender()`**: `render()` as it is, minus `refresh` and `forceIndex`. The cause stays `render`.

**Reviewed before the code (advisor, 2026-09-13), four places where "same outcome" had to be
checked rather than claimed:**

1. *Nothing inside the batch transacts.* Every `vw.` call on the classic page mapped to its
   enclosing function: the apply loops and `postRender`'s callees reach only `rebuildPrefix`,
   `forgetFrom`, `indexAt` (reads and marks). `clearNew` → `follow()`, `applyPendingRestore` →
   `scrollTo`/`follow` and the old `toBottom` all run from `settleAfterApply`, AFTER the
   transaction, and stay there. So no transaction is queued behind the records one.
2. *The shell's restore is explicit.* With a pending key present, the units swap (and the
   forgetting) runs BEFORE `jumpTo` and no `recordsChanged` mount precedes it: `jumpTo`
   validates `index < count` through the shell's own getter, and a mount around `P0` first would
   teach the estimator a window's worth of heights the restore cases never learned. The
   thirteenth try keeps its order too: today `following` is read into a local BEFORE
   `pendingTries` gives the tail up, so that delta still takes the anchor path and the first tail
   placement is one delta later; `recordsChanged` reads `this.following` at transact time, so
   the flip to following happens after the call on that try.
3. *The search walk's landing does not decide.* `matRecord` today mounts without touching the
   follow state; the reveal that follows decides once. A materializing `jumpTo` whose `after`
   hook decided would hand the reveal a changed `wasFollowing` (hysteresis: a jump past `hold`
   unfollows, the reveal inside `hold` but past `acquire` then stays unfollowed, and
   `followChanged` fires twice). So `command` takes `decide: false` — the `after` hook restores
   `following = wasFollowing` and does not call `followChanged` — and `matRecord` passes it;
   `goToId`'s jump-then-reveal keeps deciding, as stage 4 landed it.
4. *The fallback's read moves earlier on the classic page.* `captureDomAnchor`'s model fallback is
   read before the mutation now (I12) where the classic page read it after; the one case where
   the fallback is what places the reader is the queued-prompt pickup (#165), so
   `scenario_queued_prompt_shows_its_text` and
   `scenario_reading_inside_a_long_open_turn_holds_through_rewrites` on the classic page join the
   named acceptance below.

**What it enforces.** I11 by construction: after stage 5 every window is `rangeFor(P0)` (records,
update, remeasure — `rangeAround` for an anchor or model `P0`, `rangeAtEnd` for the tail), the
current window (rerender), or a command's landing (`rangeAround(index)` inside `command`) — and
the contract greps every page source for `reconcile(`, `rangeAround(`, `rangeForScroll(`,
`mountRange(` and `clearWindow(` and finds none. I1 for records changes: the
model moves inside the transaction on both pages, so `P0` is always read from the sums the reader
was last placed by.

**Removed from the contract** (page-facing): `reconcile`, `clearWindow`, `applyWindow`,
`replaceMounted`, `setWindow`, `render(forceIndex)`, `updateWindow(forceIndex)`, the `refresh`
option. **The trace:** cause `reconcile` becomes `records`; `reconciled` loses `refresh`; the
`converge` entries the shell logged on every delta while following disappear into the `records`
entry (the classic page's per-delta `grown` likewise). CLAUDE.md's trace paragraph and the
contract's cause list follow.

**Acceptance.** A move: the walk series on both pages, the unfold probe and the runaway probe
identical to stage 4's; the growth scenarios on both surfaces (#179 `…the_reader_in_the_same_turn_holds`,
#194 `…stops_growing_once_it_knows_what_a_record_costs`, `…inside_an_open_turn_holds_to_the_pixel`)
and the #165 rewrite cases above on the classic page; the full suite; the byte gate re-baselined
line by line; the contract by exit code; CI green.

**Not in stage 5, and why.** (1) The classic page drops a rewritten record to the estimate until
the same task's measure (its heights are by index and `resetFrom` truncates them); the shell keeps
the last height as the provisional value (#194). The clamp #194 fixed on the shell is possible in
principle on the classic page during a live rewrite under a gesture; unifying the semantics is a
behaviour change, so it is measured first with the runaway probe against the classic live page
and queued on its own. (2) `indexOfIdentity` stays an O(n) scan (one per transaction; sub-
millisecond at 14,242 records) — a key → index map is an optimization, not a move.

**As landed (2026-09-13).** Six files; the engine, the two pages, the app shell, the contract and
CLAUDE.md's cause list. What the probes said, against stage 4:

- *The walk.* The app shell's thirty-step series is identical to stage 4's. The classic page's is
  identical to stage 4's clean run through step 30 (772 from step 22) in the run whose frames were
  counted; three other runs stalled at step 21 with the BROWSER no longer dispatching scroll events
  while the offset kept moving — the harness's own counter on `window` froze at the same number as
  the engine's trace — which the spy (a `requestAnimationFrame`) and the engine (a scroll listener)
  can only be silent about. Present at stage 4 in one of two runs; filed as #204 with the counters.
- *The unfold.* Worst hold 1px on all four cases, nothing unmounted, no wrong-way turn — as stage 4.
- *The runaway.* The static cases: zero changes hands-off, following kept. The live cases end the
  "down" phase following in this run and not following in stage 4's; the trace shows the same rule
  each time — a `scroll` verdict `follow` at gap 0, the reader's own wheel reaching the end while
  the tail moved — and the state has alternated run to run since stage 2 (#194's final run:
  following; stages 3 and 4: not). Following, the hands-off phase then follows the growing tail.
- *Two corrections found at implementation.* (1) `positionFor` asks `following` BEFORE the count:
  a records change that fills an empty page while following — the shell's first batch — starts
  from the tail, as `setUnits` mounted the tail window; the count in that guard is the one before
  the mutation. The classic page is unaffected (its `following` starts false, its first apply's
  window is the top one, then the restore lands). (2) The shell's `showEmpty` called the engine's
  `clearWindow`, which the move removed; the contract's page-names-no-window pin caught it in the
  first draft, and it is a records change to an empty model now. And the review's thirteenth-try
  note (item 2 above) was read against the code: the shell's `following` getter reads
  `state.following`, so today's reconcile already saw the flip inside its transaction (`P0` the
  tail, after a window chosen around the anchor and a re-mount); the flip stays before the call,
  and the window is the tail's directly.
- *The contract.* A stage-5 block: no page source names `reconcile(`, `rangeAround(`,
  `rangeForScroll(`, `mountRange(`, `clearWindow(`, `applyWindow`, `replaceMounted` or `setWindow`;
  the records transaction's shape; `dirtyFrom` as a function of the mutation; the tail before the
  count; `refresh` and `forceIndex` gone; both classic transports inside the transaction and the
  epilogue's converge gone; the undecided landing; the shell's swap and its restore order. Five
  older pins moved with the text they named (the shell's reconcile, the update transaction, the
  cause list, the dragging line, the forget loop) and one went with the helper it pinned (`idxAt`).
- *The gate.* Every HTML output changed by the inlined engine and page script (+87/−110 lines in
  each of seven files); each added line was found in the new sources and each removed line in the
  old, then re-baselined.
- *The suite.* The first full run read 233/235; both failures were stage 5's, both were read from
  the trace, and both were the code's. (1) The search walk's materializing jump moved a match the
  reader could already see: `matRecord` now returns a mounted record where it is and jumps only for
  one that is not. For one it jumped, the step FORCES the reveal (`goTo(m, true, !!had)`): a record
  placed with its top on the landing line puts its mark a little below it, where the "already on
  screen" test would have left it, and the materialize-then-reveal flow this replaced never faced
  that question (its mark was off screen until the reveal moved it). The mark ends on the landing
  line, as it did. (2) `live_viewport_follows_pinned_and_holds_unpinned` — the owner's pin of
  `scrollY` across live applies — moved 23px: the new record measured 32px against a 173px estimate,
  the mean moved, the reader was at rest, so the estimate was applied inside the mount, the top pad
  shrank by 23px and the placement held the anchor row to the pixel by moving the offset — I7 doing
  its job on records above the reader that had never been measured. It had passed at stage 4 because
  the classic page mounted TWO windows per apply while following — the offset-based one from
  `applyWindow`, then `convergeBottom`'s around the last record — and the first measured the
  screenful above the tail that the second left estimated. The first reading was "one window per
  apply is the rule, so the case pins the wrong number", and the case was re-pinned on the record
  under the reader; review sent it back to the window itself. The window `rangeFor(tail)` chose was
  `rangeAround(count − 1)` — a LANDING's shape, the target at the top of the viewport and a
  screenful of budget below it — which at the last record spends nothing below and comes out a
  screenful short of the slack every other position gets; the tail's reader looks UP from the end.
  The tail's window is now `rangeAtEnd()`: `rangeForScroll` at the largest offset, the last
  screenful plus `overscan` above it (I11 for the tail; `convergeBottom`, `follow()` and
  `rerender()` take it too, and the contract holds that no engine path mounts the tail through
  `rangeAround`). With it the owner's case passes as written, twice, and stays as written. #140 step
  4 had tried a tail window of its own and withdrawn it on one app-shell case
  (`one-engine-two-pages.md`, "three wider fixes"); that engine re-read `P` after the mutation and
  mounted twice per delta, and the full run below is what says whether that case moves on this one.
  The second full run, on this tree, read 234/235: the one failure was the rendering audit's
  app-shell width-and-theme case, where the tail window's one more record put a formerly-first
  turn's re-padding in front of the audit — #201, a unit's height depending on the window's edge,
  fixed in the commit that follows this one (on both pages; its run reads 237 names on this tree:
  236 green, the one red the fresh-ground case's own vacuity guard (below), green on both surfaces
  alone after).

### 4.12 Stage 6: the invariant check mode (design, 2026-09-13)

Stages 1–5 moved the invariants to construction where the code could carry them. What remains is
the class of rule the code can *state* but not *prevent* — the reader ends up where `P` says, the
record under `P` is mounted, the viewport shows only mounted records, a share is one per record —
because each depends on what the browser did with a write. Stage 6 makes the engine CHECK them,
after every transaction, and say so when one fails. Not a test mode: the checks are cheap enough to
run always, so a bug report from a real session carries its violations (the diagnostics of #197
build on this), and the suite and the probes assert none.

**The checks.** Each runs at the end of `transact` (after `syncPosition`, before the trace entry)
unless placed elsewhere; each is O(1) or O(window); the one layout read is a rect the transaction
has already laid out.

| rule | checked as | when | cost |
|---|---|---|---|
| I7 / I9, *the reader is where `P` says* | for an anchor `P0` the transaction placed (`placed`): the rect top of what the placement held (`held`: its row's for a block anchor whose row is laid out, else the item's; #s977, a row a closed fold hides has a rect of zeros) minus the viewport top equals where it was held (`blockTop`, `P0.top`, or the page's `headLine` for an item folded under the reader) minus the drift, within 1px — unless the browser clamped the write (`place` records `want` and what it read back; a clamp is traced, not a violation) | a placed anchor | one rect |
| I11, *the record under `P` is mounted* | `P.index ∈ [lo, hi)` for an anchor or model `P`; `count − 1 < hi` for the tail — with a count | every transaction | O(1) |
| I10, *a landing shows content* | after a transaction whose placement landed (`placed` or `tail`), `viewportMounted()` — the offset's first and last records lie inside the window (a tail placement covers by construction since `rangeAtEnd`: the window IS the end offset's) | placed or tail | O(1) reads of the sums |
| I3, *the sums are the heights* | `prefix[hi] − prefix[lo]` equals the sum of `heightOf` over the mounted window; `prefix.length === count + 1`; both pads finite and non-negative | after a mount | O(window) |
| I5, *one share per record* | per kind, the guess's sample count equals the number of shares of that kind (kept as a counter beside the map) | after learn / forget | O(1) |
| I4, *estimates move only inside a transaction* | `applyEstimates` asserts `transacting` | in `applyLate` | O(1) |
| I13, *follow changes only by the reader* | `following` at the end of a transaction equals `following` at its start (a command decides AFTER its transaction; a page callback that flipped it inside is the violation) | every transaction | O(1) |
| I14, *nothing is written under a drag* | `place` while `dragging` | in `place` | O(1) |
| I1, *`P` is synced* | after `syncPosition`, a stored `P` carries `at === scrollTop` (or the destination of a smooth write in flight) | every transaction | O(1) |
| shape | `0 ≤ lo ≤ hi ≤ count`; the mounted children's `unitIndex` values are exactly `[lo, hi)` minus the skips, in order | after a mount | O(window) |

**Reporting.** A failed check is one `violation` trace entry — `rule`, what was expected and what
was read, and the transaction's cause — pushed to `window.__viewportViolations` (a ring of 50,
always, trace on or off) and written once per rule per page to the console as a warning. Nothing
throws and nothing is corrected: the engine's job on a violation is to make it visible, not to hide
it under a second write. The check body runs inside its own `try`: a fault in a check (a rect on
an element a page removed, a shape the check did not expect) is reported as a violation of rule
`check` and never leaves the transaction — the apply that ran it is not the thing to break.

**What holds it.** `scenario_the_engine_holds_its_invariants`, on both surfaces: a workout — a
jump into the middle, six wheels down and six up, a fold opened and closed, a page down and up,
growth above the reader and at the tail, a jump to the end, three wheels up — with the trace on,
asserting an empty `__viewportViolations` and printing it otherwise. The three real-session probes
print the count in their diagnostics line (the walk, the unfold, the runaway on the owner's
sessions with zero violations is the acceptance a synthetic case cannot give). The node contract
pins the checks' presence and their placement.

**Acceptance.** The new scenario green on both surfaces; zero violations in the probes; the full
suite; the byte gate re-baselined; the contract; CI. A violation the suite surfaces is a finding,
not a reason to weaken the check: it is fixed at its cause or filed with the entry as evidence.

**As landed (2026-09-13).** As designed, with these corrections. The check body runs as `checks()`
inside `check()`'s own `try`, so a fault in a check is a violation of rule `check` and never an
exception into the apply that ran the transaction. The workout pages by wheel, not by a synthetic
Space: the classic page pages natively on Space, which a dispatched key event does not trigger, so
the wheel is the one gesture that pages both surfaces. Its fold is opened and closed where the
wheels leave the reader, not at the tail: the generic fixture ends on prose and mounts no fold
header there on the classic page (and the helper answers −2, not −1, for a header outside a
`[data-turn]`, which the classic page's folds are). Two contract pins moved with the text they
named: the write-back pin lets the I14 check stand between the guard and the offset, and the I5 pin
follows `countShare`. Both surfaces ran the workout with an empty ring. The three real-session
probes with the ring printed: the walk on both surfaces (the series as at stage 5, no backward
jump), the unfold's four cases (worst hold 1px live, 0px static, 12 wheel phases each) and the
runaway's four (rules unchanged; the shell's live case ended its down phase following this run, the
classic page's unpinned — the state that has alternated run to run since stage 2) — ten runs, every
ring empty. Full browser suite 239/239 on the final tree (the 237 names of 04a2af9 plus this
scenario's pair), two Chromes at a time.

### 4.7 Out of scope

- Sparse vs dense mount under a filter (settled per page: `skipAt`/`renderAll`).
- The height measure (settled by #140 step 4: the classic page's CSS makes the two bases agree).
- The spy, the pane, the search reveal, the fold vocabulary — page-level, held by their own cases.
- A synthetic scrollbar. The browser owns `scrollTop`; the framework keeps the native scroller
  and writes it from `P` after every change, which is the whole of the trade discussed in
  `design/virtual-window.md` ("what it costs, honestly").

---

## 5. Held by what

- **The node contract** pins the shapes: one `frame.scrollTo` call site; the spontaneous
  transaction taking `P` as stored and the mount transaction re-reading it when the offset moved;
  the drift computed at the transaction's start; the pads written after a mutation before the mount;
  no `owed`, no settle, no lo-hold; the reconcile order; the trace vocabulary; since stage 6, the
  checks' presence and placement (every rule named, the follow snapshot, the write's `want`/`got`,
  the bounded ring, the trace entry, the O(1) share count); since stage 5, that
  no page source names a range or a mount (`reconcile(`, `rangeAround(`, `rangeForScroll(`,
  `mountRange(`, `clearWindow(`) and that both classic transports run their batch inside the
  records transaction (§4.11).
- **The scenarios on both surfaces** hold I9–I14 as behaviour: the pixel-hold cases, the growth
  cases, the walk, the growing tail, the deep jump, the held thumb, the end rule.
- **The real-session probes** (#194's `tmp_walk`, `tmp_runaway`, `tmp_unfold`, kept for #197)
  are the acceptance: before/after numbers on the owner's sessions, both pages. What the engine
  records for a report from a session nobody probed — an hour of actions, states and deltas,
  exportable without content and replayable in the harness — is `design/viewport-history.md`
  (#197), a different instrument from the checks in §4.12.

The decision rule throughout: an invariant held by construction beats one held by a timer; the
one timer that stays (§4.2) decides only when a model-only change runs, and nothing about where
the reader is.
