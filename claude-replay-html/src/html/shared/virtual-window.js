// The virtual window's ARITHMETIC, for both pages (#107 step 1, design/virtual-window.md).
// Two pages render transcripts of thousands of records by keeping only what is near the
// viewport in the DOM, the rest as two pads; each learned the same sums, the same binary
// search, the same window range and the same anchor correction in its own words, and the
// differences between those words are what #98 was. The rules live here now.
//
// Everything in this file is NUMBERS IN, NUMBERS OUT. No element, no layout read, no timer:
// the pages measure, the pages scroll, the pages mount. That is deliberate — a shared module
// that touched the DOM could not be run by the node contract, and this repo has been bitten
// three times by a shell that only a real browser could prove broken.
//
// Where the two pages genuinely differ, the difference is a PARAMETER, not a fork: the classic
// page wants an unclamped index (it addresses a record past the end while a filter is on), the
// app shell a clamped one; the classic page's first-visible test uses no epsilon and the app
// shell's a pixel; their following slacks differ. Each is named at the call site.
//
// Shared-module conventions (html_export/shared.rs): no imports, one trailing `export` line.

/** Prefix sums of `count` heights: `sums[i]` is the offset of item i, `sums[count]` the total.
 *  `heightAt(i)` is the page's — a measured height, or its own estimate for an unmeasured item
 *  (the classic page estimates UNDER at 30px so learning heights only grows the page below the
 *  reader; the app shell's 132px is the known-wrong side, and its own to fix). */
function prefixSums(count, heightAt) {
  const sums = [0];
  for (let i = 0; i < count; i++) sums.push(sums[i] + heightAt(i));
  return sums;
}

/** The item whose span contains offset `y`. `clamp` keeps the answer inside `[0, count-1]` (the
 *  app shell, which always addresses a mounted unit); without it the answer may be `count`,
 *  which is what the classic page wants when the offset is past the last record. */
function indexAt(sums, count, y, clamp) {
  if (!count) return 0;
  let lo = 0, hi = count;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (sums[mid + 1] > y) hi = mid;
    else lo = mid + 1;
  }
  return clamp ? Math.min(lo, count - 1) : lo;
}

/** The window the current scroll offset wants, with `overscan` of slack on each side. */
function rangeForScroll(sums, count, scrollTop, clientHeight, overscan) {
  const top = Math.max(0, scrollTop - overscan);
  const bottom = scrollTop + clientHeight + overscan;
  return { lo: indexAt(sums, count, top, true), hi: Math.min(count, indexAt(sums, count, bottom, true) + 1) };
}

/** The window around one item: `overscan` of content above it, a viewport plus `overscan` below
 *  — the shape a jump wants, where the target sits at the top and the reader looks down.
 *
 *  At the LAST item there is nothing below to spend the downward budget on, so the window is
 *  `overscan` alone above it. Handing the unspent budget to the upward walk was tried for #140
 *  step 4 and REVERTED: it widens every anchored update near the end, which on a page opened at
 *  its end is most of them, and three app-shell cases that had every right to stay put moved.
 *  Left here so it is not tried a third time. The TAIL is not a landing and does not take this
 *  shape: its reader looks UP from the end, and its window is `rangeAtEnd` (#196 stage 5). */
function rangeAround(index, count, heightAt, clientHeight, overscan) {
  let lo = index, hi = index + 1, above = overscan, below = clientHeight + overscan;
  while (lo > 0 && above > 0) { lo--; above -= heightAt(lo); }
  while (hi < count && below > 0) { below -= heightAt(hi); hi++; }
  return { lo, hi };
}

/** A window clamped to what exists. */
function clampRange(lo, hi, count) {
  const start = Math.max(0, Math.min(lo, count));
  return { lo: start, hi: Math.max(start, Math.min(hi, count)) };
}

/** The two pads that stand in for what is not mounted. */
function padHeights(sums, lo, hi, count) {
  return { top: sums[lo] || 0, bottom: Math.max(0, sums[count] - (sums[hi] || 0)) };
}

/** Is a freshly measured height worth remembering? `minHeight` rejects a element that is not
 *  laid out yet (the app shell demands more than a pixel, the classic page more than zero), and
 *  `threshold` the sub-pixel noise that would rebuild the sums for nothing. */
function heightChanged(known, measured, minHeight, threshold) {
  return measured > minHeight && Math.abs(known - measured) > threshold;
}

/** A learned height for the items that have not been measured yet (#184 — and the amendment to
 *  rule 5 that it is).
 *
 *  Rule 5 said "estimate UNDER, never over", and half its reason still holds: guess HIGH and
 *  learning the truth SHRINKS the page. What it missed is that a constant FLOOR is not the neutral
 *  choice — it is the choice that MAXIMISES the distance between the guess and the truth, and that
 *  distance is exactly what displaces a reader when a run mounted ABOVE them turns from estimates
 *  into real heights. Measured under #180, walking up a 120-turn transcript in 900px steps: the
 *  record under the reader moved 2355px and 2854px on the app shell and 3263px on the classic page
 *  for a 900px request, and `scrollHeight` grew by the same amount each time — because every record
 *  above them was being carried at 30px against a real 78 or 184.
 *
 *  #179 then took away the other half of the old fear. The pads now carry the page's height BEFORE
 *  anything forces layout, so a page that shrinks under a reader no longer clamps them: the anchor
 *  correction is the only thing that has to catch it, and it is computed against the position they
 *  are at, in both directions equally.
 *
 *  So the rule becomes: **estimate CLOSE, and let the floor stand only while there is nothing to
 *  learn from.** A mean over one page's own records is right for the one quantity that matters —
 *  the SUM of a mounted run — even where it is wrong about any single record: guessing a prompt
 *  high and its answer low leaves the run they form exact.
 *
 *  Two guards, because a bad mean is worse than a floor. Nothing is used until `minSamples`
 *  records have been seen, so one short record cannot set the page's idea of a height. And a
 *  sample is CLAMPED to `outlier` times the running mean rather than rejected: one enormous record
 *  must not drag the mean, but dropping it altogether biases the mean low, which is the old bug
 *  wearing a hat.
 *
 *  It is a mean over DISTINCT records (#194): `learn(height, previous)` first takes back the share
 *  the same record taught last time, so a record measured at every size as it streams in counts
 *  once, at its latest height, and `forget(share)` withdraws a record that is gone. The class
 *  holds only the arithmetic; which share belongs to which record is the engine's (`shares`, by
 *  identity — framework §4.4), so both pages learn the same way. */
class HeightGuess {
  constructor(floor, minSamples = 8, outlier = 4) {
    this.floor = floor;
    this.minSamples = minSamples;
    this.outlier = outlier;
    this.count = 0;
    this.sum = 0;
    // What the sums READ (#194): the mean as of the last `apply`, never the live one. A mean that
    // moves under a reader mid-gesture re-estimates every never-measured record above them at
    // once — measured on the owner's session: a fraction of a pixel across 8,500 records was a
    // 7.8k px shift of the page above them — so the engine takes it only while they are at rest,
    // holding the anchor as it does.
    this.applied = floor;
  }

  /** One record's measured height, replacing what the SAME record taught before: `previous` is
   *  the share this returned for it last time, 0 for a record seen for the first time, and the
   *  return is the new share (0 when the height taught nothing). A record measured again adds no
   *  weight — the mean is over DISTINCT records, however often the open turn's tail is
   *  re-rendered or a growing record is measured at every size (#194: stacked samples of four
   *  tail records walked the shell's mean 337→362 in ten deltas with the record count flat). At
   *  or under the floor teaches nothing: it is the floor itself, or an element the layout has
   *  not reached. */
  learn(height, previous = 0) {
    this.forget(previous);
    if (!(height > this.floor)) return 0;
    const mean = this.count ? this.sum / this.count : 0;
    const share = this.count >= this.minSamples ? Math.min(height, this.outlier * mean) : height;
    this.sum += share;
    this.count += 1;
    return share;
  }

  /** A record that is gone — a rewrite dropped it, the page cleared it — takes its share back. */
  forget(share) {
    if (!share) return;
    this.sum -= share;
    this.count -= 1;
  }

  /** What the sums read: the mean as of the last `apply` (#194). */
  estimate() {
    return this.applied;
  }

  /** Take the live mean into what the sums read; true when it moved. The engine calls this only
   *  while the reader is at rest, and holds the anchor across the shift it makes (#194). */
  apply() {
    const next = this.value();
    if (next === this.applied) return false;
    this.applied = next;
    return true;
  }

  /** The floor until there is enough to say otherwise, then the running mean — never under the
   *  floor, which is a real lower bound on what a record can occupy. */
  value() {
    return this.count < this.minSamples ? this.floor : Math.max(this.floor, this.sum / this.count);
  }

  /** A width change re-guesses what has been learned, exactly as #132 step 4 re-guesses the
   *  measured heights: a block of text is about as tall as its measure is narrow. */
  scale(ratio) {
    this.sum *= ratio;
    this.applied = Math.max(this.floor, this.applied * ratio);
  }

  /** Nothing learned here applies any more — a new session, a font that changed the metrics. */
  reset() {
    this.count = 0;
    this.sum = 0;
    this.applied = this.floor;
  }
}

/** Is the viewport trace on (#192)? Decided from the page's own URL and storage — `?trace=viewport`
 *  for one load, a stored `viewportTrace` of "1" to keep it across reloads (the host reads it and
 *  passes it as `options.traceStored`, #s124, so this module touches no store) — and pure, so the
 *  contract can ask it without a browser. Off, the engine records nothing: `trace()` returns on one
 *  boolean before an entry exists, though every seam still evaluates the fields it passes (an object
 *  literal and a few rounded reads) — negligible, not zero. */
function traceWanted(search, stored) {
  if (/(^|[?&])trace=viewport(&|$)/.test(search || "")) return true;
  return stored === "1";
}

/** Can this input move the view (#s886, the engine's `lastMoveInput`)? A wheel, a finger's move and
 *  a key the browser scrolls with (`NATIVE_SCROLL_KEYS`) can. A press, a pointer's drag over the
 *  text and a tap cannot (a finger moves the view from its first `touchmove`, #s25), nor can any
 *  other key (#s905): Enter, Tab and Escape activate or leave a control, Space on a button, a
 *  summary, a select or a `role=button` (the classic page's fold heads) presses it, and a page's shortcut either relays the page without scrolling it (`o` folding the outline,
 *  `\` the list, the wrap and text-size keys) or moves the view through a commanded move that
 *  stamps its own intent (`pageBy`, `reveal`, `jumpTo` with `intent: true`). Space on a link
 *  scrolls the page, as on the text (a link takes Enter alone). A Tab that brings a control below
 *  the fold into view moves it by a scroll the engine hears and reads `P` at before any relayout.
 *  Pure, so the contract can ask it without a browser. */
function inputMovesView(event) {
  if (/^pointer/.test(event.type) || event.type === "touchstart") return false;
  if (event.type !== "keydown") return true;
  if (!NATIVE_SCROLL_KEYS.has(event.key)) return false;
  const target = event.target;
  return !(event.key === " " && target && typeof target.closest === "function" && target.closest("button,summary,select,[role=button]"));
}

/** Does this key push the view down (#s1387, the engine's `takeEnd`)? One the browser scrolls down with.
 *  Pure, so the contract can ask it without a browser. */
function keyPushesDown(event) {
  return inputMovesView(event) && (["ArrowDown", "PageDown", "End"].includes(event.key) || (event.key === " " && !event.shiftKey));
}

/** What a wheel's or a finger's gesture asks once it has gone `x` across and `y` down (#s1387): a push
 *  down ("down"), anything else ("other"), or too little to say (null): up to a `tremble` of it, or up to four
 *  while it goes no push's way, as a push may start askew. As far sideways as down is no push: it scrolls a
 *  code block, and carries a little down with it. Pure, too. */
function gestureAsks(x, y, tremble) {
  const far = Math.max(Math.abs(x), Math.abs(y));
  if (far <= tremble) return null;
  return y > Math.abs(x) ? "down" : far > 4 * tremble ? "other" : null;
}

/** Is the reader's gesture a pinch once this input is heard (#s989, the engine's `pinching`)? Two
 *  fingers on the glass make it one: a `touchstart` or `touchmove` that carries two or more touches,
 *  or WebKit's `gesturestart`, which iOS fires as the second finger lands. It stays one until the
 *  reader starts another gesture: a first finger down, a key or a wheel. A finger lifting leaves it a
 *  pinch, so the zoom's own scrolls after the lift are still the pinch's; any other input leaves it
 *  as it was. Pure, so the contract can ask it without a browser. */
function pinchAfter(pinching, event) {
  if (event.type === "gesturestart") return true;
  if ((event.type === "touchstart" || event.type === "touchmove") && event.touches) {
    if (event.touches.length > 1) return true;
    if (event.type === "touchstart" && event.touches.length === 1) return false;
  }
  if (event.type === "keydown" || event.type === "wheel") return false;
  return pinching;
}

/** The viewport history's bound (design/viewport-history.md §2): an hour, or what a case asks for
 *  with `?historyMs=<n>` — the one way a scenario can prove that entries age out. */
const HISTORY_MS = 3600000;
/** The count backstop per stream, never the bound: a live session at one transaction a second is
 *  3 600 states an hour. */
const HISTORY_CAPS = { actions: 2000, states: 4000, deltas: 2000 };
/** Inputs of one kind this close together are one gesture: a wheel is one action, not forty. */
const HISTORY_COALESCE_MS = 300;
function historyWanted(search) {
  const m = /(^|[?&])historyMs=(\d+)(&|$)/.exec(search || "");
  return m ? Number(m[2]) : null;
}

/** The smallest correction `place` writes (#s291). A browser keeps the offset in whole pixels and a
 *  write rounds to the nearest, so a correction of half a pixel or less cannot be made, and anything
 *  more can: at a full pixel, the remainders a reader under a run of fills was left with reached
 *  0.9px. */
const PLACE_EPSILON = 0.5;

/** The smallest change of width `remeasure` reads as one by its ratio alone (#132 step 4): 1%. Under
 *  it a ratio is no evidence of a width change (#s513), and the caller's `widthOnly` decides. */
const WIDTH_STEP = 0.01;

/** The scroll correction that puts an anchored element back where it was: the page measures
 *  `currentTop` and remembers `wantTop`, both relative to the viewport. Below `epsilon` the
 *  correction is noise and scrolling by it would fight the reader. */
function correction(currentTop, wantTop, epsilon) {
  const delta = currentTop - wantTop;
  return Math.abs(delta) > epsilon ? delta : 0;
}

/** The first item the reader can see, from rects the page has measured: `items` is
 *  `[{ index, top, bottom, height }]` in document order, `viewportTop`/`viewportBottom` bound
 *  the view. `epsilon` is how far above the fold still counts as gone (the app shell allows a
 *  pixel, the classic page none), and `requireHeight` skips items that are laid out to nothing.
 *  Returns the item, or null when the reader is past the last of them — which is not "the last
 *  item" but "no anchor at all": a dragged thumb leaves the window entirely, and then the
 *  scroll offset, not an anchor, says where the reader is. */
function firstVisible(items, viewportTop, viewportBottom, epsilon, requireHeight) {
  for (const item of items) {
    if (requireHeight && !(item.height > 0)) continue;
    if (item.bottom <= viewportTop + epsilon) continue;
    if (item.top >= viewportBottom) return null;
    return item;
  }
  return null;
}

/** How long the tail waits for the scroll event of a move a transaction met before it (#s481): the
 *  event says whose the move was, and #213 measured it up to about a second late. Past this the
 *  move is taken as displacement and the follower is put back at the end. */
const UNHEARD_MS = 2000;

/** How long after an instant write the browser may still report an EARLIER one (#s568). iOS WebKit
 *  scrolls on a thread of its own and, given two writes close together, can hand the main thread the
 *  first again after the second: the offset and the layout at it, by every read (the getter, a scroll
 *  event, a frame), and then the second. Measured on the 11-inch iPad Simulator (90 trials
 *  of two writes 0-50ms apart): the earlier offset read back up to 26ms after the later write, whose
 *  scroll event came by 55ms; never once that event had come; every trial rested at the later write.
 *  About twice that is the backstop, since a write the browser never reports (Chrome fires no event
 *  for some) must hold nothing past it. */
const ECHO_MS = 120;

/** #s1028, `documentFrame`'s `maxTop`: the most a window can be wider than its box for a scrollbar
 *  (a classic one is 15 to 17px at 100%; a desktop zoomed out to 67% or less measures it wider in
 *  CSS px, but its visual viewport is no taller than its box there, so the test never reaches it).
 *  Wider than that, the window is zoomed out below 1, as Safari's fast pinch out leaves it for a
 *  quarter second with its `scale` held at 1. */
const SCROLLBAR_ROOM = 24;

/** #340, a page's touch glide (`touchGlide`, #s947): how long the view must go without a scroll
 *  event before it may be still, and how far apart the two reads that confirm it are. A fling on
 *  iOS goes on for seconds after the finger lifts with no input behind it, only scroll events, and
 *  the main thread can go 100ms without delivering one while the glide carries on in the compositor,
 *  so quiet alone is not enough: two reads must agree. The app shell's own glide imports these two
 *  (#s955), so both pages time stillness alike. */
const GLIDE_STILL_MS = 200;
const GLIDE_STILL_READ_MS = 50;
/** #s1387, `pushedDown`: a wheel that comes this long after the one before starts a gesture of its own
 *  (Chrome's own pause, as far as is known, before it asks anew which box a wheel scrolls); and what a
 *  hand gives by itself, a wheel's (a slow notch gives 4px on a Mac) and a finger's. */
const WHEEL_GESTURE_MS = 500, WHEEL_TREMBLE = 3, FINGER_TREMBLE = 8;
/** #s1411, `oldWheel`: a wheel that comes this long after the one before starts a run of its own, by the stamps of the
 *  events, which a busy page does not move, though wheels heard as one carry only the last one's, so a page busy for
 *  longer than this ends the run too (a trackpad's momentum sends one a frame); and what says nothing in a run. */
const WHEEL_RUN_MS = 200, WHEEL_JITTER = 3;
/** #s1361: within how many overscans of the window's first row the session's top is near enough for its
 *  rows to be measured ahead of a glide (`topRowsFrom`). An iPhone's flick carried the view 1,300 to
 *  2,100px in the walk that found this, and an overscan is 1,500. */
const TOP_REACH = 3;

/** #s978: how far a touch glide's offset must go from where it began before the window takes a
 *  heading, and come back from the furthest it reached before the window takes the glide as heading
 *  the other way (`keepLeadingEdge`). A reversal the reader makes
 *  travels hundreds of pixels; the offset a glide reads also moves by a few against it for reasons
 *  of the engine's own (a Simulator walk read 3px up at a downward fling's second update as a live
 *  record arrived), and a heading taken from that let the window's last unit go. */
const GLIDE_TURN_PX = 24;

/** #s1131: does a write of the offset made under a wheel's scroll stick in the browser this user
 *  agent names? Not in WebKit's (Safari, the app's web view, every browser on iOS): it scrolls a
 *  trackpad's wheel on a thread of its own and sets the offset from there at its next step, so the
 *  engine's correction for a unit mounted above the reader is lost and what they read jumps by it.
 *  The owner's export from the app read it on every one of 15 mounts in two long wheels up: each fresh
 *  unit came in 55 to 176px under its estimate, the engine wrote the offset up by that, and two
 *  updates later the browser reported the offset the wheel alone had reached. Chrome keeps the write
 *  (#180 and #194 measured it, and the browser suite runs there); Firefox is not measured and is taken
 *  as Chrome. */
function wheelKeepsWrites(userAgent) {
  const agent = String(userAgent || "");
  return !(/AppleWebKit\//.test(agent) && !/(Chrome|Chromium|Edg|OPR)\//.test(agent));
}

/** Rule 7, the #103 hysteresis as the owner's #s542 amends it: what a scroll means. A scroll with
 *  the reader's input behind it DECIDES following. Acquiring the pin needs the true end
 *  (`acquire`), and so does keeping it through a move UP the reader made (`up`: "A scroll up I make
 *  keeps following only at the end", #s524: one Arrow Up at the live end was carried back down by
 *  the next growth); any other move of theirs keeps it within the old slack (`hold`), so a reader
 *  near the end does not lose follow to a small move down. A scroll with no input behind it is
 *  displacement, and a followed view that has drifted more than `heal` from the end is put back.
 *  Returns `"follow"`, `"unfollow"`, `"heal"` or `"none"`. Both pages pass the same slacks today:
 *  `acquire` 2px, `hold` and `heal` 80px (the app shell's ACQUIRE_SLACK and HOLD_SLACK in
 *  viewport.js, the classic page's PIN_SLACK and BOTTOM_SLACK in export.js). */
function classifyScroll(following, userIntent, gap, acquire, hold, heal, up = false) {
  if (userIntent) {
    const next = following && !up ? gap <= hold : gap <= acquire;
    if (next === following) return "none";
    return next ? "follow" : "unfollow";
  }
  return following && gap > heal ? "heal" : "none";
}

/* ── the engine ───────────────────────────────────────────────────────────
 * The state machine the arithmetic above serves: the contiguous window and its pads, the
 * anchor, the two height observers, the measure schedule, the follow state, the thumb-drag
 * mode, the tail converge and the position-memory debounce. Both pages had all of it, twice.
 *
 * It knows nothing about records. A page supplies:
 *   frame        — where the scrolling happens: scrollTop()/scrollTo(y)/clientHeight()/
 *                  scrollHeight()/viewportTop()/on(type, fn, opts)/isScrollbarTarget(event).
 *                  An element scroller and the document are the same engine through it.
 *   mount        — { top, window, bottom }: the two pads and the element items mount into.
 *   count        — how many items there are (a getter on the page).
 *   identityAt   — a string stable across a rewrite that re-emits the same positions.
 *   kindOf       (default: one kind) the estimator kind of an item, one of the `floors` keys.
 *   floors       — { kind: px }: the floor each kind's running mean starts from (rule 5 as #184
 *                  amends it). The estimator itself — learn, forget, apply — is the engine's
 *                  (framework §4.4); `defaultKind` (default: the first floor) takes unknown kinds.
 *   heightFor / setHeight / clearHeights / scaleHeights — where measured heights live. Persistence
 *                  only: the engine learns from every measure before it hands the height over, and
 *                  `scaleHeights` keeps the page's own floor (#132 step 4).
 *   clampIndex   (default true) whether an offset past the end reads as the last item.
 *   skipAt       (default none) an item the page is hiding: no height, and never mounted.
 *   renderAll    (default never) mount every item, whatever the offset says.
 *   renderItem   — index → an element, already stamped with its identity.
 *   following    — the page's own flag (both pages render from it), through a get/set pair.
 *   afterMount / afterRender / afterScroll / afterTransaction / followChanged / remember — the
 *   page's hooks (`afterTransaction` is the one a DOM-reading spy wants: #209).
 *
 * Every layout read and DOM write in here is the engine's own; the arithmetic above stays pure
 * so the node contract can test the rules directly. */

/** Rule 8, #140 step 2: ONE measure. An item's height is its border box plus its margins — a
 *  margin the reader cannot see still takes the space that decides where everything below it
 *  sits. This is the only place either page turns an element into a height, so the two cannot
 *  drift apart again. (Top-to-next-top, which the classic page measured until #140, charges the
 *  gap between two items to the upper one, so which item owns a margin changes as the window
 *  slides; it was tried in the engine for #132 and reverted for moving the reader on a width
 *  reflow. #128, step 1, removed the reason the classic page needed it: `#stream` is a flex column
 *  with `#stream > * { margin-top: 0 }`, so on that page the two bases agree to the integer.)
 *  It reads layout, so it lives below the marker with the rest of the engine's DOM work and not
 *  among the rules, which stay numbers in, numbers out. */
function itemHeight(element) {
  const style = getComputedStyle(element);
  return element.getBoundingClientRect().height + (parseFloat(style.marginTop) || 0) + (parseFloat(style.marginBottom) || 0);
}

/** Does a box around `target` take a push down itself (#s1387, `takeEnd`, `pushedDown`)? One inside the rows, or beside
 *  them, that scrolls and has more below: a turn's raw text. At its end it hands the push on to the page, and
 *  a code block that only scrolls sideways has nothing below, though its `overflow-y` reads as auto too. The
 *  walk ends at the first element that holds the rows, so what the frame scrolls is never asked. `up` asks it of a
 *  push up, for a finger's drag (`dragMeets`, #s1415). */
function boxTakesPush(target, rows, up = false) {
  for (let box = target; box && typeof box.contains === "function" && !box.contains(rows); box = box.parentElement) {
    if ((up ? box.scrollTop : box.scrollHeight - box.clientHeight - box.scrollTop) > 1 && /^(auto|scroll)$/.test(getComputedStyle(box).overflowY)) return true;
  }
  return false;
}

/** `P` when the reader follows: the end, whatever the end is (framework §1.7). */
const TAIL = Object.freeze({ source: "tail" });

/** An element's children as a unit is first drawn (#s504): without the `<mark>`s a page adds once it
 *  is drawn (the app shell marks the search's hits in `afterRender`), so a place counted in the old
 *  markup names the same element in the new one. */
function unmarked(parent) {
  return Array.prototype.filter.call(parent.children, child => child.tagName !== "MARK");
}

/** The record an element sits in (#s504): the row it sits in, or the unit where it sits in none (the
 *  classic page's units are records; the app shell's group heads sit outside its rows), as
 *  `anchorOn` holds an element. */
function recordOf(element, unit) {
  const row = element.closest("[data-block-index]");
  return row && unit.contains(row) ? row : unit;
}

/** What tells one record from another a rewrite put in its place (#s504): all its text, whitespace
 *  collapsed, and every link and image it holds by its address. A queued prompt picked up moves
 *  every marker behind it up a slot (#165), so the same place in a unit can hold another record, and
 *  two queued prompts may differ anywhere, or only in a link's or an image's address. Read only when a focus is to be given
 *  back, and from both markups painted (`refocus` runs after the page's `afterRender`, which fills
 *  a code box's bar, say). */
function recordIdentity(record) {
  const links = [...record.querySelectorAll("[href], [src]")].map(node => `${node.getAttribute("href") || ""} ${node.getAttribute("src") || ""}`);
  return `${(record.textContent || "").replace(/\s+/g, " ").trim()}\n${links.join("\n")}`;
}

class VirtualWindow {
  constructor(options) {
    const { frame, mount, overscan, slacks, userIntentMs, rememberMs, clampIndex, skipAt, renderAll, floors, defaultKind, historyMs, page, version, touchGlide } = options;
    this.frame = frame;
    this.mount = mount.window;
    this.topPad = mount.top;
    this.bottomPad = mount.bottom;
    this.overscan = overscan;
    this.slacks = slacks;
    this.userIntentMs = userIntentMs;
    // #140 step 4, the three things the classic page needs and the app shell does not. Each is a
    // PARAMETER with the shell's behaviour as its default, not a fork:
    //   clampIndex  the shell asks "which item is at this offset" and wants the last one when the
    //               offset runs past the end; the classic page wants PAST THE END to read as past
    //               the end, because that is what places its bottom pad under a filter.
    //   skipAt      an item the page is hiding. It cannot be expressed as a zero height, because
    //               `heightOf` falls through to `estimateAt` whenever a height is falsy.
    //   renderAll   mount everything, whatever the offset. The classic page renders a SMALL
    //               filtered set in full so its sums are exact and a one-hit jump cannot land in
    //               a pad; hundreds of force-opened folds is why that is conditional, not always.
    this.clampIndex = clampIndex !== false;
    this.skipAt = skipAt || (() => false);
    this.renderAll = renderAll || (() => false);
    // The estimator (framework §4.4): one `HeightGuess` per kind the page names in `floors`, seeded
    // by that kind's floor, and the share each identity taught it. Built here, before anything can
    // ask for a height; `defaultKind` is where a record of an unknown kind goes.
    if (!floors || !Object.keys(floors).length) throw new Error("VirtualWindow: `floors` (kind → px) is required");
    this.guesses = new Map(Object.entries(floors).map(([kind, floor]) => [kind, new HeightGuess(floor)]));
    this.defaultKind = defaultKind != null && this.guesses.has(defaultKind) ? defaultKind : Object.keys(floors)[0];
    this.shares = new Map();
    // Non-zero shares per kind, kept beside the map so I5 is an O(1) comparison (§4.12).
    this.shareCounts = new Map();
    // The invariant check mode (framework §4.12): always on, never throwing. A failed check is a
    // `violation` trace entry and an entry here — `window.__viewportViolations` — so a report from
    // a real session carries them; the console hears each rule once.
    this.violations = [];
    this.warned = new Set();
    if (typeof window !== "undefined") window.__viewportViolations = this.violations;
    this.lastWrite = null;
    // The viewport history (design/viewport-history.md): always on, the last hour of three
    // streams — the reader's actions, the engine after every transaction, the shape of every
    // records change — built from what the engine already knows and bounded by TIME; the caps in
    // `HISTORY_CAPS` are the backstop. What only the page knows (a fold, a control) reaches it
    // through `noteAction`; the page's own vocabulary for a record through `describeAt`.
    const boundWanted = historyWanted(typeof location === "undefined" ? "" : location.search);
    this.historyMs = boundWanted != null ? boundWanted : historyMs != null ? historyMs : HISTORY_MS;
    this.page = page || null;
    this.version = version || null;
    this.floors = floors;
    this.history = { actions: [], states: [], deltas: [] };
    this.lastAction = null;
    this.dragStarted = 0;
    // The last offset `onScroll` read for its own classification: the engine's belief of where the
    // reader is when nothing else says (`topBelief`) — never a read made for the history.
    this.topSeen = null;
    // The furthest down a transaction read the offset since the last scroll event (#s1089, `transact`).
    this.furthestRead = null;
    this.padsWritten = [0, 0];
    // The pads' heights as last written, unrounded (#s755: each is written only where it changes).
    this.padsSet = null;
    // #372: how far the top pad is SHORTER than the sums say — corrections absorbed while a touch
    // glide was under way (`place`), settled by one write once the view is still (`settleDebt`).
    // The model's origin moves up with it (`contentTop`), so every offset ↔ record conversion stays
    // exact while the DOM keeps the reader's content where it was.
    this.padDebt = 0;
    this.debtAhead = 0;
    // #s1351: what the bottom pad holds for the top one until the next task (`holdHeight`).
    this.padHeld = 0;
    // #s961: the heading of a touch glide, for the edge its window keeps (`keepLeadingEdge`).
    this.glideEdge = null;
    this.pendingDelta = null;
    if (typeof window !== "undefined") window.__viewportHistory = { actions: this.history.actions, states: this.history.states, deltas: this.history.deltas, export: () => this.exportHistory() };
    this.rememberMs = rememberMs;
    this.prefix = [0];
    this.lo = 0;
    this.hi = 0;
    // The width the remembered heights were measured at (#132 step 4). Zero until the first
    // `remeasure`, so the first one has no ratio and clears instead of scaling; a page for which
    // the FIRST width change is the one that matters seeds it itself, from the mount, which is
    // attached and empty here and therefore already at the width its items will be laid out at.
    this.lastWidth = 0;
    this.pendingScroll = false;
    // Sentinel far in the past: performance.now() is small right after load, so a 0 init would
    // read the load sequence's own scrolls (and the browser's async scroll restoration) as the
    // reader moving, and unpin a fresh page (#89).
    this.lastUserInput = -1e9;
    this.lastInputStamp = -1e9;
    // The run of wheels under way, and when the last smooth step was asked for (`oldWheel`, #s1411).
    this.wheelRun = null;
    this.stepAt = -Infinity;
    // The last input that can MOVE the view (a wheel, a finger, a key, a drag, a page moving it on the
    // reader's behalf), never a press or a pointer's drag over the text: what `movedByReader` asks
    // (#s886), since a click on a control that relays the page is no move of theirs.
    this.lastMoveInput = -1e9;
    // The last input that DID move the view, whatever it was (`readerLeft`, #s1336): a Tab moves it where
    // the control it goes to is out of sight, and is no input of the kind above. Set as the scroll it made
    // is heard (`onScroll`), to the input's time and not the scroll's: a glide goes on after its input.
    // The button to the end sets it too (`follow`): the view it moves is no scroll of the reader's.
    this.lastMovedInput = -1e9;
    // When words of the text were last picked out (`readerLeft`, #s1336). Noted as it happens: the rows
    // are drawn anew as records land, and the pick may be gone with them before anybody could ask for it.
    // It is told too of a pick that only moved with its rows, so it counts together with an input.
    this.lastPick = -1e9;
    // A move a transaction met before its scroll event while the reader was not moving the view
    // (`confirmFollow`, #s481): `{at}` until the event arrives, which says whose it was.
    this.unheard = null;
    // `P`, the reader's position (framework §1.7), stored: an anchor — a mounted record, the row
    // in it, where on screen that row sat — or the model form when nothing mounted is on screen,
    // each carrying the scroll offset it was read at (`at`). Between transactions the only thing
    // that moves the offset is the reader, so `P` plus the offset's drift since it was read IS
    // where they are, exactly, without reading the DOM — which is what a change that has already
    // moved the DOM needs (`transact`, below). Re-read from the DOM at the end of every transaction
    // and at the start of one the engine is about to make when the offset has moved since. Null
    // while following (the tail is the position) and while a thumb is held (#98).
    this.position = null;
    this.dragging = false;
    this.rememberTimer = 0;
    // The one timer (framework §4.2): the reader is resting once `userIntentMs` has passed since
    // their last input, and that is the only thing it decides. Two things wait for it, because
    // both would move the view under a hand that is moving it: a placement on the tail (#165) and
    // the sums taking a moved estimate (#194). Never a correction — a change that has moved the
    // DOM is placed at once, whatever the reader is doing (framework I7; #180, #196).
    this.restTimer = 0;
    this.pendingTail = false;
    this.estimatesPending = false;
    // One transaction at a time (framework §4.3): a page callback that reaches the engine while
    // one is running — `afterRender`, `followChanged` — queues its own and runs it after.
    this.transacting = false;
    this.queued = [];
    // The offset the engine's last placement wrote, read back after the write so a clamped write
    // records what the browser kept. Its scroll event is the engine's own, not the reader's, and
    // `onScroll` recognises it by this value (framework §4.1). Kept until an event that does not
    // match or the reader's next input, never waited for: Chrome for Testing 151 fires none for an
    // assignment to `scrollTop`, stable 152 fires two. A SMOOTH write (§4.10) is a range
    // `{ from, to, last }` — the path the browser's animation takes — until it arrives, when it
    // collapses to the offset; an event off that path is the reader's.
    this.wrote = null;
    // The instant writes made within `ECHO_MS` of each other, oldest first (`{ top, at }`), and
    // whether a scroll event has reported the newest (#s568): until one has, an offset at an earlier
    // one is the browser catching up, not the reader (`echoOf`).
    this.recentWrites = [];
    this.latestHeard = false;
    this.echoAfterInput = null;
    // Where the offset stood before a clamp the engine took as its own (`ownOffset`, `{ top, at }`),
    // which iOS may report once more after the clamp's own event (#s1013, `clampEcho`); null otherwise.
    this.clampedFrom = null;
    // The end as it stood while a scroll event last read the view PAST it (a touch pulling past the
    // end, a fling's bounce), the lowest such end of that stretch; null otherwise. A move up that stays
    // at or below it is the rubber band springing back, not the reader leaving the end (#s524): a turn
    // that lands under the finger raises the end, and the spring-back then ends above the new one.
    // It lasts for the gesture that made it: cleared once an event reads the view above it, when the
    // reader comes to rest (`rest`, which the app shell runs once a touch glide is still), when a new
    // first finger, a key or a wheel up starts another gesture (a wheel down does not), and by any
    // write of the engine's. A finger that pulls on after the turn landed is still the same stretch
    // (`springsBack`), as far as the furthest the band reached (`springPeak`) and the hold beyond it;
    // further down it is reading into what landed, and the stretch is over (#s631).
    this.springEnd = null;
    this.springPeak = null;
    // Whether the reader's gesture is a pinch (`pinchAfter`, #s989): two fingers made it one, and no
    // first finger, key or wheel has started another since. A reader not following acquires nothing
    // while it is: zoomed in on iOS, a spread whose fingers are at the foot of the screen keeps the
    // view on the document's end, and its first scroll read 1px short of the furthest end.
    this.pinching = false;
    // When the page last got shorter under a reader not following, and the browser pulled the offset onto its end
    // (#s1387, `transact`): from then until an input of theirs, being at the end is none of their doing.
    this.pulledAt = -Infinity;
    // Did the transaction under way start on such a pull? `place` asks it.
    this.pulledNow = false;
    // Does a reader not following stand on the page's end by such a pull, or by a scroll of theirs that took
    // nothing because the page was laid out anew under it (`onScroll`)? Then a push down asks for it (`takeEnd`).
    this.leftOnEnd = false;
    // The wheel's or the finger's gesture such a push is read from (`pushedDown`), and where the finger is.
    this.push = this.finger = null;
    // The finger that hasn't said yet what it asks, and the smooth write it met on its way (`dragMeets`, #s1415).
    this.drag = this.met = null;
    // The instant write that ended a smooth one on its way, and how far that one still had to go (`runsOver`, #s1455).
    this.cut = null;
    // The smooth write the browser is still drawing, kept when the engine forgets it (`markIntent`, #s1456).
    this.sent = null;
    // The viewport trace (#192): every decision the engine makes, with the geometry it saw, in a
    // ring buffer the reader can copy out of a bug report — `copy(window.__viewportTrace)` — and
    // on the console under one prefix. On by the page's URL or storage; `options.trace` overrides.
    const stored = options.traceStored == null ? null : String(options.traceStored);
    this.tracing = options.trace != null ? !!options.trace : traceWanted(typeof location === "undefined" ? "" : location.search, stored);
    this.traceSeq = 0;
    if (this.tracing && typeof window !== "undefined") window.__viewportTrace = window.__viewportTrace || [];

    // A height that changes on its own — a row growing, a font arriving, an estimate replaced —
    // is measured INSIDE the observer delivery (#132): after layout and before the frame paints,
    // so the pads move and the reader's position is written back in the same frame and nobody
    // sees the growth. Deferring this by a task painted the shifted content once first — a
    // one-frame jolt the classic page never had, because it restores inside its observer too.
    this.reporting = false; // inside that delivery, and the task it left (`applyAfterReport`)
    this.afterReport = 0;
    this.observer = new ResizeObserver(() => this.measureNow());
    // Displacement is a HEIGHT signal, not a scroll signal (#89): a late reflow — fonts
    // arriving, an estimate replaced by a real height, chrome around the window — grows the
    // content below the viewport WITHOUT firing a scroll event, and a pinned view is silently
    // parked a few pixels above the tail until the next apply happens to converge. The per-item
    // observer only hears an item's own height change; observing the content as a whole hears
    // every displacement, and any size change while following that leaves the bottom is healed
    // on the spot. Converging moves scroll, not size — no feedback loop.
    // Marked as a size report like the others (`inReport`, #s1367), though no pad write came of it in
    // either state a glide was played in: with the reader on the end the tail is left for later, and
    // with one who has just moved off it the transaction lets go of the end and places nothing.
    this.contentObserver = new ResizeObserver(() => {
      if (this.following && this.count && this.gapToBottom() > 1) this.inReport(() => this.transact("grown", { spontaneous: true }));
    });
    // The MOUNTED window, not the content that also holds the pads: measuring writes the pads,
    // and a pad write inside a delivery would re-fire an observer that watched them — the loop
    // the browser cuts short with "undelivered notifications", deferring the very correction
    // this delivery exists to make.
    this.contentObserver.observe(mount.window);
    // …and the same signal from AROUND the window (#140 step 4). The observer above hears the
    // mounted run's own height; nothing else. A header wrapping to a second line, a panel
    // opening, a font arriving in the chrome above the run — each moves everything below it,
    // fires no scroll event, and leaves a pinned view parked above the tail and a reader pushed
    // silently down the page. The classic page has heard this since #89/#98 by observing
    // `document.body`; the engine could not simply do the same, because that element also holds
    // the pads and measuring WRITES them, so a delivery would re-fire itself (the loop the
    // browser cuts short with "undelivered notifications", dropping the very correction it
    // exists to make). The guard is what makes it safe: only a change in where the content
    // BEGINS counts, and a pad write never moves that.
    this.lastContentTop = null;
    // Set while the scroller has had no box since the last transaction that had one (`laidOut`).
    this.wasHidden = false;
    // What was mounted or kept while hidden, owed the page's mount pass (`afterMount`, from
    // `cameBack`).
    this.mountedHidden = [];
    this.outerObserver = new ResizeObserver(() => this.inReport(() => this.displaced()));
    // BORDER-box, not the default content-box: what moves the run is often the chrome's own
    // padding — a header gaining a line of chips, a pane's inset — and a padding change leaves
    // the content box exactly as it was, so the default box hears nothing at all.
    if (mount.content) this.outerObserver.observe(mount.content, { box: "border-box" });
    const noteIntent = event => {
      if (event.type === "keydown" && event.target && (/^(INPUT|TEXTAREA)$/.test(event.target.tagName) || event.target.isContentEditable)) return;
      if (event.type === "pointermove" && !event.buttons) return;
      const stepGoesOn = this.stopFlight(event);
      // A first finger down, a key or a wheel up starts a new gesture: a stretch past the end before it
      // is over (`springEnd`, #s524). A second finger joins the gesture it lands in; a wheel down may be
      // the momentum that pulled past the end (the band's spring-back is the browser's, with no wheel).
      if ((event.type === "touchstart" && event.touches && event.touches.length === 1) || event.type === "keydown" || (event.type === "wheel" && event.deltaY < 0)) this.springEnd = this.springPeak = null;
      this.pinching = pinchAfter(this.pinching, event);
      this.markIntent(event.timeStamp, inputMovesView(event), stepGoesOn);
      this.noteInput(event);
      if (!stepGoesOn) this.takeEnd(event);
      if (event.type === "touchstart" || event.type === "touchmove") this.finger = event.touches && event.touches.length === 1 ? { x: event.touches[0].clientX, y: event.touches[0].clientY } : null;
      if (event.type === "touchstart") this.push = this.finger && { from: this.finger, over: false };
    };
    for (const type of ["pointerdown", "pointermove", "wheel", "touchstart", "touchmove", "keydown"]) {
      if (type === "keydown" && frame.onKey) frame.onKey(noteIntent, { passive: true, capture: true });
      else frame.on(type, noteIntent, { passive: true, capture: true });
    }
    // iOS's word that a second finger landed (#s989), heard even should its touch event come late.
    // It moves nothing by itself, so it marks no intent.
    frame.on("gesturestart", event => { this.pinching = pinchAfter(this.pinching, event); }, { passive: true, capture: true });
    frame.on("scroll", event => this.onScroll(event), { passive: true });
    // The scrollbar thumb owns the position while the pointer holds it (#98).
    frame.on("pointerdown", event => { if (frame.isScrollbarTarget(event)) this.beginDrag(); }, { passive: true, capture: true });
    for (const type of ["pointerup", "pointercancel", "mouseup"]) addEventListener(type, () => this.endDrag(), { passive: true, capture: true });
    addEventListener("blur", () => this.endDrag());
    // The document's own event, heard on the window as the ones above are: what the engine binds there
    // goes with the app's view when it is taken away (`Viewport.destroy`).
    addEventListener("selectionchange", () => {
      const picked = this.mount.ownerDocument.getSelection();
      // Any part of the rows: a drag may begin in the margin beside them, and all of the page may be picked.
      if (picked && !picked.isCollapsed && picked.containsNode(this.mount, true)) this.lastPick = performance.now();
    }, { passive: true, capture: true });
    // #s947: the touch glide, for a page that asks for it (`touchGlide`). Both pages ask (the app
    // shell since #s984, in place of its own copy in its `Viewport`, #372, #s943); every method below
    // that reads the glide still reads it only where `glides` is set. `touchGlide` may be a test of a
    // touch's target (#s955): only a finger moving what the frame scrolls starts a glide, and only
    // such fingers are counted, where a touch's `touches` lists every finger on the glass.
    this.glides = !!touchGlide;
    this.glidesFrom = typeof touchGlide === "function" ? touchGlide : () => true;
    // #s1131: where a write under a wheel is lost (`wheelKeepsWrites`), a wheel glides as a finger
    // does, on a page that asks for glides.
    this.wheelGlides = this.glides && !wheelKeepsWrites(globalThis.navigator && globalThis.navigator.userAgent);
    // #s1361: can a write be lost on this machine at all, under a finger or a wheel?
    this.losesWrites = this.glides && (this.wheelGlides || (globalThis.navigator && globalThis.navigator.maxTouchPoints > 0));
    this.measuredNow = new Set();
    this.topWaits = false;
    if (this.glides) this.listenForGlides();
  }

  /** #s947, the app shell's touch glide (#372, #s943) on a page that asks for it: from the finger's
   *  first MOVE until the view is still again, the engine absorbs its corrections into the top pad
   *  instead of writing the offset, and once still it settles the debt with one write. Under a
   *  moving finger iOS's pan sets the offset from where the drag began at its next move, and a fling
   *  glides on after the lift, so a write in either is lost: on the classic page, the harness's pan
   *  model moved the page by a whole measure in 6 of 60 slow drags (#s946). A tap is no glide (#s25:
   *  the glide begins at `touchmove`). A wheel or a key is the desktop's own input, whose momentum
   *  honours a write in Chrome: it ends the glide. In WebKit a wheel's scroll loses a write as a
   *  finger's does (#s1131, `wheelKeepsWrites`), so there a wheel on what the frame scrolls begins a
   *  glide of its own (`wheelGlide`), absorbed and settled the same way; on an iPad's trackpad its
   *  momentum carries on with no wheel event behind it, as a fling does. A key does not end a wheel's
   *  glide: WebKit may scroll a key's move on the same thread, and the glide ends at rest anyway.
   *  Every touch's end is heard at the window and on the element it began on, since one the page
   *  redraws under the finger is out of the page and its `touchend` reaches neither (#s431).
   *  Listeners go through the frame, so on the classic page they are the window's, and a finger
   *  moving a box that takes the pan for itself (its turn list, a menu, the image view) would start
   *  a glide too: the corrections would go into the pad while the document
   *  stood, and the tail and the estimates would wait for the lift. So a move starts a glide only
   *  where the page's test of its target says the pan moves what the frame scrolls (`glidesFrom`,
   *  #s955), and only such fingers are counted (`touching`, #s960): a finger resting on the turn
   *  list held a glide another finger had begun on the transcript until it lifted too, long after
   *  the view was still. Each finger is judged once, by where it landed (`pans`, by its
   *  `identifier`): a target the page has since taken out of it can no longer say. */
  listenForGlides() {
    this.lastScrollAt = -1e9;
    this.touching = 0;
    this.stillWaiters = [];
    this.stillTimer = 0;
    this.touchGlide = false;
    this.wheelGlide = false;
    let pans = new Map();
    const touchEnded = event => {
      const now = new Map();
      for (let i = 0; i < event.touches.length; i++) {
        const touch = event.touches[i];
        now.set(touch.identifier, pans.has(touch.identifier) ? pans.get(touch.identifier) : this.glidesFrom(touch.target));
      }
      pans = now;
      this.touching = 0;
      for (const pan of pans.values()) if (pan) this.touching++;
      this.lastScrollAt = performance.now();
    };
    this.frame.on("touchstart", event => {
      // A finger that lands is judged where it lands, though a touch whose end went unheard left
      // its identifier behind.
      for (let i = 0; i < event.changedTouches.length; i++) pans.delete(event.changedTouches[i].identifier);
      touchEnded(event);
      const target = event.target;
      if (target && target !== globalThis && target.addEventListener) {
        for (const type of ["touchend", "touchcancel"]) target.addEventListener(type, touchEnded, { passive: true });
      }
    }, { passive: true, capture: true });
    for (const type of ["touchend", "touchcancel"]) addEventListener(type, touchEnded, { passive: true, capture: true });
    this.frame.on("touchmove", event => {
      if (this.touchGlide || !this.glidesFrom(event.target)) return;
      this.touchGlide = true;
      // Still: the absorbed corrections are written back (one write, which sticks now), then
      // whatever waited for the reader to rest runs, the estimates first (#194).
      this.whenStill(() => { this.touchGlide = false; this.settleDebt(); this.rest(); });
    }, { passive: true, capture: true });
    this.frame.on("wheel", event => {
      this.touchGlide = false;
      if (!this.wheelGlides || this.wheelGlide || !this.glidesFrom(event.target)) return;
      this.wheelGlide = true;
      this.whenStill(() => { this.wheelGlide = false; this.settleDebt(); this.rest(); });
    }, { passive: true, capture: true });
    addEventListener("keydown", () => { this.touchGlide = false; }, { capture: true });
  }

  /** Is a glide under way (#s947): a finger's (`touchGlide`), or a wheel's where its writes are lost
   *  (`wheelGlide`, #s1131)? Only on a page that asked for glides. */
  gliding() {
    return this.glides && (this.touchGlide || this.wheelGlide);
  }

  /** #340: is the view moving under the reader: a finger down, their input within the intent
   *  window, or a scroll event within `GLIDE_STILL_MS`? The input clock is `inputOwnsPosition`,
   *  never `readerOwnsPosition`, which includes the glide whose end is decided here: asking it
   *  would wait on itself. */
  readerMoving() {
    return this.touching > 0 || this.inputOwnsPosition() || performance.now() - this.lastScrollAt < GLIDE_STILL_MS;
  }

  /** #340: run `fn` once the view is still: `readerMoving` false, and two reads of the offset
   *  `GLIDE_STILL_READ_MS` apart agreeing with no scroll event between them. */
  whenStill(fn) {
    this.stillWaiters.push(fn);
    this.checkStill();
  }

  checkStill() {
    clearTimeout(this.stillTimer);
    if (!this.stillWaiters.length) return;
    if (this.readerMoving()) { this.stillTimer = setTimeout(() => this.checkStill(), GLIDE_STILL_MS / 2); return; }
    const top = this.frame.scrollTop(), seen = this.lastScrollAt;
    this.stillTimer = setTimeout(() => {
      if (this.frame.scrollTop() !== top || this.lastScrollAt !== seen || this.readerMoving()) { this.checkStill(); return; }
      const waiters = this.stillWaiters;
      this.stillWaiters = [];
      for (const waiter of waiters) waiter();
    }, GLIDE_STILL_READ_MS);
  }

  /* ── the rows near the session's top (#s1361) ──
   * In a glide a correction is taken from the top pad, since a write is lost there (`place`). At the
   * session's top there is no pad left to take from: a row far taller than its estimate moved all that
   * was on screen by the difference, in one frame (333px in an iPhone walk, where the second row grew
   * and one row's estimate stood above it). Only a height known before the glide helps, so once the
   * view is still, where a write sticks, the rows near the top are mounted and measured: an overscan
   * at a time, each at its own still moment, as many as `TOP_REACH` overscans above the window. A
   * glide longer than that can still meet one, and yields. Only where a write can be lost
   * (`losesWrites`), and once for each row as it stands (`measuredNow`): another width, size or wrap,
   * every fold opened or shut at once, the raw view, and each height is a guess again. The next range
   * chosen trims them, as any others. */

  /** From which row the window should reach up now, or -1 where nothing is left to measure. A
   *  placeholder ends it: its height is a stand-in's, and mounting it would ask for its records. */
  topRowsFrom() {
    if (!this.losesWrites || !(this.lo > 0)) return -1;
    const edge = this.prefix[this.lo] || 0;
    // Before the box is read: most transactions run far from the top.
    if (edge > TOP_REACH * this.overscan || !this.laidOut() || this.renderAll()) return -1;
    let top = this.lo;
    for (let i = this.lo - 1; i >= 0 && !this.placeholderAt(i); i--) {
      if (!this.skipAt(i) && !this.measuredNow.has(this.identityAt(i))) top = i;
    }
    if (top === this.lo) return -1;
    let from = this.lo - 1;
    while (from > top && edge - this.prefix[from - 1] <= this.overscan) from--;
    return from;
  }

  /** After every transaction, and a smooth write's arrival: is there something to measure once the view
   *  is still? While such a write travels the box is not read, only the wait made: the reader's finger
   *  can cancel the move where nothing else would ask. */
  awaitTopRows() {
    if (this.topWaits || !this.losesWrites || (!this.inFlight() && this.topRowsFrom() < 0)) return;
    this.topWaits = true;
    this.whenStill(() => { this.topWaits = false; this.measureTopRows(); });
  }

  measureTopRows() {
    // Still, and a smooth write has not arrived: it asks again if it does (`ownScroll`), and one that
    // never does keeps no timer going.
    if (this.inFlight()) return;
    // The glide that has just ended may not have settled yet (its own waiter runs beside this one).
    if (this.gliding() || this.dragging) { this.awaitTopRows(); return; }
    const from = this.topRowsFrom();
    if (from >= 0) this.transact("top", { range: () => ({ lo: from, hi: this.hi }) });
  }

  /** An item's height as the sums see it: what was measured, or the page's estimate. */
  heightOf(index) {
    // A skipped item takes NO space — the pads absorb it. Asked BEFORE the estimate, because a
    // falsy height falls through to `estimateAt` and a skip would come back as an estimate.
    if (this.skipAt(index)) return 0;
    return this.heightFor(index) || this.estimateAt(index);
  }

  rebuildPrefix() {
    this.prefix = prefixSums(this.count, index => this.heightOf(index));
  }

  indexAt(y) {
    return indexAt(this.prefix, this.count, y, this.clampIndex);
  }

  /** Where the content the sums describe BEGINS, in the scroller's own coordinate (#140 step 4).
   *  Never zero on either page — the app shell's pads sit under the transcript's own top padding
   *  and the classic page's under a whole topbar and session header. Scroll-invariant by
   *  construction: a scroll of `d` moves the pad's rect by `-d` and `scrollTop` by `+d`, and the
   *  engine's own pad writes never move it either, which is what makes it safe for `displaced`
   *  to watch. Both readers want the same thing: an offset handed straight to the sums names an
   *  item about 250px late on the classic page and 24px late on the shell. */
  contentTop() {
    return this.topPad.getBoundingClientRect().top - this.frame.viewportTop() + this.frame.scrollTop() - this.padDebt;
  }

  /** The window the reader needs, read at the latest write while the browser echoes an earlier one
   *  (#s568): chosen at the echo's offset, a fallback mount missed the reader by the writes' distance. */
  rangeForScroll() {
    return rangeForScroll(this.prefix, this.count, this.readTop() - this.contentTop(), this.frame.clientHeight(), this.overscan);
  }

  rangeAround(index) {
    return rangeAround(index, this.count, i => this.heightOf(i), this.frame.clientHeight(), this.overscan);
  }

  /** The window the END wants (framework I11 for the tail): the last screenful and `overscan`
   *  above it — `rangeForScroll` at the largest offset there is. Not `rangeAround(count − 1)`:
   *  that is a landing's shape, the target at the TOP of the viewport and the reader looking
   *  down, and at the last record its downward budget has nothing to spend on, so the tail came
   *  out a screenful short of the slack every other position gets. The shortfall was invisible
   *  while a following apply mounted two windows — the offset's, then the last record's — because
   *  the first measured the screenful the second left estimated; one window per transaction
   *  (#196 stage 5) made it an offset move whenever an estimate re-applied at rest above a reader
   *  who had just unpinned. (#140 step 4 tried a tail window of its own and withdrew it on one
   *  app-shell case; the engine it was tried on had no transactions and re-read `P` after the
   *  mutation.) */
  rangeAtEnd() {
    const height = this.frame.clientHeight();
    const total = this.prefix[this.count] || 0;
    return rangeForScroll(this.prefix, this.count, Math.max(0, total - height), height, this.overscan);
  }

  /** Which index carries this identity, or -1 — the scan a rewrite makes necessary. */
  indexOfIdentity(key) {
    for (let i = 0; i < this.count; i++) if (this.identityAt(i) === key) return i;
    return -1;
  }

  /** Where the records from an anchor's own on stood when it was read, measured from its top (#s1369,
   *  `passedAnchor`): `items`, their boxes, its own first. As far as one view below the view; a reader
   *  who moved further since is held as before. It is kept out of a copy and out of what is saved. */
  noteAfter(anchor, items, viewportBottom) {
    const past = items.findIndex(item => item.top > viewportBottom + this.frame.clientHeight());
    const after = (past < 0 ? items : items.slice(0, past)).map(item => ({ key: item.element.dataset.unitKey, index: Number(item.element.dataset.unitIndex), top: item.top - items[0].top, height: item.height }));
    Object.defineProperty(anchor, "after", { value: after, writable: true, configurable: true });
  }

  /** The reader's anchor is the first visible ROW, not the first visible item (#98): an item
   *  can hold a hundred rows, and anchored on the item a growth inside it above the visible
   *  region moves everything the reader is looking at while the item's own top never moves. An
   *  item that starts BELOW the viewport is no anchor at all — the reader has left the window
   *  entirely (a dragged thumb does that) and the scroll offset places it. */
  captureDomAnchor() {
    // While the browser echoes an earlier write (#s568) the layout is the echo's, and the reader is
    // where the latest write put them: the viewport is moved by the difference (`lag`, 0 otherwise),
    // so what is visible, what straddles its top and where the anchor sits are all judged at the
    // write. Judged as the layout stood, the capture named the echo's offset (the next placement
    // wrote it for real), or an item the reader could not see.
    const at = this.readTop(), lag = this.frame.scrollTop() - at;
    const viewportTop = this.frame.viewportTop() - lag;
    const viewportBottom = viewportTop + this.frame.clientHeight();
    // What the reader can see begins below the bar the page lays over the view's top (#s986,
    // `band`): a record that ends under it is out of sight, and held by it a change to it moved what
    // they were reading. Only which item and row are picked moves: every top in the anchor is still
    // measured from the view's own top, where the placement writes it.
    const seenFrom = viewportTop + this.band();
    const rects = element => {
      const rect = element.getBoundingClientRect();
      return { element, top: rect.top, bottom: rect.bottom, height: rect.height };
    };
    const items = [...this.mount.children].map(rects);
    let child = firstVisible(items, seenFrom, viewportBottom, 1, false);
    if (!child) return null;
    // A PLACEHOLDER straddling the top (design/slow-links.md §6.2) is no anchor while the item after
    // it begins on screen (#s291). Its top is out of sight and it has no rows to refine into (below),
    // and its height is a guess the fill replaces: held by that top, the fill or a moved estimate
    // resizes it and carries everything the reader can see by the difference (measured: 3.5px when
    // a piece filled the prompt above the reader's answer). The content below it is what they see.
    if (child.top < seenFrom - 1 && this.placeholderAt(Number(child.element.dataset.unitIndex))) {
      const next = items[items.indexOf(child) + 1];
      if (next && next.top < viewportBottom) child = next;
    }
    // Alongside the anchor, the model form of the same position (#191), read from the same sums,
    // now — before any rewrite moves them. It is the fallback if the anchor's identity is gone or
    // names another record by the time it is placed (framework I12; #165). The item and its row are
    // each read with their height, so a change of width can scale where the reader is inside them
    // (`rescaled`, #s913).
    const fallback = this.modelAnchor();
    const anchor = { source: "anchor", key: child.element.dataset.unitKey, index: Number(child.element.dataset.unitIndex), top: child.top - viewportTop, height: child.height, block: null, blockTop: 0, blockHeight: 0, at, width: fallback ? fallback.width : null, seen: fallback ? fallback.seen : null, fallback };
    this.noteAfter(anchor, items.slice(items.indexOf(child)), viewportBottom);
    const rowIn = element => firstVisible([...element.querySelectorAll("[data-block-index]")].map(rects), seenFrom, Infinity, 1, true);
    // ONE predicate, applied from the item down: refine only while the thing you are holding
    // STRADDLES the viewport edge. Whatever straddles is the only thing whose top the reader
    // cannot see, so it is the only thing whose top is a lie about where they are reading.
    //
    // Descending matters because a parent qualifies whenever a child does and document order
    // offers the parent first, so an unrefined pick is always the OUTERMOST row — on the app
    // shell the wrapper around the record the reader is inside (#177), whose top sits far above
    // them and does not move when the record grows.
    //
    // Stopping matters just as much, and #178 measured why. When the picked item's own top is
    // VISIBLE, that top is already the better anchor: every row inside it sits at a fixed offset
    // below a top the reader can see. Refining anyway hands the anchor to a child BELOW the head
    // they are reading, and the next growth in that head drives it off the top of the screen —
    // 420px on the classic page, where the mounted item IS the record and `matBlock` indexes only
    // its nested `.blk` children, so the head is not an anchor candidate at all.
    //
    // Residual: a straddling parent whose own body fills the edge and whose first indexed child
    // begins well below it anchors lower than the reader is reading. Uncorrected before this too,
    // and it needs a tall body AHEAD of the children.
    let row = null;
    for (let scope = child; scope.top < seenFrom; scope = row) {
      const inner = rowIn(scope.element);
      if (!inner) break;
      row = inner;
    }
    if (row) { anchor.block = row.element.dataset.blockIndex; anchor.blockTop = row.top - viewportTop; anchor.blockHeight = row.height; }
    return anchor;
  }

  /** The anchor as the page laid out anew shows it (#s913). A width change reflows the record the
   *  reader is inside as it reflows every other, so the pixels of it above the view no longer name
   *  the same text: where the column got wider and the record shorter than they were, the whole
   *  record went above the view and the next one took the top (measured on CI's Linux runners: the
   *  outline's fold widened the column from 421px to 643px under a reader 163px into a record that
   *  became 123px). So the share of the anchored row (or item) above the view is kept, scaled from
   *  the height it was read at to the one it has now. Only above the view: a row that begins on
   *  screen keeps its line. A landing is scaled too once placed (`readLanding`, #s979): the share of
   *  its item above the view is where the reader is in it, whether they scrolled there or a restore
   *  put them there. A landing held by a row takes the row's height too (#s1002), so the share of the
   *  row above the view is kept as well: a search hit revealed 2800px into a long Read output, held
   *  on the row's top line, rose 110px as a smaller code size shrank the lines above it. The `top` its
   *  item lands at once the row is gone is that row's line, not a share of the item, and is kept
   *  while `itemTop` stands; once `readLanding` reads the item as holding it, that is the item's own
   *  top and is scaled as any. A position read at the new layout, or one with no height (a landing not yet placed, a model
   *  position), is returned as it is. */
  rescaled(position) {
    if (position.source !== "anchor") return position;
    const item = [...this.mount.children].find(child => child.dataset.unitKey === position.key);
    if (!item || (position.index != null && Number(item.dataset.unitIndex) !== position.index)) return position;
    // The share kept is the one above what the reader can see, the band's edge (#s1003, `band`), as
    // the anchor was picked there (`captureDomAnchor`): a row that begins under a bar is out of
    // sight, and the line at the band's edge is the first one read. Kept above the view's own top
    // instead, the line under the classic page's bars moved by the band times the change (a 3008px
    // Read shrinking by 160px moved it 6px), and so did the text below a pane whose foot was in view.
    const band = this.band();
    const scale = (sat, then, now) => sat < band && then > 0 && now > 0 && Math.abs(now - then) >= 0.5 ? band + (sat - band) * now / then : sat;
    // `offsetOf` holds the row where it resolves with a height, else the item (`held`).
    const row = this.heldRow(item, position);
    if (row) {
      const blockTop = scale(position.blockTop, position.blockHeight, row.getBoundingClientRect().height);
      return blockTop === position.blockTop ? position : { ...position, blockTop };
    }
    if (position.itemTop != null) return position;
    const top = scale(position.top, position.height, item.getBoundingClientRect().height);
    return top === position.top ? position : { ...position, top };
  }

  /** What a code line is on this page (#s985): a selector for one row of a code pane, or none. */
  lineSelector() {
    return null;
  }

  /** Before a step that reflows code out of proportion to what the engine read (#s985): wrapping
   *  long lines, or a code size at which they wrap anew. The page takes this note before it moves,
   *  and the step's transaction holds what it names (`relined`): the first thing that begins in
   *  sight below the band, a code line where one does (`lineSelector`), else a row or the item.
   *  Held by its top, as any other change holds it, the record straddling the view's top kept a
   *  line far above the view where it was, and all it gained or lost below that line moved what
   *  the reader saw: wrapping a pane whose foot alone was on screen carried the reply below it
   *  3337px down. Null where nothing begins in sight (one record fills the view): the step then
   *  holds as any change does. */
  noteReflow() {
    if (!this.laidOut()) return null;
    // Judged at the latest write while the browser echoes an earlier one (#s568), as `captureDomAnchor`
    // judges what is in sight.
    const lag = this.frame.scrollTop() - this.readTop();
    const viewportTop = this.frame.viewportTop() - lag, seenFrom = viewportTop + this.band();
    const viewportBottom = viewportTop + this.frame.clientHeight();
    const lines = this.lineSelector();
    const candidates = lines ? `[data-block-index], ${lines}` : "[data-block-index]";
    // What begins in sight: a hidden element has no geometry and is passed over.
    const begins = rect => rect.height > 0 && rect.top >= seenFrom - 0.5 && rect.top < viewportBottom;
    for (const item of this.mount.children) {
      const rect = item.getBoundingClientRect();
      if (rect.height <= 0 || rect.bottom <= seenFrom) continue;
      if (rect.top >= viewportBottom) return null;
      const key = item.dataset.unitKey, index = Number(item.dataset.unitIndex);
      if (begins(rect)) return { key, index, block: null, line: -1, sat: rect.top - viewportTop };
      // The item straddles the band's edge: what inside it begins in sight, in document order.
      for (const element of item.querySelectorAll(candidates)) {
        const at = element.getBoundingClientRect();
        if (at.height > 0 && at.top >= viewportBottom) return null;
        if (!begins(at)) continue;
        const isRow = element.matches("[data-block-index]");
        const row = isRow ? element : element.closest("[data-block-index]");
        const holder = row && row !== item && item.contains(row) ? row : item;
        const line = isRow ? -1 : [...holder.querySelectorAll(lines)].indexOf(element);
        return { key, index, block: holder === item ? null : holder.dataset.blockIndex, line, sat: at.top - viewportTop };
      }
    }
    return null;
  }

  /** The position that holds what `note` named where it is now (#s985, `noteReflow`), its line on
   *  screen kept: the row (or item) it is in, placed so that it sits where the note saw it. The
   *  anchor as it was where the note's line or row is gone, and a landing in force, which keeps
   *  its own line. */
  relined(position, note) {
    if (!note || position.source !== "anchor" || position.commanded) return position;
    const item = [...this.mount.children].find(child => child.dataset.unitKey === note.key);
    if (!item || Number(item.dataset.unitIndex) !== note.index) return position;
    const row = note.block == null ? item : item.querySelector(`[data-block-index="${note.block}"]`);
    const element = row && note.line >= 0 ? row.querySelectorAll(this.lineSelector() || ":not(*)")[note.line] : row;
    if (!element) return position;
    const itemRect = item.getBoundingClientRect(), rowRect = row.getBoundingClientRect();
    if (rowRect.height <= 0) return position;
    const blockTop = note.sat - (element.getBoundingClientRect().top - rowRect.top);
    const held = { ...position, key: note.key, index: note.index, top: blockTop - (rowRect.top - itemRect.top), height: itemRect.height };
    // A landing's own top (`readLanding`) is the landing's, not this hold's.
    delete held.itemTop;
    return row === item
      ? { ...held, block: null, blockTop: 0, blockHeight: 0 }
      : { ...held, block: note.block, blockTop, blockHeight: rowRect.height };
  }

  /** The page reflowed code since it took `note` (#s985): the classic page's wrap, the page-wide one
   *  or a block's own. The DOM has already moved, so this measures now, as `sizeStepped` does, and
   *  the page was laid out anew (`relaid`): the offset the browser pulled back as it lost height is
   *  no move of the reader's. */
  reflowed(note) {
    this.measuredNow.clear();
    if (!this.laidOut()) { this.wasHidden = true; return; }
    this.transact("measure", { spontaneous: true, measure: true, relaid: true, reflow: note });
  }

  /** The scroll offset `P` names (framework §1.7). The anchor IS the position (#132) — an item, a
   *  row inside it, and where on screen that row sat — and the offset is DERIVED from it, from the
   *  item's own rect: the same quantity the sums stand for, known exactly where it is mounted, and
   *  not summed through heights a rewrite has just turned back into estimates (measured: twenty
   *  records off). The model form is the sums' own position, for a reader no mounted item can hold
   *  (#191). The tail is the end, whatever the end is. `null` for an anchor whose record is not
   *  mounted: nothing to hold it by. Placing it from the sums was tried and reverted — the paths
   *  that lose the anchor are the ones that just cleared the heights (a width change), so the sums
   *  there are estimates and the "restore" lands the reader somewhere else entirely. */
  offsetOf(position) {
    // The tail is the furthest the offset can go, not `scrollHeight`: written as `scrollHeight`
    // the browser clamps it and every placement reads as a full-viewport correction that was
    // never made (the trace showed twelve in a row at the bottom of a quiet page). The same end the
    // gaps read (`endTop`, #s987).
    if (position.source === "tail") return Math.max(0, this.endTop());
    if (position.source === "model") return this.documentTopOf(position.index) + position.offset;
    const item = [...this.mount.children].find(child => child.dataset.unitKey === position.key);
    if (!item || (position.index != null && Number(item.dataset.unitIndex) !== position.index)) {
      // The identity is gone, or names another record: ids are positional (#165), so after a
      // queued prompt's pickup the same id is the record one slot up. The model form captured with
      // the anchor, before the rewrite, is the position (framework I12). Merely unmounted — the
      // same record still at its index, outside the window — stays put, as above.
      const moved = position.index != null && this.indexOfIdentity(position.key) !== position.index;
      return moved && position.fallback ? this.offsetOf(position.fallback) : null;
    }
    const { element, sat } = this.held(item, position);
    // The row's place inside its item is relative geometry — the pads do not move it.
    const within = element === item ? 0 : element.getBoundingClientRect().top - item.getBoundingClientRect().top;
    // Where the item IS, in the scroller's coordinate. Measured, not summed: the sums are the
    // model's, and above a mounted item they are exact only when every height in between has
    // been measured — during a tail rewrite they are estimates again.
    const itemTop = item.getBoundingClientRect().top - this.frame.viewportTop() + this.frame.scrollTop();
    return itemTop + within - sat;
  }

  /** The row inside `item` that `position` is held by: its `[data-block-index]` row where that
   *  resolves with a height, else null. A row the page hid has no geometry, its rect all zeros:
   *  the classic page keeps a closed fold's nested records in the DOM, hidden (#s977). */
  heldRow(item, position) {
    if (position.block == null) return null;
    const row = item.querySelector(`[data-block-index="${position.block}"]`);
    return row && row.getBoundingClientRect().height > 0 ? row : null;
  }

  /** What `position` holds inside its mounted `item`, and where on screen (#s977): the row at
   *  `blockTop` where it resolves with a height, else the item at `top`. The placement (`offsetOf`)
   *  and the check (I7) read this one answer, so the check measures what was held.
   *
   *  An item held by its top has FOLDED under the reader when two things hold. First, at that top it
   *  would now end at or above the view's top. Second, it lost at least as much as lay above the view:
   *  the change reached into what the reader saw. Collapse-all closing the record they were inside,
   *  and taking the row they were in, does both. Held at its old top, all of it sits above the view
   *  and the reader is left among the records after it (measured: 426px to 396px above, as #s913's
   *  width change once left a reader past a whole record). Its head is put where the page lands a
   *  record (`headLine`) instead, so the record they were reading is in sight.
   *
   *  A record that showed only a sliver and lost less than lay above the view keeps its top. A
   *  smaller code size can do that, and the reader was reading the record after it. Only a position
   *  read with its item's height qualifies: a landing takes its height once placed (`readLanding`,
   *  #s979), and one not yet placed is not judged. The scroll since `P` was read is not weighed. A fold's
   *  reshape starts with none (0 in the walk's dump and in every run of its case); a transaction
   *  that places a `P` it kept with a drift lands a folded head that much off the line.
   *
   *  "Above the view" is above what the reader can see: the band a bar over the view's top covers
   *  counts as above it (#s986, `band`). A record folded to end under the bar is as far out of
   *  sight as one folded wholly above the view, and at its old top its head sat hidden there.
   *
   *  A landing held by a row that survives a fold keeps its row, and its record keeps that row's
   *  line: the row is put back on it when the record opens again, as before #s979. */
  held(item, position) {
    const row = this.heldRow(item, position);
    if (row) return { element: row, sat: position.blockTop };
    const now = item.getBoundingClientRect().height;
    // A landing held by a row keeps that row's line in `top`, where its item lands once the row is
    // gone; whether the item folded is judged from where it really began (`itemTop`, `readLanding`).
    const began = position.itemTop != null ? position.itemTop : position.top;
    const band = this.band();
    const folded = began < band && position.height > 0 && began + now <= band && now <= began + position.height - band;
    return { element: item, sat: folded ? this.headLine() : position.top };
  }

  /** How far below the view's top the page lands a record, so its head is seen: the top of the
   *  view by default. A page with a bar over the top of its scroller says where its landings go
   *  (the classic page's `GOTO_Y`, the app shell's `landing`). */
  headLine() {
    return 0;
  }

  /** How far below the view's top a bar the page lays over its scroller covers it (#s986): nothing
   *  by default. What lies under the bar is out of the reader's sight, so it is no anchor
   *  (`captureDomAnchor`) and a record folded to end there has folded under the reader (`held`).
   *  The classic page's fixed top bar reaches its bottom edge, and its turn bar the bottom it has
   *  where it sticks; the app shell's turn bar too, about 31px, above its 52px landing line. A page
   *  reads it from its layout, never from
   *  anything the engine's own position decides: a band that moved with the position would move
   *  the anchor that moved it. Not the same as `headLine`, which lies below the band: a record
   *  between the bar and the line is in sight. */
  coveredBand() {
    return 0;
  }

  /** The page's band (`coveredBand`), at most half the view: a window no taller than its bar still
   *  has something in sight to hold. */
  band() {
    const band = this.coveredBand() || 0;
    return band > 0 ? Math.min(band, this.frame.clientHeight() / 2) : 0;
  }

  /** The ONE write (framework I2): `P` in, `scrollTop` out, through the frame's `scrollTo`. Written,
   *  not nudged — `scrollTo(where it goes)` rather than `scrollBy(how far it has drifted)`: an
   *  increment carries whatever the last one missed and needs the anchor already laid out under
   *  the offset it is correcting, so a path that skips it leaves the error behind.
   *
   *  `P` was read at offset `at`; the reader may have scrolled since, and that scroll is theirs to
   *  keep (framework I1): what is written is where `P` sits now plus that `drift`, so over a DOM
   *  that has not moved the write is a no-op and over one that has it undoes exactly the engine's
   *  own displacement. The drift is the TRANSACTION's to compute, once, from the offset it started
   *  at: nothing the reader does can land inside a synchronous transaction, so an offset change
   *  after its start is never theirs — it is a clamp (the page shrank above a reader near its end
   *  while the sums took a smaller estimate; measured: 1,882px read as the reader's and placed
   *  twice) or the engine's own write. No policy lives here — whether to write at all is the transaction's decision
   *  (`transact`, framework §4.3), and for an anchor or a model position the answer is always yes:
   *  not writing does not leave the reader alone, it displaces them by exactly the correction
   *  withheld (#180 measured +1954px per 900px step on the scroll path; #196 measured 503px of
   *  motion for 780px of wheel with a 300px growth above a fling, and 51px lost per wheel under a
   *  live tail on the owner's session, both with the correction deferred and then dropped).
   *
   *  Returns whether the reader is where `P` says — placed, or already there. */
  place(position, drift = 0, smooth = false) {
    if (!position) return false;
    if (this.dragging) this.violation("I14", { source: position.source });
    const base = this.offsetOf(position);
    if (base == null) { this.trace("place:unmounted", { anchor: position.key }); return false; }
    const want = base + drift;
    // Against where the offset IS — or, while a smooth write travels, where it is GOING: mid-flight
    // every offset differs from the destination, and comparing against it re-issued the animation
    // on every observer notification of the records the jump had just mounted.
    const current = this.inFlight() ? this.wrote.to : this.readTop();
    // #372: during a TOUCH glide a write does not stick — iOS carries the glide on from its own
    // offset (#340), the next transaction reads that as the reader somewhere else (I11, I10) and
    // places again: the jitter. So a correction made then is absorbed instead: the top pad gives up
    // (or takes) exactly the shift, the reader's content stays where the screen shows it, and the
    // debt is settled with one write once the view is still. Only a correction — a command's
    // destination, a smooth write and the tail are written as ever — and only where the pad can
    // hold it; the page decides what a glide is (`absorbCorrections`). The pad moves the content,
    // not the offset, so the whole shift is absorbed, past the end or not: a view a finger stretched
    // past the end keeps its rows. But not where the browser has just pulled the offset onto the end
    // (`pulledNow`, #s1387): there a pad that gives makes the page shorter than the offset, and the
    // browser pulls it once more by as much, with the rows where they were. So it gives only what the
    // end allows, as a write goes, and the record says it is held short of `want` (I7), as below.
    if (!smooth && !position.commanded && position.source !== "tail" && this.absorbCorrections()) {
      const aim = this.pulledNow && want > current ? Math.max(current, Math.min(want, this.furthestTop())) : want;
      if (aim !== want) this.lastWrite = { want, got: aim };
      const delta = correction(current, aim, PLACE_EPSILON);
      if (!delta) return true;
      // How far the content moved down under the reader. In a size report the two pads must come out as
      // high together as they were (`holdHeight`), and the browser cuts each to its own smallest unit
      // (1/64px in Chrome and Safari, 1/60 in Firefox): a shift of any other fraction, as a record's
      // share at a new width gives (`rescaled`), left the content a unit off the height just read, and
      // the notice came all the same (#s1367). A quarter of a pixel is on both grids.
      const shift = this.reporting ? Math.round(-delta * 4) / 4 : -delta;
      const pad = (this.prefix[this.lo] || 0) - this.padDebt;
      if (shift <= pad) {
        this.padDebt += shift;
        if (this.reporting) this.holdHeight(shift);
        this.updatePads();
        // The model's origin moved with the pad, by design; `displaced` watches it for moves the
        // engine did NOT make.
        this.lastContentTop = this.contentTop();
        this.trace("absorb", { source: position.source, anchor: position.key || null, shift: Math.round(shift), debt: Math.round(this.padDebt) });
        return true;
      }
      // More than the pad can hold — the glide reached content estimated far too short, with too
      // little estimated above it to give. A write would still not stick, so none is made: the
      // reader is where the glide put them (`transact` mounts around that offset and `P` is re-read
      // there). For a model position there was nothing of theirs on screen to keep still; for an
      // anchor it is one visible jump, never the fight. A pad kept tall for this placement (`debtAhead`,
      // #s1379) goes down to the sums first, or the rows would jump by that height too.
      if (this.debtAhead < 0) {
        this.padDebt -= this.debtAhead;
        this.debtAhead = 0;
        this.updatePads();
        this.lastContentTop = this.contentTop();
      }
      this.yielded = true;
      this.trace("yield", { source: position.source, anchor: position.key || null, shift: Math.round(shift), pad: Math.round(pad) });
      return true;
    }
    // The write goes only as far as the offset can go, in either form (#s767): a landing line below
    // the session's end (a search step onto its last hit) asks for more than the page holds, and iOS
    // took an instant write past the end as a rubber band, whose scroll events came inside the tap's
    // input window, were read as the reader's and let go of the step's hold. Clamped before the
    // comparison, a hold the end keeps short of its line writes nothing until the page grows; a
    // smooth write's `to` is reachable, so its range always collapses (§4.10).
    const to = Math.max(0, Math.min(want, this.furthestTop()));
    // At the bottom end the write was clamped to, a pixel either way is the browser's own rounding
    // of where that end is (iOS kept 178288 of a write of 178289 and fired it as an event, #s767):
    // written again at every transaction while a hold stands, it is only settled back. The top, 0,
    // is exact.
    const delta = to < want && Math.abs(current - to) <= 1 ? 0 : correction(current, to, PLACE_EPSILON);
    // A landing asked for where the view stands, by a key that made the engine forget the step on its way (`markIntent`): the
    // browser goes on with that step, before its first px too, so the write is made to end it (#s1465).
    const ends = position.commanded && !!this.sent && !this.inFlight() && this.drawsAhead();
    if (!delta && !ends) {
      // Held short of `want` with nothing to write: I7 asks only of a write the browser kept, so
      // the record says what was asked and where the page let the offset stay (§4.12), however
      // little short, or an earlier record kept whole would be measured against an offset the
      // browser has since settled.
      if (to !== want) this.lastWrite = { want, got: current };
      return true;
    }
    // What the smooth write before this one still had to go: its next frame is still to come (`runsOver`).
    const left = this.unspent(), from = smooth ? this.frame.scrollTop() : null;
    // A step sent on to the very offset the view is at: Chrome starts no animation for it and tells of no end, so the view
    // stays where that frame leaves it (#s1465). An instant write is the same to the browser, and `runsOver` puts it right.
    if (smooth && left && this.drawsAhead() && Math.abs(to - from) < 1) smooth = false;
    if (smooth) {
      // The animation is the browser's, and `ownScroll` walks its events (§4.10).
      this.frame.scrollTo(to, true);
      this.wrote = { from, to, last: from, over: left };
      this.recentWrites = [];
      this.echoAfterInput = null;
      this.springEnd = this.springPeak = null;
      this.sent = this.wrote; this.cut = null;
      // It forgets the offset from before a clamp the engine took as its own too (#s1013): a range
      // is no offset for `readTop` to take in its place, and its path, which `ownScroll` walks, is
      // the belief now (#s1020). An instant write keeps it, as it keeps the writes before it.
      this.clampedFrom = null;
    } else {
      this.frame.scrollTo(to);
      // A key such as `k` makes the engine forget the step that is on its way, and the browser goes on with it (#s1456). A second
      // write before any event has told of the first still has that frame to come (`runsOver`): a head brought in, then put on its line.
      this.sent = null;
      this.wrote = this.frame.scrollTop();
      this.cut = left ? { top: this.wrote, left } : null;
      this.met = null; // An instant write ends the browser's animation: no finger meets it now (#s1415).
      const now = performance.now();
      this.recentWrites = this.recentWrites.filter(write => now - write.at < ECHO_MS);
      this.recentWrites.push({ top: this.wrote, at: now });
      this.latestHeard = false;
      // A write after the reader's input starts the writes `echoOf` knows again (#s524).
      this.echoAfterInput = null;
      this.springEnd = this.springPeak = null;
      // What was asked, not the clamp: I7 is checked only when the write was all of it and the
      // browser kept it (§4.12).
      this.lastWrite = { want, got: this.wrote };
    }
    this.trace("place", { source: position.source, anchor: position.key || null, index: position.index == null ? null : position.index, want: Math.round(want), to: Math.round(to), delta: Math.round(delta), drift: Math.round(drift), smooth });
    return true;
  }

  /** The position the SUMS name, for a reader no mounted item can hold (#191): the item whose span
   *  the scroll offset falls in, and how far into it. Read BEFORE a mount changes the sums, so it
   *  describes the layout the reader actually scrolled through. */
  modelAnchor() {
    // At the latest write while the browser echoes an earlier one (#s568): `contentTop` is the same
    // in either layout.
    const at = this.readTop(), y = at - this.contentTop();
    const index = Math.max(0, Math.min(this.indexAt(y), this.count - 1));
    // The offset is SIGNED: above the first record (the page header, a jump to the very top) it is
    // how far above, and clamping it to zero would pull the reader down onto record 0 — measured
    // as the turn bar lighting up at the top of the page. Past the last record it is the bottom
    // padding. Either way the restore reproduces the offset the reader had. Read from a page laid out
    // at `width`, at `seen` (#s886: `relaidSince`, `movedByReader`).
    return { source: "model", index, offset: y - (this.prefix[index] || 0), at, width: this.mount.getBoundingClientRect().width, seen: performance.now() };
  }

  /** One entry in the viewport trace (#192): what the engine decided, and the geometry it decided
   *  it against. Nothing here is computed unless the trace is on. */
  trace(event, fields) {
    if (!this.tracing) return;
    const now = performance.now();
    const entry = Object.assign({
      seq: ++this.traceSeq,
      t: Math.round(now),
      event,
      following: this.following,
      dragging: this.dragging,
      lo: this.lo,
      hi: this.hi,
      count: this.count,
      top: Math.round(this.frame.scrollTop()),
      height: Math.round(this.frame.scrollHeight()),
      pads: [Math.round(parseFloat(this.topPad.style.height) || 0), Math.round(parseFloat(this.bottomPad.style.height) || 0)],
      sinceInput: Math.round(now - this.lastUserInput),
      position: this.position ? `${this.position.source}:${this.position.key != null ? this.position.key : this.position.index}` : null,
      pending: (this.pendingTail ? "tail " : "") + (this.estimatesPending ? "estimates" : "") || null,
    }, fields || {});
    if (typeof window !== "undefined" && window.__viewportTrace) {
      window.__viewportTrace.push(entry);
      if (window.__viewportTrace.length > 500) window.__viewportTrace.shift();
    }
    if (typeof console !== "undefined" && console.debug) console.debug("[viewport]", JSON.stringify(entry));
  }

  /** `P` for a transaction about to run (framework §4.3). The tail while following; nothing while
   *  a thumb is held (framework I14) or the caller placed the reader itself (a jump); the anchor a
   *  page captured before its own mutation, when it hands one over. Otherwise the stored `P` —
   *  re-read from the DOM first if the offset has moved since it was read, because the engine is
   *  about to move the DOM and the view it reads now is still the reader's own.
   *
   *  A SPONTANEOUS change is the one case that must NOT re-read (#98): a row that grew under the
   *  observer has already moved the view by the time it is heard, and a position captured then
   *  describes the moved view and corrects nothing. That case takes the stored `P` as it is, and
   *  `place` adds the reader's scroll since it was read. This is what turns a growth above a fling
   *  into a no-op for the reader (#196): every scroll event used to clear the kept anchor, so the
   *  growth's observer found nothing to hold and re-read the displaced view. */
  positionFor(options) {
    if (options.place === false || options.position === null) return null;
    // The tail needs nothing mounted, and a records change that fills an EMPTY page while
    // following starts from it (§4.11): the count here is the one before the mutation.
    if (this.following) return options.tail === false ? null : TAIL;
    if (!this.count || this.dragging) return null;
    if (options.position) return options.position;
    if (options.spontaneous) return this.position;
    // Hidden, or just shown again: the offset is not the reader's, and `P` stands (`laidOut`).
    if (!this.laidOut() || this.wasHidden) return this.position;
    // While a smooth write is travelling the offset is moving because of the engine, not the
    // reader: `P` is the destination and is kept (§4.10). A position a command set is kept, while its
    // anchor resolves, through a move of a pixel or less, the scroll handler's own echo (`ownScroll`):
    // read again there, a search step's hold at the session's end was lost when iOS settled the step's
    // write a pixel up by itself (#s767), the next turn's transaction took the item above the hit as
    // `P`, and that item's rewrite carried the hit off the screen. Nor is that pixel the reader's
    // drift: the hold is placed on its line again. A larger move no event has told of yet is read
    // as before.
    const held = this.position && this.position.commanded && this.position.at != null
      && Math.abs(this.position.at - this.readTop()) <= 1 && this.anchorResolves(this.position);
    if (!this.position || (!held && this.position.at !== this.readTop() && !this.inFlight())) {
      // Nor is `P` read from a page laid out again since it was read (#s886): a width change (or a
      // remeasure's own layout change) reflows every record, so the record at the old offset is
      // whichever one the records above the reader grew over, not theirs. Measured on CI: the phone
      // step's remeasure met an offset that had moved with no input, read the page already laid out
      // at 390px, named the record five units above the reader's and held THAT one, 2,000px above
      // the tail. `P` is taken as stored, and `transact` adds the move only where it was theirs.
      if (this.position && this.relaidSince(this.position, options)) return this.position;
      this.position = this.captureDomAnchor() || this.modelAnchor();
    }
    return this.position;
  }

  /** Re-read `P` where the transaction left the reader: the same position, at the new offset. A
   *  position a command set (`jumpTo`, `reveal`) is kept instead, while its anchor still resolves
   *  at its index — never through the fallback (a held model form across measures is #191 again)
   *  — so every later transaction places the TARGET where the reader put it, until they move
   *  (`releaseHold`). Its offset is where the write went: the destination of a smooth write still
   *  in flight.
   *
   *  `placed` is the anchor the transaction just placed, with no drift of the reader's. A whole-pixel
   *  offset can leave it up to half a pixel from where `P` said, and `place` writes nothing under
   *  `PLACE_EPSILON`: that remainder is the engine's, not the reader's, so `P` is read again as if
   *  the placement had been exact — on whatever anchor the reader now sees first (#s291). Taken as
   *  read, each remainder became the new `P` and the next was measured from there: a reader under a
   *  run of fills, each moving the estimates above them by under a pixel, walked 1.3px over ten
   *  (I1: the engine's own noise never redefines `P`). */
  syncPosition(placed = null) {
    // Hidden, there is nowhere to read `P` from, and it stands (`laidOut`).
    if (!this.laidOut()) return;
    if (this.following || this.dragging || !this.count) { this.position = null; return; }
    const held = this.position && this.position.commanded ? this.position : null;
    // A held landing is read as any `P` is: at its width and time, for `movedByReader` once released (#s886), and its item's height (#s979).
    if (held && this.anchorResolves(held)) { this.readLanding(held); held.at = this.inFlight() ? this.wrote.to : this.readTop(); held.width = this.mount.getBoundingClientRect().width; held.seen = performance.now(); return; }
    // The browser echoing an earlier write (#s568) shows a layout the reader never moved to: `P` stays
    // where the transaction placed it, at the write. Where the records after it stand isn't read there (`after`).
    if (this.position && Math.abs(this.position.at - this.wrote) <= 1 && this.echoOf(this.frame.scrollTop())) { this.position.at = this.wrote; if (this.position.after) this.position.after = null; return; }
    const read = this.captureDomAnchor() || this.modelAnchor();
    const exact = placed && placed.source === "anchor" && this.anchorResolves(placed) ? this.offsetOf(placed) : null;
    // How much further down the view is than the placement asked; more than a pixel is a clamp, not
    // a remainder, and the view as read is the reader's.
    const left = exact == null ? 0 : this.readTop() - exact;
    if (left && Math.abs(left) <= 1) {
      if (read.source === "anchor") { read.top += left; read.blockTop += left; } else read.offset -= left;
    }
    this.position = read;
  }

  /** A held landing, read at the layout its placement left (#s979) as `captureDomAnchor` reads any
   *  anchor. It takes its item's height, so the fold (`held`) and the width rescale (`rescaled`)
   *  judge it as they judge a place the reader scrolled to.
   *
   *  A landing held by a row also takes its item's own top (`itemTop`): the row's line less where
   *  the row sits inside it. Its `top` stays the row's line, which `landingAt` gave it. That is where
   *  the item's head lands if the row goes and the item did not fold: a nested record jumped to on
   *  the line, then collapse-all, shows its record's head on that line. Moved to the item's own top
   *  instead, the head went above the line by the row's offset, under the classic page's bar or
   *  past the view's top (the review of #s979). Once the row is gone and the item holds the landing
   *  at `top`, that is the item's top, and `itemTop` is dropped. It takes the row's height as well
   *  (`blockHeight`, #s1002), so a code-size step or a width change keeps the row's share above the
   *  view (`rescaled`), as it does for a reader who scrolled there.
   *
   *  Before #s979 a landing had no height, and one above the view stayed there when collapse-all
   *  folded its record: a session reopened inside a record, then collapse-all, left the record's
   *  head wholly above the view on both pages.
   *
   *  A landing the placement just folded, its head put on the page's line (`held`), is held from
   *  there by that head, and its row is dropped. So is the model form it falls back on. Kept at its
   *  old top with its new height, the check that follows would judge it unfolded and want it at that
   *  top (I7), and the next transaction would put it back wholly above the view. Read before the
   *  height changes: `held` weighs what the item lost against the height it was placed at. */
  readLanding(position) {
    const item = [...this.mount.children].find(child => child.dataset.unitKey === position.key);
    const { element, sat } = this.held(item, position);
    const rect = item.getBoundingClientRect();
    if (element !== item) {
      const row = element.getBoundingClientRect();
      position.itemTop = position.blockTop - (row.top - rect.top);
      position.blockHeight = row.height;
    } else {
      position.itemTop = null;
      if (sat !== position.top) {
        position.top = sat; position.block = null; position.blockTop = 0;
        if (position.fallback) position.fallback = { ...position.fallback, offset: -sat };
      }
    }
    position.height = rect.height;
    const items = [...this.mount.children].map(element => { const box = element.getBoundingClientRect(); return { element, top: box.top, height: box.height }; });
    this.noteAfter(position, items.slice(items.findIndex(one => one.element === item)), this.frame.viewportTop() + this.frame.clientHeight());
  }

  /** Does this anchor name a mounted item at its own index? */
  anchorResolves(position) {
    if (position.source !== "anchor") return false;
    const item = [...this.mount.children].find(child => child.dataset.unitKey === position.key);
    return !!item && (position.index == null || Number(item.dataset.unitIndex) === position.index);
  }

  /** Has the page been laid out again since `position` was read, so that the DOM no longer shows
   *  where it puts the reader (#s886)? A remeasure says so (`relaid`: the layout changed under
   *  everything), for any stored position, a command's hold included; and so does a column whose
   *  width is not the one `P` was read at, for a position that recorded one: a transaction the
   *  reader's scroll batch runs before the page's remeasure reads the new layout too. */
  relaidSince(position, options = {}) {
    if (position.source === "tail") return false;
    if (options.relaid) return true;
    return position.width != null && Math.abs(this.mount.getBoundingClientRect().width - position.width) >= 0.5;
  }

  /** Was a move of the offset since `position` was read the reader's (#s886)? An input of theirs
   *  that can move the view came after it was read (`lastMoveInput`: a press on a control is none),
   *  or one is still under way (a thumb held, or within the intent window; the app shell adds a
   *  fling gliding on after its last touch). Without
   *  either, the browser moved it: a clamp as a layout change shortened the page (measured: the
   *  phone step's second layout pass took 262px off a reader at the end, with no scroll event
   *  before the remeasure), or its settling. A position with no time recorded counts any move. */
  movedByReader(position) {
    if (position.seen == null || this.dragging) return true;
    // #s886, the glide (#s947): a move across a relayout made while a glide carries on is the
    // reader's, though their last touch came before `P` was read.
    if (this.gliding()) return true;
    return this.lastMoveInput >= position.seen || performance.now() - this.lastMoveInput < this.userIntentMs;
  }

  /** Has the reader gone on to something else since `since`, when they asked for a place that was not
   *  here yet (#s1336)? They have once they moved the view, by an input that can, by one that did (a
   *  Tab), or by a control that takes them elsewhere (a jump or `follow`, told `intent`); or once they
   *  picked out words of the text, which a move would take from under them. A press that does none of
   *  it (a tap on the text, a fold opened) hasn't: they are still taken where they asked to go. */
  readerLeft(since) {
    if (this.dragging || Math.max(this.lastMoveInput, this.lastMovedInput) > since) return true;
    return this.lastPick > since && this.lastUserInput > since;
  }

  /** Is the reader moving the view right now? While a thumb is held, and for `userIntentMs` after
   *  a wheel or a touch — which is a fling still travelling. Two things wait for them to rest: a
   *  placement on the tail (#165) and the sums taking a moved estimate (#194). A correction does
   *  not — the engine has written under the wheel on every scroll batch since #180, and trackpad
   *  momentum is delivered as wheel events, so the walk and the growing-tail scenarios (#194) are
   *  the evidence that a placement mid-fling neither stutters nor dies. That holds in Chrome. In
   *  WebKit the write made under a wheel is lost, so there the correction is absorbed as a glide's
   *  is (#s1131). What #132 step 3's deferral protected was a STALE position, and `P` carries its
   *  own offset now (see `place`). */
  readerOwnsPosition() {
    // #372, on a page with the glide (#s947): a glide is the reader moving the view, though no input
    // stands behind it (a fling, an iPad trackpad's momentum, #s1131), so what waits for them to rest
    // waits for it too.
    return this.inputOwnsPosition() || this.gliding();
  }

  /** The input half of `readerOwnsPosition`: a thumb held, or within `userIntentMs` of a wheel or
   *  a touch. The glide's own still test asks this one (`readerMoving`). */
  inputOwnsPosition() {
    return this.dragging || performance.now() - this.lastUserInput < this.userIntentMs;
  }

  /** #372: is the view gliding under a finger right now, so that a scroll write would not stick?
   *  The page knows; the engine writes as it always has unless told otherwise. On a page that asked
   *  for the engine's touch glide (#s947), the engine knows, and in WebKit a wheel glides too
   *  (#s1131, `wheelKeepsWrites`). */
  absorbCorrections() {
    return this.gliding();
  }

  /** #372: give back what `place` absorbed during a glide — the pad grows by the debt again and the
   *  placement writes the same shift to the offset, so nothing on screen moves. One transaction;
   *  the page calls it once the view is still, where a write sticks. The glide is over, so the
   *  heading the window kept its edge for goes too (`keepLeadingEdge`, #s961). */
  settleDebt() {
    this.glideEdge = null;
    if (!this.padDebt) return;
    this.transact("settle", { spontaneous: true, mutate: () => { this.padDebt = 0; } });
    this.lastContentTop = this.contentTop();
  }

  /** The reader just did something. Two marks, because they answer different questions: handler
   *  time is "how long since they touched anything" (a click that reshapes the page clears it,
   *  `readerReshaped`), and `lastInputStamp` is where the window opens in which a later scroll event,
   *  read by its OWN stamp, is the reader's (#156: a scroll handler that runs late still reads the
   *  move's time). Public, because a page can move the view on the reader's behalf where no input
   *  event of its own fires — the classic page's drag-select auto-scroll runs on a 16ms timer while
   *  the pointer rests in the band, and without this stamp the engine reads each of those scrolls as
   *  displacement and, while pinned, heals it straight back.
   *
   *  That window opens at the input's stamp or when the page heard it, whichever is later (#s1030),
   *  as the reader's other tests (`inputOwnsPosition`, so `confirmFollow`) already read the input.
   *  Behind a busy main thread an input is heard well after its stamp, and what it scrolls once heard
   *  (a key's own scroll, a page's handler) is stamped then: read from the input's own stamp, a touch
   *  heard more than 300ms late made a scroll up from the followed end that read as no move of the
   *  reader's, and it was healed back to the end once they rested. */
  markIntent(stamp, moves = true, stepGoesOn = false) {
    this.lastUserInput = performance.now();
    this.lastInputStamp = Math.max(stamp || 0, this.lastUserInput);
    if (moves) this.lastMoveInput = this.lastUserInput;
    // A wheel that leaves a smooth step alone (`stopFlight`, #s1411): the write travels on. Where a browser moves the
    // view for it all the same, that move leaves the write's path, and the time kept above says whose it is.
    if (stepGoesOn) return;
    // The reader touched something: whatever the engine last wrote, the next scroll event is theirs,
    // and a landing they asked for is theirs to leave (§4.10). Where it last put the offset stays its
    // belief, which that event is read against (`keepBelief`).
    this.keepBelief();
    this.forgetWrites();
    this.releaseHold();
  }

  /** Keep where the engine last put the offset as its belief while it forgets the write (#s524): the
   *  reader's next scroll is read against it, to know whether they moved up (`onScroll`,
   *  `confirmFollow`). A tail placement no scroll event reported (Chrome reports none for some
   *  writes, and a late or merged event says nothing) would otherwise leave the belief at the last
   *  event's offset, below which a move up from the new end reads as a move down. It counts only
   *  where the engine keeps no position (a follower): `topBelief` reads a kept position first. While
   *  a smooth write travels, it is where the write was last seen on its path, or where `stopFlight` ended it.
   *  And while the browser may still report an earlier instant write (#s568), the writes it may
   *  report are kept with the time they may come by (`echoAfterInput`): the input made the engine
   *  forget them, so `echoOf` no longer knows the echo, and read against the latest write it would be
   *  a move up the reader never made. A later call, with the writes already forgotten, keeps both. */
  keepBelief() {
    const wrote = this.wrote;
    const belief = wrote && typeof wrote === "object" ? wrote.last : this.topBelief();
    if (belief != null) this.topSeen = belief;
    if (wrote == null) return;
    const writes = this.recentWrites || [], latest = writes[writes.length - 1];
    this.echoAfterInput = typeof wrote === "number" && !this.latestHeard && latest && writes.length >= 2
      && Math.abs(latest.top - wrote) <= 1 && performance.now() - latest.at <= ECHO_MS
      ? { tops: writes.slice(0, -1).map(write => write.top), until: latest.at + ECHO_MS }
      : null;
  }

  /** Is `top`, read after the reader's input made the engine forget its writes, the browser still on
   *  its way to the latest of them by an earlier one (#s568's echo, kept by `keepBelief`)? As `echoOf`
   *  asks it: at an earlier write's offset, the event stamped and delivered within `ECHO_MS` of the
   *  latest write, never in a drag, and only until an event that is no echo comes (`onScroll`) or the
   *  engine writes again. A move up that lands anywhere else is the reader's. */
  echoesAfterInput(top, at = performance.now()) {
    const echo = this.echoAfterInput;
    if (!echo || this.dragging || at > echo.until || performance.now() > echo.until) return false;
    return echo.tops.some(t => Math.abs(top - t) <= 1);
  }

  /** A position a command set is held — placed again by every later transaction — until the
   *  reader moves: their own scroll, or any input. Released here, on THEIR signal, never on the
   *  offset (a spontaneous transaction between a wheel and the deferred update would refresh
   *  the offset the hold was read at and the next growth would undo the wheel). */
  releaseHold() {
    if (this.position && this.position.commanded) this.position.commanded = false;
  }

  /** A wheel meets a smooth write on its way (#s1411). The reader's own interrupts it, so it ends where it is. Chrome
   *  doesn't end it for them: its compositor goes on with the animation over their wheel, which then moved nothing, and
   *  the view ran on to the step's end. For a key that scrolls Chrome ends it itself. Under a wheel in WebKit a write is
   *  lost (#s1131), so there the step keeps its way, as it does under one that zooms (`ctrlKey`, as a trackpad's pinch
   *  comes); both are heard as before.
   *  Answers whether the step goes on under a wheel that asks the page for nothing, which then lets go of nothing
   *  (`markIntent`): without the engine's write the reader's own wheel after it would find no step to end. Such is one
   *  that goes as far sideways as up or down (a code block scrolled, and the first pixel of many a trackpad's swipe),
   *  one over what the frame doesn't scroll, where the page can tell (`glidesFrom`), and one of a flick made before the
   *  step was asked for (`oldWheel`).
   *  Ending it moves the view nowhere, so it is no write of `P` (framework I2). Where it stopped is what a follower's
   *  next move is read against (`keepBelief`). A step to the end took following as it was asked for (`command`):
   *  stopped short of the end it has none to keep, or the next growth would take the reader there after all.
   *  A finger that drags ends it in the same way (#s1415, `dragMeets`). */
  stopFlight(event) {
    const met = this.dragMeets(event);
    if (met) this.wrote = met;
    else {
      if (event.type !== "wheel") return false;
      const old = this.oldWheel(event);
      if (!this.inFlight() || this.wheelGlides || event.ctrlKey) return false;
      if (old || Math.abs(event.deltaY) <= Math.abs(event.deltaX || 0) || (this.glides && !this.glidesFrom(event.target))) return true;
    }
    this.wrote.last = this.frame.stopScroll();
    this.sent = null;
    this.trace("flight:stopped", { top: Math.round(this.wrote.last), to: Math.round(this.wrote.to) });
    if (this.following && this.endTop() - this.wrote.last > this.slacks.acquire) {
      this.following = false;
      this.followChanged();
      this.scheduleRemember();
    }
    return false;
  }

  /** The smooth write a finger ends as it drags (#s1415), or null. Chrome runs the animation on over a finger as over a
   *  wheel, and the finger's own move is lost. The finger's landing has made the engine forget the write by then
   *  (`markIntent`), as it does for a tap, so the write is kept here until the finger says what it asks: once, at the
   *  first move past the tremble (`gestureAsks`), so a gesture writes once at most. A finger laid down, one that goes
   *  sideways, one over what the frame doesn't scroll or a box that takes it, and a second finger leave the step alone.
   *  So does one that comes as the step has arrived.
   *  In WebKit a write under a finger is lost, so there nothing is done. The test is `wheelGlides`, WebKit's by its user
   *  agent, where the page asks for glides. It isn't `losesWrites`, which is true of every touch screen, Chrome's too. */
  dragMeets(event) {
    if (!this.glides || this.wheelGlides) return null;
    const { type, touches } = event;
    if (type === "keydown" || type === "wheel") this.met = null; // They may have ended it, or asked for another.
    else if (this.inFlight()) this.met = this.wrote;
    else if (type === "pointerdown") this.met = null; // Another finger, and no step on its way as it lands.
    if (touches && touches.length !== 1) this.drag = null;
    else if (type === "touchstart") this.drag = { x: touches[0].clientX, y: touches[0].clientY, box: false };
    const drag = this.drag, step = this.met;
    if (type !== "touchmove" || !drag) return null;
    const x = touches[0].clientX - drag.x, y = touches[0].clientY - drag.y;
    // Asked from the first move on, as in `pushedDown` (#s1433): the box may be at its end once the finger has said.
    drag.box ||= !!step && boxTakesPush(event.target, this.mount, y > 0);
    const asks = gestureAsks(x, Math.abs(y), FINGER_TREMBLE);
    if (!asks) return null;
    this.drag = this.met = null;
    if (!step || asks !== "down" || drag.box || this.dragging || !this.glidesFrom(event.target)) return null;
    return Math.abs(this.frame.scrollTop() - Math.min(step.to, this.furthestTop())) > 1 ? step : null;
  }

  /** Does this wheel go on with a run of wheels that began before the last step was asked for (#s1411)? A trackpad's
   *  momentum goes on for a second or so after the fingers lift. Its wheels would end a step the reader asked for in it,
   *  and nothing tells them from fresh ones but that they only slow down. So a run goes on until a pause
   *  (`WHEEL_RUN_MS`), a turn the other way, or a wheel both larger and more than twice as fast as the run's least since
   *  the step: larger alone, it may be several that a busy page gets as one, and faster alone, one that came early.
   *  Before the step the last wheel is what counts, as a flick gathers first. Up to `WHEEL_JITTER` px says nothing. */
  oldWheel(event) {
    const run = this.wheelRun, since = run ? event.timeStamp - run.last : NaN, dt = since > 8 ? since : 8;
    const way = Math.sign(event.deltaY), along = event.deltaY * (run && run.way || way), size = Math.max(0, along);
    if (since < WHEEL_RUN_MS && along >= -WHEEL_JITTER && (size <= run.size + WHEEL_JITTER || size <= 2 * run.pace * dt + WHEEL_JITTER)) {
      const old = run.began < this.stepAt;
      run.last = event.timeStamp;
      run.size = old ? Math.min(run.size, size) : size;
      run.pace = old ? Math.min(run.pace, size / dt) : size / dt;
      run.way = run.way || way;
    } else this.wheelRun = { began: event.timeStamp, last: event.timeStamp, way, size, pace: size / dt };
    return this.wheelRun.began < this.stepAt;
  }

  /** Is a smooth write still travelling? */
  inFlight() {
    return this.wrote != null && typeof this.wrote === "object";
  }

  /** Confirm `following` against the offset before a transaction acts on it (#213).
   *
   *  Follow is released in the SCROLL handler, so between the reader's wheel and the browser
   *  delivering that event the engine still believes they are at the tail — and places there.
   *  Measured at the wheel's own clock, the handover is bimodal: 6, 4, 1018, 1019, 939, 7 ms. The
   *  engine is never late; the event is, and under load it can be most of a second. Anything that
   *  transacts inside that window puts the reader back at the bottom, and by the time the event
   *  arrives the gap is 0, so it classifies as "already following" and the scroll they made is
   *  never seen at all. The owner settled the rule: check the offset, not only the flag.
   *
   *  The test is the ENGINE'S BELIEF, not the gap — a gap alone would unfollow on every growth,
   *  which adds content below without moving the offset. An offset that is not where the engine
   *  left it was moved by someone else. It is then classified as the late event will be, only
   *  sooner, on the handler's clock where the scroll handler reads the event's: inside the intent
   *  window the two read the same.
   *
   *  But only while the reader is moving the view (`readerOwnsPosition`: input within the intent
   *  window, a held thumb, a touch glide; #s481). Otherwise the move may be the browser's: it clamps
   *  the offset when the content shrinks, and the clamp lands at the bottom of the layout it
   *  happened in, which need not be the layout the transaction reads. On an iPad the list's fold
   *  took the phone reader's foot pad a layout before the transcript's box shrank, the offset
   *  clamped 150px above the end that followed, and a follower read as the reader leaving the end
   *  was left 191px above it. Nor can the order of input and transactions tell: a scroll the
   *  browser animates, or one whose event is late, lands after transactions that ran since the
   *  input. The late event can tell, since its stamp is the move's (measured in Chrome: an event
   *  delivered 32ms late carried the time of the offset change), so the transaction leaves follow
   *  as it is and the tail waits for it (`unheard`, `placeAfter`): the scroll handler classifies it
   *  as it classifies any, the reader's move dropping follow and the browser's healed to the end. */
  confirmFollow(top) {
    if (!this.following || this.dragging || this.inFlight()) return;
    const belief = this.topBelief();
    if (belief == null || Math.abs(top - belief) <= 1) return;
    const gap = this.gapToBottom();
    if (!this.readerOwnsPosition()) {
      if (!this.unheard) this.unheard = { at: performance.now() };
      this.trace("follow:unheard", { verdict: "wait", belief, pinch: this.pinching, top: Math.round(top), gap: Math.round(gap) });
      return;
    }
    // A transaction can meet the rubber band's spring-back before its event does (a turn that landed
    // under the finger renders as the band settles): no move of the reader's here either (#s524), and
    // it keeps following whatever the gap (#s631). A pinch's move is judged within the hold, as the
    // scroll handler judges it (`onScroll`, #s995): a fast zoom out at the end that a transaction met
    // first read as a move up 43px short of the end and let go (#s1028).
    const spring = this.springsBack(top);
    const verdict = spring ? "none" : classifyScroll(true, true, gap, this.slacks.acquire, this.slacks.hold, this.slacks.heal, top < belief && !this.echoesAfterInput(top) && !this.pinching);
    this.trace("follow:unheard", { verdict, belief, spring, pinch: this.pinching, top: Math.round(top), gap: Math.round(gap) });
    if (verdict !== "unfollow") return;
    this.following = false;
    this.followChanged();
  }

  /** The anchor of a reader who has scrolled down past the record `P` names since it was read
   *  (#s1369): the record at the edge of what they see, where it stood then, less what they moved
   *  (`drift`); null where `P`'s own still holds them. `P` is read again in a task after a scroll event,
   *  so a size report can come before that, by a frame, and by many on a busy page. Held by the record
   *  they left, the reader was moved by whatever grew between it and them: the row that had just gone
   *  out of view, by its whole growth. Where the records stood was read with `P` (`noteAfter`), so what
   *  has grown since is in none of it, and what the page showed grown already is, told of or not. It was
   *  worked out from the boxes after the measure and what the sums had changed by: a growth that an
   *  update had put right before the report told of it was in the page and not yet in the sums, and was
   *  put right again, by its whole height (the review of 13143b16). The boxes say who is passed, not the
   *  sums, which count a record's margins: a reader in the gap under a record was still on it. `drift` is
   *  0 for a held landing, a smooth write on its way and a view shown again (`transact`), so none of
   *  them passes anything. */
  passedAnchor(position, drift) {
    if (!position || !position.after || !(drift > 0) || this.relaidSince(position)) return null;
    const top = (position.itemTop == null ? position.top : position.itemTop) - drift, edge = this.band() + 1;
    // As `captureDomAnchor` picks it: the first one that ends more than a pixel below the band.
    const on = position.after.find(row => !this.skipAt(row.index) && top + row.top + row.height > edge);
    if (!on || on.index === position.index || this.placeholderAt(on.index)) return null;
    const anchor = { source: "anchor", key: on.key, index: on.index, top: top + on.top, height: on.height, block: null, blockTop: 0, blockHeight: 0, at: position.at + drift, width: position.width, seen: position.seen, fallback: null };
    // A note is no box: the record may have gone from the page since, or its index names another.
    return this.anchorResolves(anchor) ? anchor : null;
  }

  /** Is a move up to `top` the rubber band springing back (#s524)? While a stretch past the end lasts
   *  (`springEnd`), a move that stays at or below its lowest end is: the band rises to that end and
   *  no further. One test for the scroll handler and a transaction that meets the move first. A
   *  follower stays one through it whatever the gap (#s631): the gap grew only because records
   *  landed under the finger, whose tail placement waits for the touch to end (#372), and the band
   *  moving toward the end it knew is not the reader leaving. Only a move above that end is, and one
   *  below the furthest the band reached by more than the hold (`springPeak`): that finger is
   *  reading into what landed, as a reader who never pulled past the end would be. */
  springsBack(top) {
    return this.springEnd != null && top >= this.springEnd - 0.5 && top <= this.springPeak + this.slacks.hold;
  }

  /** The offset as it is, taken as the engine's belief, with nothing left waiting on an event about
   *  it: for where no write of the engine's says where the offset is and no event is coming that
   *  will (a model emptied, a wait for a late event lapsed). */
  knowOffset() {
    this.forgetWrites();
    this.unheard = null;
    this.topSeen = this.frame.scrollTop();
  }

  /** Forget what the engine wrote: an event that was not its own, the reader's input, a drag, a hide.
   *  Nothing written before then can be echoed after it (#s568). */
  forgetWrites() {
    this.wrote = null;
    this.recentWrites = [];
    this.clampedFrom = null;
  }

  /** Take `top` as an offset the engine wrote, so the scroll event reporting it is heard as its own
   *  (`ownScroll`): a clamp a relayout made that the transaction kept (#s1004, `transact`). `from` is
   *  where the offset stood before the clamp, which iOS may report once more (#s1013, `clampEcho`). */
  ownOffset(top, from = null) {
    const now = performance.now();
    this.wrote = top;
    this.recentWrites = [{ top, at: now }];
    this.latestHeard = false;
    this.clampedFrom = from != null && Math.abs(from - top) > 1 ? { top: from, at: now } : null;
  }

  /** The page wrote into the mounted window outside a transaction (a search's marks), with the offset
   *  at `top` before it. Where the browser moved the offset up meanwhile, it is put back, and the write
   *  is the engine's own (#s1244). On an iPhone, marking a run's badges at the end left the page a line
   *  shorter for one layout: the offset was clamped onto that end, and the page was back at its height
   *  at once. No height differs after it, so no observer hears of it, and the clamp's event reads as the
   *  reader's. Nothing is written where nothing moved, where the page is really shorter (the clamp
   *  stands), under a finger or a glide, or while a smooth write travels. */
  keepOffset(top) {
    if (this.transacting || this.dragging || this.gliding() || this.inFlight() || !this.laidOut()) return;
    const now = this.frame.scrollTop();
    if (!this.count || top - now <= 1 || this.furthestTop() - now <= 1) return;
    // The offset now is the clamp's, no echo for `readTop` to take a write in place of: a letter typed
    // within `ECHO_MS` of the last clamps the page onto the same offset again.
    this.forgetWrites();
    this.place(this.modelAt(top));
    // iOS may report the clamp once more (#s1013).
    this.clampedFrom = { top: now, at: performance.now() };
    this.trace("unclamped", { from: Math.round(now), top: Math.round(this.wrote) });
  }

  /** The engine's latest instant write while no scroll event has reported it, with the writes before
   *  it and a clamp's offset that go with it, for `keepUnheardWrite` (#s1081). Null for a write
   *  already heard, which no event is coming for (a smooth one's arrival included), and for a smooth
   *  one still travelling, which the stamp stops. Null too while the box has been hidden: the first
   *  transaction with it back forgets the writes, the move the hide took being over (`transact`), and
   *  clears `wasHidden` before the command's `after` could tell, so it is read here, before the
   *  transaction. A command queued behind that return reads it too and keeps nothing, as before
   *  #s1081. */
  unheardWrite() {
    if (typeof this.wrote !== "number" || this.latestHeard || this.wasHidden) return null;
    return { wrote: this.wrote, writes: this.recentWrites.slice(), clampedFrom: this.clampedFrom };
  }

  /** A command the page stamped (`intent`) forgot the engine's writes, as the reader's input does;
   *  where it then wrote nothing and the offset is still at the write no event had reported, that
   *  write is kept, so its event is heard as the engine's own (#s1081). An app shell opened at a link
   *  while following placed the tail, the link landed in the same task and found the view already
   *  there, and the tail's event, read as the reader's at the true end inside the stamp's window,
   *  took the pin the link had dropped: the next turn carried the linked row off the top. Only the
   *  stamp of a command: the reader's own input still makes the next event theirs, and a command
   *  that wrote, or an offset since moved, keeps what the stamp forgot. */
  keepUnheardWrite(kept) {
    if (this.wrote != null || !this.laidOut() || Math.abs(this.frame.scrollTop() - kept.wrote) > 1) return;
    this.wrote = kept.wrote;
    this.recentWrites = kept.writes;
    this.latestHeard = false;
    this.clampedFrom = kept.clampedFrom;
    // `echoOf` knows the writes again, so the echo the stamp kept for after it goes.
    this.echoAfterInput = null;
    this.trace("kept", { top: Math.round(kept.wrote) });
  }

  /** Is `top` iOS reporting the offset from before a clamp the engine took as its own (`ownOffset`,
   *  #s1013)? A tap on a block's A− near the end shrank the page, the browser clamped the offset onto
   *  the end, and the engine heard the clamp's event as its own; then Safari sent one more event, 16ms
   *  later, reading the offset from before the clamp, 16px past the new end, as the page sprang back,
   *  and the next one was at the clamp again (the iPhone walk's traces, 5 of 5). Read as the reader's
   *  inside the tap's input window, that event acquired the end. Only at that offset, within `ECHO_MS`
   *  of the clamp on the event's stamp and on the handler's clock, and never in a drag. Any input
   *  since forgets it (`markIntent`), and so does an event that is no echo (`onScroll`): a reader who
   *  scrolls or pulls past the end is heard as before. */
  clampEcho(top, at = performance.now()) {
    const clamp = this.clampedFrom;
    // Only against an instant write, as `echoOf`: `readTop` takes the write in the echo's place
    // (#s1020).
    if (!clamp || typeof this.wrote !== "number" || this.dragging) return false;
    if (at - clamp.at > ECHO_MS || performance.now() - clamp.at > ECHO_MS) return false;
    return Math.abs(top - clamp.top) <= 1;
  }

  /** Is `top` the browser still on its way to the engine's latest instant write, by an earlier one
   *  (#s568, `ECHO_MS`)? Only while that write is what the engine believes, no scroll event has
   *  reported it, it was made under `ECHO_MS` before `at` (an event's own stamp, or now), and `top` is
   *  one of the writes before it. The layout is at the echoed offset too (the anchor the export's
   *  stray update re-read was the one a layout 403px higher shows), so what is read on screen while
   *  it lasts, and the window chosen from the offset, are moved to the latest write (`readTop`). */
  echoOf(top, at = performance.now()) {
    if (typeof this.wrote !== "number" || this.latestHeard || this.dragging) return false;
    const writes = this.recentWrites;
    const latest = writes[writes.length - 1];
    if (!latest || writes.length < 2 || Math.abs(latest.top - this.wrote) > 1) return false;
    // Both the event's own stamp and now: an event stamped in time but delivered late is no echo either.
    if (at - latest.at > ECHO_MS || performance.now() - latest.at > ECHO_MS || Math.abs(top - latest.top) <= 1) return false;
    return writes.slice(0, -1).some(write => Math.abs(top - write.top) <= 1);
  }

  /** The offset as the reader's position counts it: the engine's latest instant write while the
   *  browser echoes an earlier one (#s568) or the offset from before a clamp it took as its own
   *  (#s1013), else the offset as it is. */
  readTop() {
    const top = this.frame.scrollTop();
    return this.echoOf(top) || this.clampEcho(top) ? this.wrote : top;
  }

  /** Is a scroll event at `top` the engine's own? An instant write is one offset; a smooth one is
   *  the path from where it started to where it goes, walked monotonically — an event that leaves
   *  the path, or moves away from `to`, is the reader's (`stopFlight` ends the animation on their
   *  wheel, #s1411, and their finger's drag, #s1415, the browser on their key) and ends the range. Arriving collapses the range to the offset and does what an
   *  instant placement's transaction already did: the window around it, and the memory. */
  ownScroll(top) {
    const wrote = this.wrote;
    if (wrote == null) return false;
    if (typeof wrote === "number") {
      if (Math.abs(top - wrote) > 1) return false;
      this.latestHeard = true;
      this.cut = null;
      return true;
    }
    const onPath = this.walks(wrote, top);
    if (!onPath) { this.forgetWrites(); return false; }
    if (Math.abs(top - wrote.to) <= 1) {
      this.wrote = wrote.to;
      this.trace("arrived", { top: Math.round(top) });
      // This event reported it: none is coming for a stamp to keep (`unheardWrite`, #s1081).
      this.latestHeard = true;
      if (!this.viewportMounted()) this.updateWindow();
      this.scheduleRemember();
      // The window is where it will stay now (#209): the spies a transaction could not repaint
      // while this write travelled get their turn.
      this.afterTransaction();
      this.awaitTopRows();
    }
    return true;
  }

  /** Is `top` on the way of the smooth `write`, no further back than it was last seen? Notes that it was seen there. The
   *  browser is done with one that has arrived, or that left its way. */
  walks(write, top) {
    // Sent on from another step, its way begins where that one's last frame leaves the view: the first event tells of it, and
    // may stand past the new place, or on the other side of where the write was made (#s1465).
    const by = (top - write.from) * Math.sign(write.over);
    if (by > 0 && by <= Math.abs(write.over) + 1 && this.drawsAhead()) write.from = write.last = top;
    write.over = 0;
    const on = write.to >= write.from ? top >= write.last - 1 && top <= write.to + 1 : top <= write.last + 1 && top >= write.to - 1;
    if (on) write.last = top;
    if (this.sent === write && (!on || Math.abs(top - write.to) <= 1)) this.sent = null;
    return on;
  }

  /** Is a scroll event at `top` the last of a smooth step that an instant write has just ended (#s1455)? Chrome's
   *  compositor draws the animation, and the frame it has drawn by the time the write reaches it is added to the write:
   *  the one event that comes stands a few px past the place, 3 to 260 measured, the way the step was going. It was taken
   *  for the reader's own scroll, and the reader was left there. The write says all there is to know: no event has told
   *  of it yet, no input has come since (`markIntent` forgets the write), and the event is no further from it than what
   *  the step had left. In WebKit a flick that coasts sends events of its own, and a write on one stops it, so there
   *  nothing is done (`dragMeets` has the test). */
  runsOver(top) {
    const cut = this.cut;
    if (!cut || this.wrote !== cut.top || !this.drawsAhead()) return false;
    const by = (top - cut.top) * Math.sign(cut.left);
    return by > 0 && by <= Math.abs(cut.left) + 1;
  }

  /** May a frame of a step that a write has just ended or sent on still come, with nobody else moving the view (`runsOver`)? */
  drawsAhead() { return this.glides && !this.wheelGlides && !this.dragging; }

  /** How far the smooth step had to go whose next frame no event has told of yet, 0 with none. */
  unspent() {
    if (this.sent) return this.sent.over || this.sent.to - this.sent.last;
    return this.cut ? this.cut.left : 0;
  }

  /** Something around the mounted window changed size. Only a change in where the content BEGINS
   *  is a displacement — the pads move the content's END, and those are the engine's own writes —
   *  so this is a cheap no-op on everything except the case it is for. Following: the tail moved
   *  away and is converged back on. Reading: what they are looking at moved down by the growth
   *  above it, and the anchor puts it back. */
  displaced() {
    // Hidden, the content's top reads 0; the last one seen stands until the box comes back (`laidOut`).
    if (!this.laidOut()) return;
    const top = this.contentTop();
    if (this.lastContentTop !== null && Math.abs(top - this.lastContentTop) < 0.5) return;
    const first = this.lastContentTop === null;
    this.lastContentTop = top;
    if (first || !this.count) return;
    if (this.following && this.gapToBottom() <= 1) return;
    this.transact("displaced", { spontaneous: true });
  }

  /** Something is waiting for the reader to rest (framework §4.2, I8): arm the one timer for the
   *  rest of the intent window. Wheel and trackpad gestures end without an event — a fling is a
   *  sequence of scroll events with no input behind them — so time since the last input is the
   *  only signal there is, stated once, here. */
  defer(what) {
    if (what === "tail") this.pendingTail = true;
    else this.estimatesPending = true;
    this.armRest();
  }

  armRest() {
    // The rest timer re-arms from the last input, which a glide has none of: during a glide (#s947,
    // a wheel's in WebKit, #s1131) it would spin. `whenStill` runs `rest` when the glide ends instead.
    if (this.gliding()) return;
    clearTimeout(this.restTimer);
    const wait = Math.max(0, this.userIntentMs - (performance.now() - this.lastUserInput)) + 1;
    this.restTimer = setTimeout(() => this.rest(), wait);
  }

  /** The reader has come to rest: what waited runs, in order — the sums take the moved estimate
   *  first (#194, with `P` held across the shift and the window settled around it), then the tail
   *  is converged on if they are still following (#165). Nothing here is a correction from before
   *  they moved (#138): each is a transaction that reads where they are NOW. */
  rest() {
    if (this.dragging) return; // `endDrag` re-arms
    if (this.readerOwnsPosition()) { this.armRest(); return; }
    // A move a transaction met unheard: its event decides first (`confirmFollow`), and the rest
    // timer waits for it, bounded in case it never comes. Estimates waiting on the timer wait too.
    if (this.unheard && this.following) {
      const wait = UNHEARD_MS - (performance.now() - this.unheard.at);
      if (wait > 0) { clearTimeout(this.restTimer); this.restTimer = setTimeout(() => this.rest(), wait + 1); return; }
      this.trace("unheard:lapsed", {});
      // The event never came: the offset is what the engine knows now. Kept at the old belief, the
      // converge below read the same move as unheard again and waited again, every two seconds, for
      // as long as no event came (the review of 68a629b3).
      this.knowOffset();
    }
    this.unheard = null;
    // At rest, a stretch past the end is over: its spring-back is done, and a tail placement that
    // finds nothing to write leaves no old end behind (#s524). After the unheard wait, whose event
    // may be the spring-back's last.
    this.springEnd = this.springPeak = null;
    if (!this.pendingTail && !this.estimatesPending) return;
    this.trace("rest", { tail: this.pendingTail, estimates: this.estimatesPending });
    if (this.estimatesPending) {
      this.estimatesPending = false;
      // The mounted heights first (#s269): this runs on a timer, and a size change the observer has
      // not delivered yet — it delivers only in a frame, and a headless tab draws lazily — is in the
      // DOM but not the sums. The anchor's placement reads its rect and holds the reader, but the
      // window was then judged by sums that lacked the growth, re-mounted around the raw offset and
      // lost the anchor (measured: a block above a landed turn grew 2500px at t=843, the first
      // frame came at 1078, the rest ran at 1040).
      this.transact("estimates", { mutate: () => { this.measureMounted(); this.applyLate(); }, range: p0 => this.rangeFor(p0) });
    }
    if (this.pendingTail) {
      this.pendingTail = false;
      this.convergeBottom();
    }
  }

  applyLate() {
    if (!this.transacting) this.violation("I4", {});
    if (!this.applyEstimates()) return;
    this.trace("estimates:applied", { estimate: this.count ? Math.round(this.estimateAt(0)) : null, late: true });
  }

  /** A widening leaves a reader on the page's end (#s1387). A finger on the glass then starts anew from where
   *  it is: how it got there was no push at this end. */
  leaveOnEnd() {
    if (this.leftOnEnd) return;
    this.leftOnEnd = true;
    this.push = this.finger && { from: this.finger, over: false };
  }

  /** A reader left on the page's end by a widening (#s1387, `leftOnEnd`) can go no further down: a push that way moves
   *  no offset, so no scroll event says it, and `onScroll` never hears them ask for the end. The input itself says it.
   *  Without this, one who scrolled down onto the end in the very frame of the widening, which takes nothing there,
   *  could push at the end for as long as they liked and never follow. Only there, and only by a push that would move
   *  what the frame scrolls (`glidesFrom`, where the page can tell, and `pushedDown`), so no key either with the
   *  focus in a box that takes it (`boxTakesPush`). */
  takeEnd(event) {
    if (this.following || this.dragging || this.pinching || !this.leftOnEnd) return;
    if (event.type === "keydown" ? !keyPushesDown(event) || boxTakesPush(event.target, this.mount) : (this.glides && !this.glidesFrom(event.target)) || !this.pushedDown(event)) return;
    if (!this.laidOut() || this.furthestTop() - this.frame.scrollTop() > this.slacks.acquire) return;
    this.trace("follow:pushed", { input: event.type });
    this.leftOnEnd = false;
    this.following = true;
    this.followChanged();
    this.scheduleRemember();
  }

  /** Has the reader's wheel or finger pushed the page down (#s1387)? The gesture is asked, not one event of it: a
   *  sideways flick begins and ends with a pixel down, and a flick through a box that scrolls goes on past the box's
   *  end, where the reader asked for the text in it and not for the page's end. So what a gesture does first decides
   *  it. One that goes sideways or up, or that a box takes (`boxTakesPush`), is no push until the next: another finger,
   *  or a wheel after a pause (`WHEEL_GESTURE_MS`). The box is asked at every event until the gesture has said what it
   *  asks, as its first pixels may bring the box to its end (#s1433). A wheel that zooms (`ctrlKey`, as a trackpad's
   *  pinch comes) is none at all. */
  pushedDown(event) {
    const wheel = event.type === "wheel";
    if (wheel ? event.ctrlKey : event.type !== "touchmove" || !event.touches || event.touches.length !== 1 || !this.push || !this.push.from) return false;
    if (wheel && !(this.push && event.timeStamp - this.push.at < WHEEL_GESTURE_MS)) this.push = { x: 0, y: 0, over: false };
    const push = this.push;
    if (wheel) {
      push.at = event.timeStamp;
      push.x += event.deltaX || 0;
      push.y += event.deltaY;
    }
    if (push.over) return false;
    push.box ||= boxTakesPush(event.target, this.mount);
    const asks = wheel ? gestureAsks(push.x, push.y, WHEEL_TREMBLE) : gestureAsks(event.touches[0].clientX - push.from.x, push.from.y - event.touches[0].clientY, FINGER_TREMBLE);
    if (asks === "down" && !push.box) return true;
    push.over = !!asks;
    return false;
  }

  beginDrag() {
    if (this.dragging) return;
    this.dragging = true;
    this.dragStarted = Math.round(performance.now());
    this.keepBelief();
    this.position = null;
    this.forgetWrites();
    this.unheard = null;
    this.lastUserInput = this.lastMoveInput = performance.now();
  }

  endDrag() {
    if (!this.dragging) return;
    this.dragging = false;
    // The model's own reset (#132 step 3, framework I14): the offset the drag left names a record,
    // that record is mounted first, and `P` is re-read there — rather than correcting toward a
    // position from before the drag, which is a place the reader deliberately left.
    this.updateWindow();
    this.scheduleRemember();
    if (this.pendingTail || this.estimatesPending) this.armRest();
    // The history: one entry for the whole drag, dated from where it began.
    const released = Math.round(performance.now());
    this.record("actions", { kind: "drag", t: this.dragStarted, until: released, ms: released - this.dragStarted });
  }

  /** Heights from `itemHeight` (rule 8) — the same function the classic page measures with. A
   *  mutation step of the transaction that runs it (the observer's own, or a mount): it moves the
   *  sums and the pads, and the transaction places `P` after it. The sums do not have to be exact
   *  for that: the placement reads the item's own rect. */
  measureMounted() {
    // Hidden, an item reads as its margins alone (`laidOut`).
    if (!this.laidOut()) return false;
    let changed = false;
    // What changed, for the trace (#192): the first eight [index, from, to] — which record moved
    // the sums is the whole question when a reader is displaced under growth.
    const changes = this.tracing ? [] : null;
    for (const child of this.mount.children) {
      const index = Number(child.dataset.unitIndex);
      // A placeholder is sized, never measured (`placeholderAt`): its height is the sums' own, and
      // what it would teach is the shape of a stand-in, not of the content it stands for.
      if (this.placeholderAt(index)) continue;
      const height = itemHeight(child);
      if (this.losesWrites && index >= 0 && index < this.count) this.measuredNow.add(this.identityAt(index));
      if (index >= 0 && index < this.count && heightChanged(this.heightOf(index), height, 1, 0.5)) {
        if (changes && changes.length < 8) changes.push([index, Math.round(this.heightOf(index)), Math.round(height), this.heightFor(index) ? "measured" : "estimate"]);
        this.learn(index, height);
        this.setHeight(index, height);
        changed = true;
      }
    }
    if (!changed) return false;
    // The mean may have moved. It reaches the sums only while the reader is at rest (#194).
    this.settleEstimates();
    this.rebuildPrefix();
    this.updatePads();
    this.trace("measured", { estimate: this.count ? Math.round(this.estimateAt(0)) : null, live: this.count ? Math.round(this.liveEstimateAt(0)) : null, changes });
    return true;
  }

  /* ── the estimator (framework §1.3, §4.4) ──
   * One running mean per KIND of record, seeded by the page's floor for that kind, and one share
   * per identity so a record measured again replaces what it taught rather than adding to it
   * (I5). The page says what kind a record is and what a kind's floor is; everything the mean
   * does — learn, forget, apply, scale, reset — happens here, once, for both pages (#196 stage 3;
   * before it each page kept its own share bookkeeping around the shared `HeightGuess`). */

  /** The estimator kind of record `index`. A page with more than one kind overrides it (the app
   *  shell: a prompt card, an assistant note and a process group are three populations with three
   *  shapes, and one mean over all of them would be wrong about each); an unknown kind falls back
   *  to the default. */
  kindOf() { return this.defaultKind; }

  /** Is item `index` a stand-in for content that has not arrived (design/slow-links.md §6.2)? A
   *  placeholder is SIZED, never measured: the engine draws it at its height in the sums — what was
   *  measured of it once, or the applied estimate for its kind — so mounting one corrects nothing,
   *  and it never teaches the estimator, whose means describe real content (a tail-first open's
   *  pending card used to teach the process mean, #s277). None by default. */
  placeholderAt() { return false; }

  /** Whether an item, mounted, shows a head that `j` and `k` stop at (`stepBeyond`, #s1456). The page's own to say. */
  hasHead() { return false; }

  /** Every mounted placeholder at its height in the sums, margins included (`itemHeight` counts
   *  them, and the neighbour stamps add some): its border box set, what the margins add read, and
   *  that taken back — after a mount, and wherever the applied estimate moves (both inside a
   *  transaction, before the placement). */
  fitPlaceholders(only = null) {
    // All the writes, then all the reads, then the corrections: interleaved, each placeholder forced
    // a layout of its own (a fling into the head mounts dozens). A margin depends on the neighbour
    // stamps, never on the height, so it is read once against the new heights.
    const fits = [];
    for (const child of only || this.mount.children) {
      const index = Number(child.dataset.unitIndex);
      if (!(index >= 0 && index < this.count && this.placeholderAt(index))) continue;
      const want = this.heightOf(index);
      child.style.boxSizing = "border-box";
      child.style.height = `${want}px`;
      fits.push([child, want]);
    }
    // Hidden, a placeholder reads as its margins alone (`laidOut`): it keeps the height the sums give
    // it, and the first transaction with the box back fits every mounted one again (`cameBack`).
    if (!this.laidOut()) return;
    const margins = fits.map(([child, want]) => itemHeight(child) - want);
    fits.forEach(([child, want], k) => { if (Math.abs(margins[k]) > 0.25) child.style.height = `${Math.max(0, want - margins[k])}px`; });
  }

  /** Record `index` in the PAGE's vocabulary, for the history (design/viewport-history.md §3): its
   *  kind there, its turn, and the record range the engine's item covers — the shell's process
   *  unit spans records, and `kinds` then lists theirs. The default is the estimator's kind, no
   *  turn, one record. */
  describeAt(index) { return { kind: this.kindOf(index), turn: null, from: index, to: index }; }
  kindFor(index) {
    const kind = this.kindOf(index);
    return this.guesses.has(kind) ? kind : this.defaultKind;
  }
  guessFor(index) { return this.guesses.get(this.kindFor(index)); }
  /** An item's height before it has been measured: the APPLIED estimate, which moves only through
   *  `applyEstimates` (#194). UNDER, never over (rule 5): guess high and the page SHRINKS when the
   *  truth arrives, and a shrink above the viewport is a jump unless the position catches it. */
  estimateAt(index) { return this.guessFor(index).estimate(); }
  /** The live mean, for the trace only. */
  liveEstimateAt(index) { return this.guessFor(index).value(); }
  /** Take the live means into what the sums read; true when any moved. Called from
   *  `settleEstimates`, in the measure when the reader is at rest, and from `applyLate`, in the
   *  estimates transaction: the one of the task after a size report (`applyAfterReport`, #s1345),
   *  or the one once they rest (#194). */
  applyEstimates() {
    let moved = false;
    for (const guess of this.guesses.values()) if (guess.apply()) moved = true;
    // A mounted placeholder is drawn at the applied estimate: it follows it here, inside the
    // transaction that moved it, or the DOM and the sums would disagree until it is redrawn
    // (design/slow-links.md §6.2; a mount whose range did not change redraws nothing).
    if (moved) this.fitPlaceholders();
    return moved;
  }
  /** One measured height teaches the record's kind, replacing the share the SAME record taught
   *  before (a record measured at every size as it streams in counts once, at its latest height);
   *  a record whose kind changed takes its old share back from the old kind first. */
  learn(index, height) {
    const key = this.identityAt(index);
    const kind = this.kindFor(index);
    const prior = this.shares.get(key);
    let previous = 0;
    if (prior && prior.kind !== kind) { this.guesses.get(prior.kind).forget(prior.share); this.countShare(prior.kind, prior.share, 0); }
    else if (prior) previous = prior.share;
    const share = this.guesses.get(kind).learn(height, previous);
    this.shares.set(key, { kind, share });
    this.countShare(kind, prior && prior.kind === kind ? prior.share : 0, share);
  }
  /** The per-kind count of non-zero shares follows every change of one share (I5, §4.12). */
  countShare(kind, before, after) {
    const delta = (after ? 1 : 0) - (before ? 1 : 0);
    if (delta) this.shareCounts.set(kind, (this.shareCounts.get(kind) || 0) + delta);
  }
  /** A record that is gone takes back what it taught (#194). */
  forget(key) {
    if (this.measuredNow) this.measuredNow.delete(key);
    const prior = this.shares.get(key);
    if (!prior) return;
    this.guesses.get(prior.kind).forget(prior.share);
    this.countShare(prior.kind, prior.share, 0);
    this.shares.delete(key);
  }
  /** The records from `index` on are about to be dropped or rewritten (a rewritten tail, #165):
   *  called BEFORE the page truncates them, while their identities can still be read. */
  forgetFrom(index) {
    for (let i = index; i < this.count; i++) this.forget(this.identityAt(i));
  }
  /** Nothing learned applies any more: a layout change with no ratio to apply (`remeasure`). */
  resetGuesses() {
    if (this.measuredNow) this.measuredNow.clear();
    this.shares.clear();
    this.shareCounts.clear();
    for (const guess of this.guesses.values()) guess.reset();
  }
  /** A width change re-guesses what has been LEARNED by the ratio the measured heights are scaled
   *  by (#132 step 4, #184): left alone, every unmeasured record would carry a height from the old
   *  measure, the staleness the scaling fixes for the measured ones. The shares scale with the
   *  means so a later re-measure withdraws the right amount. */
  scaleGuesses(ratio) {
    if (this.measuredNow) this.measuredNow.clear();
    for (const guess of this.guesses.values()) guess.scale(ratio);
    for (const [key, prior] of this.shares) this.shares.set(key, { kind: prior.kind, share: prior.share * ratio });
  }

  /** Take a moved mean into the sums now, or hold it until the reader rests (#194).
   *
   *  The sums are built from every record's height, and for a never-measured record that is the
   *  estimate — so a change to the estimate is a change to every one of them at once. Above a
   *  reader who opened at the tail that is thousands of records, and the page above them moves
   *  by thousands of pixels: measured on the owner's session, a mean that moved by a fraction of
   *  a pixel across 8,500 records shifted the page 7.8k px. At rest the placement hides it (the
   *  scrollbar jumps, the content does not). Under the wheel the shift itself waits (framework I8)
   *  — not the write, which is never deferred, but the change to the sums: from the measure that
   *  moved the mean when no hand is on the wheel, else as a transaction of its own once the intent
   *  window has passed, with `P` held across the shift and the window settled around it.
   *
   *  Inside a size report it waits too, for the next task (#s1345). It moves the pads, and so the
   *  height of the content, which two observers watch: Safari reads every watched size before it
   *  reports any, so theirs was out of date by the time their round was over, and the window heard a
   *  "ResizeObserver loop" error, which a host page takes for a fault of its own. Chrome reads each
   *  size as its turn comes, and this observer's came first. What the reader sees moves in the report's
   *  own frame as before (#132): a measured item that is mounted is in no pad. */
  settleEstimates() {
    if (this.readerOwnsPosition()) {
      if (!this.estimatesPending) this.trace("estimates:pending", {});
      this.defer("estimates");
      return false;
    }
    if (this.reporting) {
      if (!this.afterReport && this.estimatesMoved()) this.afterReport = setTimeout(() => this.applyAfterReport(), 0);
      return false;
    }
    this.estimatesPending = false;
    const applied = this.applyEstimates();
    if (applied) this.trace("estimates:applied", { estimate: this.count ? Math.round(this.estimateAt(0)) : null, late: false });
    return applied;
  }

  /** #s1351: a correction absorbed inside a size report leaves the content as high as the browser read
   *  it. A row above the view that grows in a glide makes the content higher, and the top pad gives
   *  that up in the same frame, or the reader would see one frame moved (#132). The content was then
   *  lower than the height just read, and the window heard the "ResizeObserver loop" error
   *  `settleEstimates` tells of. So the bottom pad takes what the top one gives until the next task,
   *  where the content may change its height. It is out of sight: nothing the reader sees waits for it.
   *  Every watcher of the content is served, the page's own and a host's, which the engine could not
   *  stop. A row that shrinks takes from the bottom pad, as much as it has: beside the session's end
   *  it may lack it, and the error comes as before. */
  holdHeight(by) {
    this.padHeld += by;
    if (!this.afterReport) this.afterReport = setTimeout(() => this.applyAfterReport(), 0);
  }

  /** The bottom pad gives back what it held (`holdHeight`): in the next task, or on the next scroll
   *  event where that comes first (#s1367). Behind a busy page the task can come many frames late, and
   *  a glide that reached the end meanwhile ran on into the held room, past the last record, and stopped
   *  short of the end once it was gone, not following. */
  giveBackHeight() {
    if (!this.padHeld) return;
    this.padHeld = 0;
    this.updatePads();
  }

  /** Does a kind's live mean differ from the estimate the sums read? */
  estimatesMoved() {
    return [...this.guesses.values()].some(guess => guess.value() !== guess.estimate());
  }

  /** What a size report left for the next task: the height the bottom pad held (`holdHeight`), given
   *  back whatever the reader does, and a moved estimate, the write the report would have made itself,
   *  on the window as it stands. A hand on the page by then has the estimate wait for rest, as any
   *  moved estimate does. Unlike `rest`,
   *  it neither measures first nor asks whether the window covers the view: it mounts nothing, so no
   *  window is chosen from sums that lack a growth (#s269), the report measured these rows one task
   *  ago, and one that has grown since has a report of its own coming. */
  applyAfterReport() {
    this.afterReport = 0;
    this.giveBackHeight();
    if (!this.estimatesMoved()) return;
    if (this.dragging || this.readerOwnsPosition()) { this.defer("estimates"); return; }
    this.transact("estimates", { spontaneous: true, mutate: () => this.applyLate() });
  }

  /** The observer's own measure: synchronous, so it lands before the frame paints, as a
   *  transaction on a change that has ALREADY moved the DOM — `P` is not re-read (see
   *  `positionFor`), and the placement lands whatever the reader is doing (framework I7). */
  measureNow() {
    // Hidden, every mounted item reports no height (`laidOut`): nothing is heard until the box comes
    // back, when every item grows back and this measure places `P` where the reader left it.
    if (!this.laidOut()) { this.wasHidden = true; return; }
    this.inReport(() => this.transact("measure", { spontaneous: true, measure: true }));
  }

  /** Run what a size observer heard, inside its delivery: until it is over, a write that would change
   *  the content's height waits for the next task (`settleEstimates`) or is made up for (`holdHeight`). */
  inReport(heard) {
    this.reporting = true;
    try { heard(); } finally { this.reporting = false; }
  }

  /** The page changed a code size (#s982): the page-wide one, or one block's. The DOM has already
   *  moved, as for the observer's own measure, which this runs at once rather than a frame later,
   *  with the reader's share of the record they are inside kept at its new height (`rescaled`, as
   *  for a width change): a pane's lines take height in proportion to the size. Held by its top as
   *  before, a pane whose foot alone was on screen kept a line 3000px above the view, and the
   *  minus key carried the reply below it 160px up and out of sight. The share is the one above the
   *  band's edge (#s1003), so the line just below the classic page's bars keeps its place; text below
   *  a pane whose foot is in view moves by what the pane's lines in sight lost, and no more. The page was laid out anew
   *  (`relaid`, as a remeasure is): near the end, the browser pulls the offset back as the page
   *  loses height, and the size keys are no move of the reader's (`inputMovesView`), so that pull is
   *  not added to the placement. Added, it carried the reply 90px down with 30px below the view.
   *  Over lines that wrap, a size does not reflow a pane in proportion, so the host passes the note
   *  `noteReflow` took before it wrote the size (`options.reflow`), and the line it names keeps its
   *  line instead of the share (#s985; the app shell's own A− A+ since #s1011). */
  sizeStepped(options = {}) {
    this.measuredNow.clear();
    if (!this.laidOut()) { this.wasHidden = true; return; }
    this.transact("measure", { spontaneous: true, measure: true, rescale: true, relaid: true, reflow: options.reflow || null });
  }

  /** Whether the scroller has a box (#s464). A host can hide the view, and a hidden scroller lays
   *  nothing out: each item reads as its margins alone and the offset as 0. Measured, the sums would
   *  learn margins for heights and `P` would be read at the top, so the reader shown the view again
   *  lands turns from where they left it. While it has none the engine measures nothing, reads no
   *  position and writes none; a transaction changes the model alone (records still arrive). The
   *  first transaction with the box back (`wasHidden`) reads no move of the reader's either, since the
   *  offset is whatever the browser gave the box it made again: it places `P` as it stood. */
  laidOut() {
    return !this.frame.laidOut || this.frame.laidOut();
  }

  /** The first transaction with the box back (`laidOut`), before it mounts and places: what could
   *  not be read while hidden is read now — the page's pass over what was mounted then
   *  (`afterMount`), and every mounted placeholder fitted to its height in the sums. */
  cameBack() {
    const owed = this.mountedHidden.filter(element => element.isConnected);
    this.mountedHidden = [];
    if (owed.length) this.afterMount(owed);
    this.fitPlaceholders();
  }

  /** Where item `index` starts, in the scroller's own coordinate, from the MODEL: the content's
   *  top edge plus the sums before it. Exact for a mounted item only when the heights between
   *  are measured, so the restore prefers the item's own rect and this serves the case that has
   *  no rect — an anchor that is not mounted at all. */
  documentTopOf(index) {
    return this.contentTop() + (this.prefix[index] || 0);
  }

  updatePads({ holdGrowth = false } = {}) {
    const pads = padHeights(this.prefix, this.lo, this.hi, this.count);
    // #372: a debt larger than the pad it is carried in (the window reached the top of a session
    // whose content above was estimated far too short) cannot be carried: the rest of it is given
    // back here, and the placement that follows writes it, as it would have without the debt.
    if (this.padDebt > pads.top) {
      this.trace("debt:clamped", { debt: Math.round(this.padDebt), pad: Math.round(pads.top) });
      this.padDebt = pads.top;
    }
    // Written only where they change (#s755): a set of the value a style holds is still a write. The
    // engine compares the heights it wrote last, never the style read back, which the browser
    // serializes rounded.
    // What the bottom pad lacks it can't hold (`holdHeight`, for a row that shrinks).
    if (pads.bottom + this.padHeld < 0) this.padHeld = -pads.bottom;
    const top = pads.top - this.padDebt, bottom = pads.bottom + this.padHeld;
    const was = this.padsSet;
    // `holdGrowth`, the records transaction's, with a mount to follow (#s755): a bottom pad that only
    // grows waits for the mount, which writes it, while the top pad does not shrink, so the pads
    // leave the page no shorter meanwhile than it was and the browser has no offset to clamp (I6).
    const hold = holdGrowth && !!was && bottom > was.bottom && top >= was.top;
    if (!was || was.top !== top) this.topPad.style.height = `${top}px`;
    if (!hold && (!was || was.bottom !== bottom)) this.bottomPad.style.height = `${bottom}px`;
    this.padsSet = { top, bottom: hold ? was.bottom : bottom };
    // For the history, which has the debt and the held height beside them (`stateEntry`): as the sums
    // say, so that pads and window add up to the sums (#s1367).
    this.padsWritten = [Math.round(pads.top), Math.round((hold ? was.bottom : bottom) - this.padHeld)];
  }

  /** Whether a unit drawn again into the markup it has is the unit it was (#s755): true where a
   *  page binds nothing to a unit's elements that its markup does not carry (no closure over data
   *  it does not draw), so the engine may keep the mounted node rather than swap in an equal one.
   *  The app shell's units are markup, its handlers delegated; the classic page's attachment links
   *  close over bytes, paths and stamps they never draw, so it keeps the swap. */
  get keepsEqualUnits() { return false; }

  /** The units a mount drew again, ATTACHED, before anything has measured them (#140 step 4): the
   *  fresh elements and, where `keepsEqualUnits`, the mounted ones it kept (#s755), since a kept
   *  unit may now sit at another width. A page that must write to a unit before its height
   *  counts does it here — both pages clamp a long prompt, and the app shell draws diagrams — and
   *  writes nothing where it decides nothing has changed. Clamping after the measure would
   *  remember the UNCLAMPED height and then shrink it, which is the shrink above the reader that
   *  rule 5 forbids; `afterRender` is too late (it fires past `measureMounted`) and `renderItem`
   *  too early (the element is still detached, so `scrollHeight` reads 0). A no-op here so a
   *  subclass with nothing to do needs no change. */
  afterMount(_units) {}

  /** The page's records changed (framework §4.11). `mutate` is the page's own model change — a
   *  batch of records applied, a units list swapped, what its estimator bookkeeping forgets —
   *  and returns the first index whose content was REWRITTEN (nothing, or `Infinity`, when the
   *  change only appended). One transaction: `P0` is read before the sums move (I1); the window
   *  is the one `P0` asks for (I11) — the last record's while following, so the tail is placed
   *  here by `placeAfter`'s own rule and no second converge follows; a count of zero empties the
   *  window. A page never names the WINDOW (it may name the run it rewrote), and never changes its records from inside an engine
   *  callback: the transaction would be queued and the page would read a model that has not
   *  changed yet. The optional `after` runs after the mount and placement, even if the transaction
   *  was queued; use it for DOM updates that depend on the new records. */
  recordsChanged(mutate, after) {
    // #314 (design/tail-first-open.md): a page that put `shift` more items where ONE stood at
    // `from` — a tail-first open's pending head replaced by the records it stood for — returns
    // `{ from, shift }` instead of a bare index. Every item after it keeps its identity and moves
    // by `shift`; the transaction translates `P0` accordingly (`shiftPosition`), because the
    // reader did not move — the index space did.
    //
    // A page that rewrote a bounded run of items in place — records filled in where they stand
    // (design/slow-links.md §6.3), each keeping its index and key — returns `{ from, to }`: only
    // `[from, to)` is redrawn, and nothing moves in the index space.
    //
    // A page whose rewrite moved items or rows (a queued prompt's marker goes at its pickup, #165) adds
    // `went` to `{ from }`: where each of them is now (#s1388, `goAlong`).
    let went = null;
    let moved = null;
    let bounded = null;
    let rewrote = Infinity;
    return this.transact("records", {
      mutate: () => {
        // The delta's shape for the history (design/viewport-history.md §2.3): the count and the
        // tail before, and the first rewritten index — the count before when the batch only
        // appended. Closed by `closeDelta` once the mount has measured what it brought in.
        const count0 = this.count;
        const tail0 = this.tailSnapshot();
        const result = mutate ? mutate() : undefined;
        const shaped = result != null && typeof result === "object";
        const from = shaped ? result.from : result;
        const first = from == null ? Infinity : from;
        rewrote = first;
        if (shaped && result.shift) moved = { from: first, shift: result.shift, renamed: result.renamed || null };
        if (shaped && result.to != null && !result.shift) bounded = { from: first, to: Math.max(first, result.to) };
        if (shaped && result.went && !result.shift) went = result.went;
        this.pendingDelta = { count0, count1: this.count, from: Math.min(first, count0), tail0 };
        if (moved) this.pendingDelta.shift = moved.shift;
        if (bounded) this.pendingDelta.to = bounded.to;
        return first;
      },
      translate: p0 => (moved ? this.shiftPosition(p0, moved.from, moved.shift, moved.renamed) : went ? this.goAlong(p0, rewrote, went) : p0),
      dirtyFrom: from => bounded || from,
      // #s978: during a touch glide the edge it heads toward is kept here as in a scroll update
      // (`leadingEdge`): a records change mid-glide that trimmed it had the glide mount it again at
      // its next move. Only where every mounted index still names what it did: an append, or a run
      // rewritten in place. A prepend renumbers the window, and a rewrite from inside it may have
      // replaced what it held, so those take the plain window.
      range: p0 => {
        if (!this.count) return { lo: 0, hi: 0 };
        const range = this.rangeFor(p0);
        return moved || (!bounded && rewrote < this.hi) ? range : this.leadingEdge(range);
      },
      // The records it brings in count at the bottom before the mount takes them in (#s755).
      holdGrowth: true,
      after,
    });
  }

  /** `P0` across a prepend (#314): `shift` items now stand where the ONE at `from` stood. A
   *  position past it names the same item at its index plus `shift` — the anchor's index, its
   *  fallback's, a model index; the tail is the tail. A position ON the replaced item (the
   *  pending head's card, which the reader can scroll to) re-anchors on the item that followed
   *  it, read from the DOM the mount has not replaced yet: the content they could see below the
   *  card stays where it was, and what arrived goes above it. */
  shiftPosition(p, from, shift, renamed = null) {
    if (!p || p.source === "tail" || p.source === "offset") return p;
    const index = p.index;
    if (index == null) return p;
    // The page names the units whose key the landing changed (#s277: the head's records joined the
    // tail's first group of steps, which is now keyed by its first record, in the head): the same
    // content under its new key, so the anchor resolves rather than falling back.
    const rename = key => (renamed && key && renamed[key]) || key;
    if (index <= from) {
      const after = this.anchorAfter(from, shift, p);
      return after ? { ...after, key: rename(after.key) } : p;
    }
    const translated = { ...p, index: index + shift, key: rename(p.key) };
    if (p.fallback) translated.fallback = { ...p.fallback, index: p.fallback.index > from ? p.fallback.index + shift : p.fallback.index };
    return translated;
  }

  /** `P0` across a rewrite that moved what it names (#s1388). Identities are places in the list
   *  (#165): once a queued prompt's marker is gone, the record after the reader's has the key AND the
   *  index theirs had, so `P` resolved, to the wrong record, and the line they read went a whole record
   *  up. `went` is what the page knows of the rewrite: `keys`, a Map from an item's identity to the one
   *  it has now (null: gone); `rows`, the same for the records inside; `names`, the selector of the
   *  elements that name a record, `attr`, the attribute they name it by, and `words`, the selector of
   *  the box a record's own text is in, beside the records inside it.
   *
   *  What `P` holds, its row or its item, is held again at the same line, under the name it has now.
   *  Where that says nothing of what the reader sees, something else is held:
   *  - the text across the bar, whatever comes and goes beside it (a group draws its calls and its
   *    thoughts apart), or the first under it where every record in the item has gone by. Where two groups join, the later one's text ends the text there is now;
   *  - for a group that joined another, whose head is the other's now, the first record in it that ends
   *    below the bar, else its foot, which ends the group they are;
   *  - for one that is gone, as the marker is, or of which only the padding under its last record is in
   *    view, the next one that is still here.
   *  `carry.list` has these, the first to ask first, each with its line; the DOM still shows the old
   *  records here, and `onItsRow` finds the first that is drawn once the new ones are mounted. A landing
   *  on a row holds the row, whatever other text is across the bar. The lines are measured from what `P`
   *  holds, in the page alone, so neither an offset still on its way nor an older height gets into them. */
  goAlong(p, from, { keys, rows, names, attr, words }) {
    if (!p || p.source !== "anchor" || p.index == null || p.index < from) return p;
    const now = (map, name) => (map.has(name) ? map.get(name) : name);
    const home = key => { const to = now(keys, key), index = to == null ? -1 : this.indexOfIdentity(to); return index < 0 ? null : { key: to, index }; };
    const own = p.itemTop != null ? p.itemTop : p.top, mine = home(p.key);
    const at = (there, top, list) => ({ ...p, ...there, top, itemTop: null, block: null, blockTop: 0, blockHeight: 0,
      fallback: { source: "model", index: there.index, offset: -top, at: p.at }, carry: { names, attr, words, list } });
    const items = [...this.mount.children], first = items.find(child => Number(child.dataset.unitIndex) === p.index);
    if (!first) return mine ? at(mine, own, []) : p;
    const inside = (el, ask = names) => [...el.querySelectorAll(ask)];
    const nameOf = el => (el.matches(names) ? now(rows, el.getAttribute(attr)) : (home(el.dataset.unitKey) || { key: null }).key);
    const tall = el => el.getBoundingClientRect().height, laid = this.laidOut(), bar = this.band() + 1;
    const drawn = el => !laid || tall(el) > 0, row = p.block == null ? null : first.querySelector(`[data-block-index="${p.block}"]`), held = row && drawn(row) ? row : null;
    const line = el => (held ? p.blockTop : own) + el.getBoundingClientRect().top - (held || first).getBoundingClientRect().top;
    const below = el => tall(el) > 0 && line(el) + tall(el) > bar, across = el => below(el) && line(el) < bar;
    const there = inside(first).filter(drawn), passed = laid && !held && there.length > 0 && !there.some(below);
    // Held by an item whose head is out of sight (a page opened again inside a unit): by the row across the bar in it, or the first under it.
    const seen = !held && own < bar ? there.filter(across).pop() || there.find(below) : null;
    const x = held ? (held.matches(names) ? held : held.querySelector(names)) || first : seen || first;
    const leads = new Map();
    for (const el of items.flatMap(item => [item, ...inside(item)])) { const name = nameOf(el); if (name != null && !leads.has(name)) leads.set(name, el); }
    const spot = (el, box = el, joined = leads.get(nameOf(el)) !== el) => ({ name: nameOf(el), text: box !== el, foot: joined, line: line(box) + (joined ? tall(box) : 0) });
    const lead = el => {
      if (nameOf(el) == null) return [];
      const records = leads.get(nameOf(el)) === el ? [] : inside(el).filter(below);
      return [...records.flatMap(lead), spot(el)];
    };
    // A landing on a row holds the row, not other text across the bar; its own, where its head is another's now.
    const told = !p.commanded || !held ? first : leads.get(nameOf(x)) === x ? null : held;
    const text = told && inside(told, words).find(passed ? below : across), teller = text && text.closest(names);
    const rest = x === first ? [] : there.filter(el => (x.compareDocumentPosition(el) & 4) && !x.contains(el)).slice(0, 8);
    const list = [...(teller && nameOf(teller) != null ? [spot(teller, text)] : []), ...(passed ? [] : [x, ...rest]).flatMap(lead)];
    if (mine && list.length) return at(mine, own, list);
    const next = items.slice(items.indexOf(first) + 1).find(item => home(item.dataset.unitKey));
    if (next) return at(home(next.dataset.unitKey), line(next), lead(next));
    return mine ? at(mine, own, []) : p;
  }

  /** `P0` as `goAlong` carried it, on the first of its names that is drawn in its item now, at the line
   *  it had: by the row with a `data-block-index` it is or stands in, as a capture has it, so a landing in
   *  force goes on holding its row. Where none is drawn, the item keeps its top. */
  onItsRow({ carry: { names, attr, words, list }, ...p }) {
    const item = [...this.mount.children].find(child => child.dataset.unitKey === p.key);
    if (!item) return p;
    const laid = this.laidOut(), top = el => el.getBoundingClientRect().top, tall = el => el.getBoundingClientRect().height;
    const here = new Map([[p.key, item], ...[item, ...item.querySelectorAll(names)].filter(el => el.matches(names)).map(el => [el.getAttribute(attr), el])]);
    for (const { name, text, foot, line } of list) {
      const row = here.get(name), box = row && text ? [...row.querySelectorAll(words)].find(one => one.closest(names) === row) : row;
      if (!box || (laid && !(tall(box) > 0))) continue;
      const block = row === item ? null : row.closest("[data-block-index]"), place = top(box) + (foot ? tall(box) : 0);
      // Hidden, nothing has a place: the item's top is as it was, and the row is held once it is shown.
      if (laid || row === item) { p.top = line - (place - top(item)); p.fallback = { ...p.fallback, offset: -p.top }; }
      p.height = tall(item) || p.height;
      if (!block || block === item || !item.contains(block)) return p;
      const blockTop = line - (place - top(block));
      // A landing's `top` is its row's line, and its item's own top stands beside it (`readLanding`).
      if (p.commanded) Object.assign(p, { itemTop: p.top, top: blockTop });
      return { ...p, block: block.dataset.blockIndex, blockTop, blockHeight: tall(block) };
    }
    return p;
  }

  /** An anchor on the mounted item that followed `from`, at the index it will have once `shift`
   *  items stand where `from` did — or null when it is not mounted. */
  anchorAfter(from, shift, p = null) {
    const next = [...this.mount.children].find(child => Number(child.dataset.unitIndex) === from + 1);
    if (!next) return null;
    // Hidden, no top can be read (`laidOut`): the item is where the sums put it below `P`'s item. A
    // top is the border box's and a slot starts at the margin (`itemHeight`), so the two items' top
    // margins are the difference between them; a computed margin reads with no box. `P`'s slot
    // starts at its anchor's top less its margin, or, in the model form, `offset` above the
    // viewport's top (`modelAt`).
    const marginTop = element => (element ? parseFloat(getComputedStyle(element).marginTop) || 0 : 0);
    const slot = !p || p.index == null ? null
      : p.top != null ? p.top - marginTop([...this.mount.children].find(child => Number(child.dataset.unitIndex) === p.index))
      : p.offset != null ? -p.offset : null;
    // At the latest write while the browser echoes an earlier one, as `captureDomAnchor` reads (#s568).
    const at = this.readTop();
    const top = this.laidOut() || slot == null
      ? next.getBoundingClientRect().top - this.frame.viewportTop() + this.frame.scrollTop() - at
      : slot + (this.prefix[from + 1] || 0) - (this.prefix[p.index] || 0) + marginTop(next);
    return { source: "anchor", key: next.dataset.unitKey, index: from + 1 + shift, top, block: null, blockTop: 0, at, fallback: null };
  }

  /** The focus, when it is inside a mounted unit: that unit's key, the child positions from the
   *  unit down to the focused element (counting no `<mark>`), what kind of element it is, and the
   *  record it sits in (#s504), whose text is read only if the focus is to be given back. */
  focusInside() {
    const active = this.mount.ownerDocument?.activeElement;
    if (!active || active === this.mount || !this.mount.contains(active)) return null;
    const path = [];
    let node = active;
    while (node.parentElement && node.parentElement !== this.mount) {
      if (node.tagName === "MARK") return null;
      path.unshift(unmarked(node.parentElement).indexOf(node));
      node = node.parentElement;
    }
    if (!node.dataset.unitKey) return null;
    return { element: active, key: node.dataset.unitKey, path, tag: active.tagName, role: active.classList[0] || "", record: recordOf(active, node) };
  }

  /** Gives the focus back to a unit drawn again (#s504): to the element at the same place in its
   *  new markup, when it is the same kind of element (its tag and its first class) in a record that
   *  reads as the old one did (`recordIdentity`), and nothing else has taken the focus meanwhile. A
   *  unit that left the window, changed its shape or holds another record there gets none, as
   *  before; so does a record whose text changed, a running call's output grown say: a focus left on
   *  the body is the old behaviour, and a focus given to another element would be wrong. Any redraw
   *  of a unit holding the focus gives it back, a fold's own re-render too. */
  refocus(focused) {
    if (!focused || focused.element.isConnected) return;
    const doc = this.mount.ownerDocument, now = doc.activeElement;
    if (now && now !== doc.body && now !== doc.documentElement) return;
    const unit = [...this.mount.children].find(child => child.dataset.unitKey === focused.key);
    let node = unit;
    for (const at of focused.path) node = node ? unmarked(node)[at] : null;
    if (!node || node.tagName !== focused.tag || (node.classList[0] || "") !== focused.role) return;
    if (recordIdentity(recordOf(node, unit)) !== recordIdentity(focused.record)) return;
    node.focus({ preventScroll: true });
    if (doc.activeElement === node) this.trace("refocused", { key: focused.key, depth: focused.path.length });
  }

  /** Mount exactly `[lo, hi)`, reusing what is already right. `dirtyFrom` is the first index
   *  whose content changed (0 rebuilds everything mounted), or a bounded run `{from, to}` whose
   *  content changed and nothing after it. The mutation step of a mount transaction: it never
   *  places — `transact` does, after it. */
  mountRange(lo, hi, dirtyFrom = Infinity, p0 = null) {
    // The page can ask for the whole thing (#140 step 4): a small filtered set rendered in FULL
    // has every height real, so the sums are exact and a jump cannot land in a pad.
    if (this.renderAll()) { lo = 0; hi = this.count; }
    ({ lo, hi } = clampRange(lo, hi, this.count));
    // A bounded run (design/slow-links.md §6.3): records filled in where they stand rewrite their
    // own units and no others, so a fill above or below the window redraws nothing — a redraw loses
    // the reader's selection, focus and the scroll inside a code block, and draws diagrams again.
    const ranged = dirtyFrom != null && typeof dirtyFrom === "object";
    const dirty = ranged ? dirtyFrom : { from: dirtyFrom, to: Infinity };
    if ((dirty.from === Infinity || (ranged && (dirty.from >= hi || dirty.to <= lo))) && lo === this.lo && hi === this.hi) return null;

    // A unit drawn again takes its old markup with it, and the browser hands the focus of anything
    // inside it to the body: a fold head the reader stepped to with j/k lost it when the session grew,
    // and the next j/k started over from the last head (#s504). Where the focus is goes in as a path
    // in its unit, and comes back once the pads are written (`refocus`).
    const focused = this.focusInside();
    this.observer.disconnect();
    for (const child of [...this.mount.children]) {
      const index = Number(child.dataset.unitIndex);
      if (index < lo || index >= hi || this.skipAt(index)) child.remove();
    }

    // `fresh` are the units this mount put into the page; `again`, every unit it drew again, the
    // ones it kept included, in the window's order.
    const fresh = [], again = [];
    let cursor = this.mount.firstElementChild;
    for (let index = lo; index < hi; index++) {
      // A skipped item is not mounted at all — the range walks OVER it and the pads, which count
      // it at zero height, absorb the space. That is what makes a sparse window sparse.
      if (this.skipAt(index)) continue;
      while (cursor && Number(cursor.dataset.unitIndex) < index) {
        const stale = cursor;
        cursor = cursor.nextElementSibling;
        stale.remove();
      }
      const reusable = cursor && Number(cursor.dataset.unitIndex) === index && cursor.dataset.unitKey === this.identityAt(index) && (index < dirty.from || index >= dirty.to);
      if (reusable) {
        cursor = cursor.nextElementSibling;
        continue;
      }
      const item = this.renderItem(index);
      item.dataset.unitIndex = index;
      if (cursor && Number(cursor.dataset.unitIndex) === index) {
        const next = cursor.nextElementSibling;
        // #s755: a unit drawn again into the same markup stays as it is, where the page says its
        // markup is all a unit holds (`keepsEqualUnits`). A swap is a change to the page all the
        // same, and iOS WebKit withholds a tap's click when what is shown changes just after the
        // tap's synthetic mousemove (#s753, iOS 27.0), at a fill's or a tailed turn's pace. What
        // `afterMount` adds (a long prompt clamped, a diagram drawn) and what the engine adds (a
        // placeholder's height) are in the mounted node and not the fresh one, so such a unit is
        // still drawn again. One with none of it is the node the redraw would leave, and still goes
        // through `afterMount` with the fresh ones: a prompt that fit at the old width may need its
        // clamp at the new one (a remeasure draws every mounted unit again for that), and the
        // page's pass writes nothing where it decides nothing has changed. The DOM's own
        // comparison stops at the first difference and serializes nothing: the live turn's unit can
        // hold a whole process group.
        if (this.keepsEqualUnits && cursor.isEqualNode(item)) {
          again.push(cursor);
          cursor = next;
          continue;
        }
        fresh.push(item);
        again.push(item);
        cursor.replaceWith(item);
        cursor = next;
      } else {
        fresh.push(item);
        again.push(item);
        this.mount.insertBefore(item, cursor);
      }
    }
    while (cursor) {
      const stale = cursor;
      cursor = cursor.nextElementSibling;
      stale.remove();
    }

    this.lo = lo;
    this.hi = hi;
    // PAD, then measure (#179). The pads stand in for everything the window does not mount, and
    // until they are written the page is short by exactly what the mutation above just dropped
    // off the top of the window — one whole turn, measured: 262px on the app shell, 228 on the
    // classic page. Anything that forces layout in that gap hands the browser a page that has
    // SHRUNK, and a browser clamps `scrollTop` to it. A reader sitting on the TAIL is pulled up
    // by the entire difference; the pads land a moment later and leave them that far above the
    // bottom of a page that is its old height again. Worse, the clamp's own scroll event arrives
    // inside the intent window, so the engine reads it as the reader's own — and past the hold
    // slack, so it unfollows on it too. That is the whole of #179: a wheel down at the tail
    // bounced the reader 262px back up, then 200 down, between exactly two positions for ever,
    // "letting me keep scrolling" while only the last few records ever re-rendered.
    //
    // Two things below force layout: `afterMount` — the classic page clamps a long user turn
    // there, one batched READ pass over the fresh elements — and `measureMounted`, which reads
    // every mounted child's box on both pages. So the pads go above both.
    //
    // This is NOT the order #140 step 4 rejected. That one wrote the pads for the new window
    // while the OLD elements were still mounted, which is short whenever the window grows. These
    // describe exactly what is mounted right now. And a measure cannot change them: they are
    // `prefix[lo]` and `prefix[count] - prefix[hi]`, sums over the items OUTSIDE the window,
    // while a measure only ever corrects the ones inside it. The trailing call stays because
    // `measureMounted` can still rebuild the sums under them.
    this.updatePads();
    // A fresh placeholder is drawn at its height in the sums before anything measures (§6.2).
    this.fitPlaceholders(fresh);
    // Hidden, the page's pass would read boxes with no size (a long prompt's lines counted as none,
    // so none clamped): it runs for these once the box is back (`cameBack`).
    if (this.laidOut()) this.afterMount(again);
    else this.mountedHidden = [...this.mountedHidden.filter(element => element.isConnected && !again.includes(element)), ...again];
    this.measureMounted();
    this.updatePads();
    for (const child of this.mount.children) this.observer.observe(child, { box: "border-box" });
    this.afterRender();
    // After the page's own pass, so the new markup is painted as the old one was (a code box's bar,
    // the search's marks) when the two records are compared.
    this.refocus(focused);
    this.trace("reconciled", { dirtyFrom: dirtyFrom === Infinity ? null : dirtyFrom, anchor: p0 && p0.key ? p0.key : null, fresh: fresh.length, kept: again.length - fresh.length, estimate: this.count ? Math.round(this.estimateAt(0)) : null });
    return { lo, hi, fresh: fresh.length };
  }

  /** Does the mounted window cover what the viewport shows? The offset's first and last records,
   *  against `[lo, hi)`; the end of the page counts as covered when the last record is mounted. */
  viewportMounted() {
    // Where the reader is: the latest write while the browser echoes an earlier one (#s568).
    const y = this.readTop() - this.contentTop();
    const first = this.indexAt(Math.max(0, y));
    const last = Math.min(this.indexAt(y + this.frame.clientHeight()), this.count - 1);
    return first >= this.lo && last < this.hi;
  }

  /** Is the item `position` names in the window round where the view is now? One that names none is. */
  withinReach(position) {
    if (!position || position.index == null) return true;
    const { lo, hi } = this.rangeForScroll();
    return position.index >= lo && position.index < hi;
  }

  /** The window `P` asks for (framework I11): around the record it names — the anchor's, by
   *  identity, the model form's by index, the end's screenful while following — and around the
   *  raw offset only when there is no `P` at all. */
  rangeFor(p0) {
    if (!p0) return this.rangeForScroll();
    if (p0.source === "tail") return this.rangeAtEnd();
    if (p0.source === "model") return this.rangeAround(Math.min(p0.index, this.count - 1));
    const at = this.indexOfIdentity(p0.key);
    if (this.tracing) this.lastRangeChoice = { at, index: p0.index == null ? null : p0.index, fallback: p0.fallback ? p0.fallback.index : null };
    if (at >= 0 && (p0.index == null || at === p0.index)) return this.rangeAround(at);
    return p0.fallback ? this.rangeAround(Math.min(p0.fallback.index, this.count - 1)) : this.rangeForScroll();
  }

  /** One change to the model or the DOM, as one unit (framework §4.3):
   *
   *      P0 = positionFor(…)          the reader's position, read BEFORE the sums move (I1)
   *      mutate()                     heights, estimates, records, skips
   *      rebuildPrefix()              the sums are a pure function of them (I3)
   *      mount(range around P0)       pads first (I6), then the DOM, then the measure
   *      place(P0)                    the one write (I2), at once (I7) — or, for the tail under
   *                                   a gesture, once the reader rests (#165)
   *      syncPosition()               `P` re-read where it left the reader
   *
   *  `options`: `mutate` — the model change; `range` — a range, or a function of `P0`, for a
   *  mount, else no mount; `measure` — measure what is mounted (the observer's own); `dirtyFrom`
   *  — the first index the mount rebuilds, or a function of what `mutate` returned; `position` —
   *  a `P0` the caller set (a command's landing); `spontaneous` — the DOM already moved, take `P`
   *  as stored; `relaid` — the page was laid out anew (a remeasure): `P` is never read from it, and
   *  a move since it was read is added only where it was the reader's (#s886);
   *  `tail: false` — while following, leave the tail alone (the reader's own scroll batch);
   *  `commanded` — the reader asked for the tail, so it does not wait. A mount that leaves the
   *  viewport past the window — the placement moved the offset by the sums' shift (#191) — mounts
   *  once more around the offset, and places again. */
  transact(cause, options = {}) {
    if (this.transacting) { this.queued.push([cause, options]); return false; }
    this.transacting = true;
    let summary = null;
    // The reader may have taken the view before the browser delivered their scroll (#213). Applying
    // that is the DEFERRED HALF of the scroll handler, not a decision this transaction makes, so it
    // happens before `following0` — which is I13's reading of what the engine believed when the
    // transaction began. I13 ("follow is dropped only by the reader") is exactly what this upholds:
    // the drop is theirs, and the engine is only hearing about it late.
    const startTop = this.readTop();
    // Hidden, the transaction changes the model alone; the first with the box back reads no move of
    // the reader's in the offset the browser gave it (`laidOut`).
    const shown = this.laidOut(), returning = shown && this.wasHidden;
    if (!shown) this.wasHidden = true;
    // The furthest down a transaction has read the offset since the last scroll event (#s1089): an
    // event below it is a move up from there, whatever `P` was re-read at since (`glided`).
    if (shown && !(this.furthestRead >= startTop)) this.furthestRead = startTop;
    // A smooth write the hide stopped never arrives, nor the event of a move the hide took: both are
    // over, and `P` is placed outright.
    if (returning) { this.forgetWrites(); this.unheard = null; }
    if (shown && !returning) this.confirmFollow(startTop);
    // Shown again, the window is mounted for `P` at the viewport the box came back with, whatever the
    // transaction: one mounted while hidden (records arriving) was sized for no viewport at all.
    if (returning && !options.range) options = { ...options, range: p => this.rangeFor(p) };
    const following0 = this.following;
    try {
      let p0 = this.positionFor(options);
      // The reader's scroll since `P` was read — everything the offset moved between the last
      // transaction and this one's start (see `place`). Zero after a re-read, and for a page's own
      // capture; the reader's motion for a spontaneous change; zero while a smooth write is in
      // flight, where the offset is moving because of the engine (§4.10); zero as the view is shown
      // again, where the browser moved it; and zero for a held position, which the reader's own move
      // would have released (`releaseHold`), so the offset moved without them: a pixel of the
      // browser's settling (`positionFor`), or a clamp as the page shrank, where the hold is placed
      // on its line again rather than the clamp's move added to the anchor's own. So is a move made
      // while the page was laid out again (#s886, `relaidSince`) with no move of the reader's
      // (`movedByReader`): the browser clamping the offset as the page got shorter, which added to
      // `P` would carry a reader at the end up by the clamp. The history names such a move (`moved`).
      // Hidden, nothing is placed and the column measures nothing, so nothing is said.
      const moved = p0 && p0.at != null && !p0.commanded && !this.inFlight() && !returning ? startTop - p0.at : 0;
      const across = shown && !!moved && p0 === this.position && this.relaidSince(p0, options);
      // Nor, whatever the reader did just before, is the part of a move up that brought the offset to the
      // page's end (#s1387): where `P` was read lies past the end now, so the page got shorter and the
      // browser pulled the offset there. Within the input window of a wheel or a finger the pull was taken
      // as theirs, and a reader 40px above the end when the column widened was moved up three records. What
      // they moved from there on is their own (#s1408). Nothing says which came first: one who moved up by
      // more than the pull before the page got shorter was never pulled, and is held short of their own move
      // by as much. The last pixel is the browser's rounding.
      const past = across && moved < 0 && !this.dragging ? Math.max(0, p0.at - this.furthestTop()) : 0;
      const pulled = past > 0, own = moved + past < -1 ? moved + past : 0;
      this.pulledNow = pulled;
      if (pulled) this.pulledAt = performance.now();
      let drift = across && !this.movedByReader(p0) ? 0 : pulled ? own : moved;
      if (pulled) this.leaveOnEnd();
      // A follower whose tail waits for the late event of a move (#s481) is held meanwhile by what
      // is on screen, as any reader is; the tail is placed when the wait ends. Left as the tail, the
      // transaction wrote nothing, and content changed above moved the view under them: a prepend
      // of the session's earlier turns (#314) while a wheel's event was late left the reader on turn
      // 7 of 60 once the event came (#s431). Never under a held thumb (I14) or a smooth write in
      // flight (its destination is `P`, §4.10), and a measure that heard nothing new stays quiet
      // (#127). A tail that waits for rest under the reader's hand is left as #165 left it.
      const holdTail = !!p0 && p0.source === "tail" && shown && !returning && this.count > 0
        && !!this.unheard && !options.commanded && !this.dragging && !this.inFlight();
      // Read at the transaction's start, so the drift above (none, for the tail) stays right.
      if (holdTail) p0 = this.captureDomAnchor() || this.modelAnchor();
      // A placement while a smooth write travels is issued smooth again, toward the recomputed
      // destination: growth above a target mid-flight re-targets the animation rather than
      // cancelling it with an instant write. Not where that leaves the view with no rows (`stranded`).
      let smooth = !!options.smooth || this.inFlight();
      const above = this.prefix[this.lo] || 0;
      const changed = options.mutate ? options.mutate() : undefined;
      // A mutation that moved the index space (a prepend, #314) translates `P0` to it — the same
      // item, the same place on screen, under its new index. Not a move: I1 holds.
      if (options.translate) p0 = options.translate(p0);
      // Hidden, nothing re-reads `P` after the mutation (`laidOut`): it takes the translation here.
      if (!shown && p0 && p0.source !== "tail") this.position = p0;
      // What the mount rebuilds from: given, or a function of what the mutation returned (§4.11).
      const dirtyFrom = typeof options.dirtyFrom === "function" ? options.dirtyFrom(changed) : options.dirtyFrom;
      this.rebuildPrefix();
      // #s1379: in a glide the top pad keeps its height as a remeasure scales or clears the heights: what
      // the sums above the window gave or took is debt, as `place` makes it a moment later where the pad
      // can hold it, and `place` gives it back where it can't. With the pad written to the sums first,
      // the page was shorter for one layout than where a reader near its end was, and the browser pulled
      // the offset back. The placement kept the rows still, but iOS's glide went on from the offset it
      // had, and the rows were thousands of pixels off and back.
      this.debtAhead = 0;
      if (options.relaid && shown && !returning && !smooth && p0 && p0.source !== "tail" && !p0.commanded && this.absorbCorrections()) {
        const by = this.debtAhead = (this.prefix[this.lo] || 0) - above;
        this.padDebt += by;
        if (this.lastContentTop !== null) this.lastContentTop -= by;
      }
      // The pads follow the sums at once (framework I6): a mutation that moved them — an estimate
      // applied, heights scaled — has moved where every record IS, and a mount that finds its
      // range unchanged writes nothing. Left stale, the DOM and the sums disagree, the placement
      // sees nothing to correct, and the coverage test below reads the new sums against the old
      // page (measured: the estimate transaction after a jump mounted a window 400 records above
      // the reader on the classic page). In a records transaction with a mount to follow, a bottom
      // pad that only grows waits for it (#s755): a record appended while following counted at the
      // bottom here, its estimate written into the pad, and the mount took it back out as it drew
      // the record, a write that changed nothing. Only there: an estimates transaction's own
      // mutation can shrink what is mounted (a placeholder fitted to a smaller estimate), and so can
      // coming back from hidden (a prompt clamped once measurable), and a page made shorter with
      // its bottom pad held would have its offset clamped. The top pad, which moves where every
      // record IS, is written now.
      if (options.mutate) this.updatePads({ holdGrowth: !!options.holdGrowth && !!options.range && !returning });
      let mounted = null;
      let quiet = false;
      let passed = false;
      if (returning) this.sent = null; // The hide stopped the step, and no event says so (#s1456).
      if (returning) this.cameBack();
      if (options.range) {
        const range = typeof options.range === "function" ? options.range(p0) : options.range;
        mounted = this.mountRange(range.lo, range.hi, dirtyFrom, p0);
        // Its row can be found once it is drawn (#s1388). It is `P` from here: while the browser echoes
        // a write, `syncPosition` keeps `P` as it stands, and the old one names another record.
        if (p0 && p0.carry) this.position = p0 = this.onItsRow(p0);
        // Back from hidden with the window as it was: what was mounted while hidden is measured now.
        if (returning && !mounted) this.measureMounted();
        // The pads a mount that kept its range did not write (each only where it changes).
        if (options.mutate) this.updatePads();
      } else if (options.measure) {
        // An observer that heard nothing new — the notification every freshly observed element
        // sends — changes nothing, and a tail that is placed anyway snaps back a following reader
        // who has nudged up inside the hold slack (#127): the converge follows a CHANGE, as it did
        // when it ran on `changed` alone.
        // #s1369: a reader who has scrolled on past the record `P` names is held by the one they are on.
        quiet = !this.measureMounted();
        const now = quiet ? null : this.passedAnchor(p0, drift);
        if (now) { this.trace("anchor:passed", { from: p0.key, to: now.key }); p0 = now; drift = 0; passed = true; }
      }
      // In a column whose width is not the one `P` was read at, the reader's share of the record they
      // are in is placed at its new height (#s913, `rescaled`), read from what is mounted now. So it
      // is after a code-size step (`rescale`, #s982): a pane's lines take height in proportion to the
      // size. Not for wrapping or a text size, which do not reflow a record in proportion: there the
      // row keeps its line as before, unless the step noted what the reader could see before the page
      // moved (`reflow`, #s985): then that keeps its line.
      // The note was read where the reader is now, before the page moved: what they scrolled since `P`
      // was read is in it already, and added again as drift it moved them twice (the review of
      // 7e2ca0ef).
      const relined = shown && !returning && p0 && p0.source === "anchor" && options.reflow ? this.relined(p0, options.reflow) : null;
      if (relined) { if (relined !== p0) drift = 0; p0 = relined; }
      else if (shown && !returning && p0 && p0.source === "anchor" && (options.rescale || (p0.width != null && Math.abs(this.mount.getBoundingClientRect().width - p0.width) >= 0.5))) p0 = this.rescaled(p0);
      // #s1432: a page laid out anew under a smooth step moves the step's place far off, and the rows mounted
      // are the ones there: some of the view, or all of it, has none. So the step ends at its place at once. It went on
      // to where the place had been, over nothing at all, or took up the rows it met there for its own. The
      // reader asked for that place, so the tail doesn't wait for their hand either.
      // #s1456: a step to a row the window round the view doesn't reach ends there at once too. The window is mounted round
      // the row, so the view has none, and the one mounted for the view then took the row out: the step was lost.
      const stranded = shown && smooth && !this.viewportMounted() && (this.inFlight() || !this.withinReach(p0));
      if (stranded) smooth = false;
      // Hidden, nothing is placed. Shown again, the tail is placed even where nothing was measured: the
      // browser may have moved the offset off it.
      let placed = !shown ? "hidden" : quiet && p0 && (p0.source === "tail" || holdTail) && !returning ? "quiet" : this.placeAfter(p0, stranded ? { ...options, commanded: true } : options, drift, smooth);
      if (holdTail && placed !== "quiet") {
        this.defer("tail");
        this.trace("tail:deferred", { held: true });
        // The hold may have written the offset the late event will report: that event is still the
        // move's, to classify, not the engine's own write (`onScroll`).
        this.unheard.held = true;
      }
      if (options.range && p0 && p0.source !== "tail" && placed === "placed" && !this.viewportMounted()) {
        // The window was chosen from the sums before the mutation; the placement moved the offset
        // by their shift, and the viewport now shows territory the window does not cover (#191).
        // Only then: the offset-based range and the one around `P` disagree by construction at
        // their edges, and re-mounting on that alone mounted two windows per transaction, each
        // measuring the edge unit differently (11px on the app shell, per transaction).
        const again = this.rangeForScroll();
        mounted = this.mountRange(again.lo, again.hi, Infinity, p0) || mounted;
        placed = this.placeAfter(p0, options, drift, smooth);
      }
      // #372: a correction yielded to a touch glide left the reader where the glide is; the window
      // follows them there, as for any reader on fresh ground, and `syncPosition` reads `P` there.
      if (placed === "yielded" && !this.viewportMounted()) {
        const again = this.rangeForScroll();
        mounted = this.mountRange(again.lo, again.hi, Infinity, null) || mounted;
      }
      // A measure the observer delivered after the reader scrolled into a pad and before their
      // scroll's own transaction ran (the observer reports in a frame, and a lazy tab draws its next
      // one only when the reader moves, #204 — placeholders resized by a moved estimate made it common,
      // #s277): their scroll placed them, so the window follows them there without a placement, as for
      // a yielded correction, and `syncPosition` reads `P` there (I10, I11).
      if (options.measure && !options.range && placed === "placed" && p0 && p0.source !== "tail" && !this.viewportMounted()) {
        const again = this.rangeForScroll();
        mounted = this.mountRange(again.lo, again.hi, Infinity, null) || mounted;
        // What the remount measured above content still on screen moves it: placed again from `P`
        // (a no-op when its anchor is not mounted), as the #191 branch above does.
        placed = this.placeAfter(p0, options, drift, smooth);
      }
      // The place may be one where no row is, in a transaction that chose no window (a row that grew, #s1455): the
      // write's own event mounts none (`ownScroll`), so the rows there are mounted now.
      if (stranded && (placed === "placed" || placed === "tail") && !this.viewportMounted()) {
        const again = this.rangeForScroll();
        mounted = this.mountRange(again.lo, again.hi, Infinity, null) || mounted;
        placed = this.placeAfter(p0, { ...options, commanded: true }, drift, smooth);
      }
      // A position the reader asked for (§4.10) is `P` from here on; `syncPosition` keeps it.
      if (p0 && p0.commanded) this.position = p0;
      // An empty model holds nothing a reader could be on: the engine has just taken the content away
      // (a session's records replaced), the browser has clamped the offset to what is left, and no
      // write says so. That offset is the engine's belief from here, and a wait for an event about
      // the old content is over, as is a smooth write toward it. Kept at the old session's, the next
      // transaction read the clamp as a move nobody heard and held the new session's tail for an
      // event that came a second later on a lazy tab (`confirmFollow`, #s431).
      if (shown && !this.count) this.knowOffset();
      // The browser's clamp as the page was laid out shorter (`across`, no move of the reader's) that
      // the placement left where it is: the scroll event reporting it comes after this transaction,
      // inside the input window of the key or tap that changed the layout, and read as the reader's
      // it acquired the end for a reader not following (#s1004: a code-size step 20px short of the
      // end). The transaction placed the reader at that offset, so its event is the engine's own. Where
      // the offset stood before the clamp goes with it: iOS may report that once more (#s1013). Not where
      // they are held by a record they had scrolled on to (`passed`, #s1369): that move was theirs, and its
      // event is still to be heard as theirs. Taken as the engine's, a reader who had come to the end just
      // before a code-size step stood on it and did not follow.
      if (shown && across && !drift && !passed && this.wrote == null && Math.abs(this.frame.scrollTop() - startTop) <= 1) this.ownOffset(startTop, startTop - moved);
      this.syncPosition(placed === "placed" && !drift && !smooth ? p0 : null);
      if (shown) this.check(cause, p0, placed, mounted, drift, following0);
      if (returning) this.wasHidden = false;
      summary = Object.assign({ p0: p0 ? p0.source : null, anchor: p0 && p0.key ? p0.key : null, placed }, mounted ? { range: [mounted.lo, mounted.hi], fresh: mounted.fresh } : {}, across ? { moved: Math.round(moved), byReader: passed || !!drift } : {}, options.fields || {});
      // Trace only: is the viewport inside the window it left, and how the window was chosen.
      if (this.tracing) { summary.covered = this.viewportMounted(); summary.choice = this.lastRangeChoice || null; this.lastRangeChoice = null; }
    } finally {
      this.transacting = false;
    }
    this.trace(cause, summary);
    // The history (design/viewport-history.md): the state after every transaction, and the delta a
    // records change opened — both from what the engine knows, with no layout read.
    this.record("states", this.stateEntry(cause, summary));
    if (this.pendingDelta) this.closeDelta();
    // What the caller does once the transaction has actually run — direct or queued (`command`'s
    // follow decision and memory; a page callback inside a transaction queues its command).
    if (options.after) options.after(summary);
    // Every spy that reads the DOM repaints HERE, not on the render or the scroll inside the
    // transaction (#209). A transaction mounts, then measures, then PLACES — and a place can move
    // the window by thousands of pixels when an estimate lands (measured on the walk fixture: the
    // sums swung ±15k px per wheel and the offset was corrected by ±5k to keep the reader's record
    // still). `afterRender` fires inside that, before the correction, so a spy that ran there had
    // read a window that no longer exists; nothing then repainted it, and the app shell's turn bar
    // sat three turns behind the engine's own belief until the next scroll. A one-pixel nudge put
    // it right, which is what proved the value stale rather than wrong.
    // …but never while a smooth write is still travelling: the spy reads layout, and forcing that
    // read mid-animation disturbs the very write the transaction issued (measured: the smooth-step
    // case's record under the reader moved 190px). The arrival calls it instead.
    if (!this.queued.length && !this.inFlight()) this.afterTransaction();
    if (this.queued.length) { const [next, opts] = this.queued.shift(); this.transact(next, opts); }
    else this.awaitTopRows();
    return true;
  }

  /** The page's hook for "the transaction is complete, and the window is where it will stay".
   *  Overridden by a page that has spies to repaint (#209); nothing by default. */
  afterTransaction() {}

  /** The invariant check mode (framework §4.12): what the code can state but not prevent, checked
   *  at the end of every transaction against what the browser did. O(1) or O(window) each; the one
   *  layout read is the rect of an item the transaction has already laid out. A failure is
   *  reported (`violation`), never corrected — the engine's job then is to be visible, not to hide
   *  it under a second write. */
  check(cause, p0, placed, mounted, drift, following0) {
    try {
      this.checks(cause, p0, placed, mounted, drift, following0);
    } catch (error) {
      // A fault in a check (a rect on an element the page removed, a shape it did not expect) is
      // itself a violation — never an exception into the apply that ran the transaction.
      this.violation("check", { cause, error: String(error && error.message ? error.message : error) });
    }
  }

  checks(cause, p0, placed, mounted, drift, following0) {
    const v = (rule, fields) => this.violation(rule, Object.assign({ cause }, fields));
    const count = this.count;
    if (this.lo < 0 || this.hi < this.lo || this.hi > count) v("shape", { lo: this.lo, hi: this.hi, count });
    const pads = [parseFloat(this.topPad.style.height), parseFloat(this.bottomPad.style.height)];
    if (!(pads[0] >= 0) || !(pads[1] >= 0)) v("shape", { pads });
    if (this.prefix.length !== count + 1) v("I3", { prefix: this.prefix.length, count });
    if (mounted) {
      let sum = 0;
      for (let i = this.lo; i < this.hi; i++) if (!this.skipAt(i)) sum += this.heightOf(i);
      const span = this.prefix[this.hi] - this.prefix[this.lo];
      if (Math.abs(span - sum) > 0.5) v("I3", { span: Math.round(span), sum: Math.round(sum), lo: this.lo, hi: this.hi });
      let expect = this.lo;
      let order = true;
      for (const child of this.mount.children) {
        while (expect < this.hi && this.skipAt(expect)) expect++;
        if (Number(child.dataset.unitIndex) !== expect) { order = false; break; }
        expect++;
      }
      while (expect < this.hi && this.skipAt(expect)) expect++;
      if (!order || expect !== this.hi) v("shape", { mounted: this.mount.children.length, lo: this.lo, hi: this.hi });
    }
    // A placeholder is drawn at its height in the sums (design/slow-links.md §6.2); one drawn at
    // anything else puts every item below it somewhere the sums do not say.
    for (const child of this.mount.children) {
      const index = Number(child.dataset.unitIndex);
      if (!this.placeholderAt(index)) continue;
      const drawn = itemHeight(child), sums = this.heightOf(index);
      if (Math.abs(drawn - sums) > 0.5) v("I3", { placeholder: index, drawn: Math.round(drawn), sums: Math.round(sums) });
    }
    for (const [kind, guess] of this.guesses) if (guess.count !== (this.shareCounts.get(kind) || 0)) v("I5", { kind, samples: guess.count, shares: this.shareCounts.get(kind) || 0 });
    if (this.following !== following0) v("I13", { from: following0, to: this.following });
    if (this.dragging || !count) return;
    const p = this.position;
    if (p && p.at != null && !this.inFlight() && p.at !== this.readTop()) v("I1", { at: p.at, top: Math.round(this.frame.scrollTop()) });
    if (p) {
      const index = p.source === "tail" ? count - 1 : p.index;
      if (index != null && (index < this.lo || index >= this.hi)) v("I11", { source: p.source, index, lo: this.lo, hi: this.hi });
    }
    if ((placed === "placed" || placed === "tail") && !this.inFlight() && !this.viewportMounted()) v("I10", { placed, lo: this.lo, hi: this.hi, top: Math.round(this.frame.scrollTop()) });
    if (p0 && p0.source === "anchor" && placed === "placed" && !this.inFlight() && this.lastWrite && Math.abs(this.lastWrite.got - this.lastWrite.want) <= 1) {
      const item = [...this.mount.children].find(child => child.dataset.unitKey === p0.key);
      if (item) {
        // What the placement held (`held`): a row with no geometry is not measured (#s977).
        const { element, sat } = this.held(item, p0);
        const row = element === item ? null : element;
        // In the layout at the write, while the browser echoes an earlier one (#s568): read as the
        // echo shows it, every transaction in the echo reported its distance as a displacement.
        const top = (row || item).getBoundingClientRect().top - this.frame.viewportTop() + this.frame.scrollTop() - this.readTop();
        const want = sat - drift;
        if (Math.abs(top - want) > 1.5) v("I7", { anchor: p0.key, block: row ? p0.block : null, top: Math.round(top), want: Math.round(want), drift: Math.round(drift) });
      }
    }
  }

  violation(rule, fields) {
    const entry = Object.assign({ rule, t: Math.round(performance.now()) }, fields);
    this.violations.push(entry);
    if (this.violations.length > 50) this.violations.shift();
    this.trace("violation", entry);
    if (!this.warned.has(rule) && typeof console !== "undefined" && console.warn) {
      this.warned.add(rule);
      console.warn(`[viewport] invariant ${rule} violated`, JSON.stringify(entry));
    }
  }

  /* ── the history (design/viewport-history.md) ──
   * Always on, bounded by time, three streams on one clock (`t`, performance.now() rounded). No
   * entry reads layout: a state carries what the engine already knows, and `top` is its BELIEF of
   * the offset, never a fresh read — the node contract holds this path to it (§6 there). The rings
   * are mutated in place: `window.__viewportHistory` holds the same arrays. */

  /** Push `entry` onto `stream`, stamped now unless it carries its own time, and drop what has
   *  aged past the bound (a coalesced gesture ages from its last input). */
  record(stream, entry) {
    const ring = this.history[stream];
    if (entry.t == null) entry.t = Math.round(performance.now());
    ring.push(entry);
    const horizon = entry.t - this.historyMs;
    while (ring.length && (ring[0].until != null ? ring[0].until : ring[0].t) < horizon) ring.shift();
    while (ring.length > HISTORY_CAPS[stream]) ring.shift();
    if (stream === "actions") this.lastAction = entry;
    return entry;
  }

  /** An input the frame heard (the constructor's `noteIntent`): one action per GESTURE — inputs of
   *  one kind within `HISTORY_COALESCE_MS` of the last fold into it, counted, a wheel with its
   *  deltaY summed — so a flick is one entry and a held key is one entry. */
  noteInput(event) {
    const t = Math.round(performance.now());
    const kind = event.type === "wheel" ? "wheel" : event.type === "keydown" ? "key" : /^touch/.test(event.type) ? "touch" : "pointer";
    // Never content (design/viewport-history.md §4): a key is named only when it is not a
    // character — an arrow, Page Down, Home, Enter — and any character, whatever it is, is `char`.
    const key = kind === "key" ? (event.key === " " ? "Space" : String(event.key).length > 1 ? String(event.key) : "char") : null;
    const last = this.lastAction;
    if (last && last.until != null && last.kind === kind && (last.key == null ? null : last.key) === key && t - last.until <= HISTORY_COALESCE_MS) {
      last.n++;
      last.until = t;
      if (kind === "wheel") last.dy += Math.round(event.deltaY || 0);
      return;
    }
    const entry = { kind, t, until: t, n: 1 };
    if (kind === "wheel") entry.dy = Math.round(event.deltaY || 0);
    if (key != null) entry.key = key;
    this.record("actions", entry);
  }

  /** What only the page knows: a fold toggled, a control pressed, a filter, a search step.
   *  `target` is the page's word for it — a key, an id, a flag — never content. */
  noteAction(kind, target) {
    this.record("actions", target == null ? { kind } : { kind, target });
  }

  /** The engine's belief of the scroll offset, without a read: the offset `P` was read or written
   *  at, else what it last wrote (the destination while a smooth write travels), else the last
   *  offset `onScroll` classified. */
  topBelief() {
    const p = this.position;
    if (p && p.at != null) return Math.round(p.at);
    if (typeof this.wrote === "number") return Math.round(this.wrote);
    if (this.wrote && typeof this.wrote === "object") return Math.round(this.wrote.to);
    return this.topSeen == null ? null : Math.round(this.topSeen);
  }

  /** The engine after a transaction, from what it knows (§2.2 there): the summary the trace gets,
   *  the window, the reader state, the pads it wrote, the sums, the default kind's means, its
   *  belief of the offset, and the turn under `P` in the page's vocabulary. */
  stateEntry(cause, summary) {
    const p = this.position;
    const index = p && p.index != null ? p.index : this.count ? this.count - 1 : null;
    const about = index != null ? this.describeAt(index) : null;
    const guess = this.guesses.get(this.defaultKind);
    return Object.assign({ cause }, summary, {
      lo: this.lo, hi: this.hi, count: this.count,
      following: this.following, dragging: this.dragging,
      position: p ? `${p.source}:${p.key != null ? p.key : p.index}` : this.following ? "tail" : null,
      pending: (this.pendingTail ? "tail " : "") + (this.estimatesPending ? "estimates" : "") || null,
      pads: this.padsWritten.slice(),
      debt: this.padDebt ? Math.round(this.padDebt) : undefined,
      // #s1367: how far the bottom pad is taller than `pads` says, until the next task (`holdHeight`).
      held: this.padHeld ? Math.round(this.padHeld) : undefined,
      // #372: the page said a write would not stick (a touch glide) when this transaction ran.
      glide: this.absorbCorrections() || undefined,
      sums: Math.round(this.prefix[this.count] || 0),
      estimate: Math.round(guess.estimate()),
      live: Math.round(guess.value()),
      top: this.topBelief(),
      turn: about && about.turn != null ? about.turn : null,
    });
  }

  /** The last record as the page describes it, with its measured height or null. */
  tailSnapshot() {
    if (!this.count) return null;
    const index = this.count - 1;
    const height = this.heightFor(index);
    return { index, height: height ? Math.round(height) : null, kind: this.describeAt(index).kind };
  }

  /** The delta a records transaction opened (`recordsChanged`) closes here, after the mount has
   *  measured what it brought in: the tail after, and the kinds of `[from, count1)` — the final
   *  records show only final kinds, and a rewrite changes the kind at an index (a queued prompt
   *  picked up), so without these a rewrite could not be rebuilt. Capped: the opening batch is the
   *  whole session, whose shape the export already carries. */
  closeDelta() {
    const delta = this.pendingDelta;
    this.pendingDelta = null;
    delta.tail1 = this.tailSnapshot();
    const to = Math.min(delta.count1, delta.from + 64);
    delta.kinds = [];
    for (let i = delta.from; i < to; i++) delta.kinds.push(this.describeAt(i).kind);
    if (delta.count1 > to) delta.more = delta.count1 - to;
    this.record("deltas", delta);
  }

  /** The export (§4 there): the frame's parameters, the session's SHAPE — each engine item's kind,
   *  measured height, turn and record range, and the record-level kinds when an item spans records
   *  — and the three streams with the violations. Kinds, heights, indices, turns and timings: no
   *  text, no ids, no path. The layout read here (the frame's own sizes) is the reader's own export,
   *  not the push path. */
  exportHistory() {
    const items = [];
    const records = [];
    let spans = false;
    for (let i = 0; i < this.count; i++) {
      const about = this.describeAt(i);
      const height = this.heightFor(i);
      const from = about.from == null ? i : about.from;
      const to = about.to == null ? i : about.to;
      items.push([about.kind, height ? Math.round(height) : null, about.turn == null ? null : about.turn, from, to]);
      const kinds = about.kinds || [about.kind];
      if (kinds.length !== 1 || to !== from) spans = true;
      for (const kind of kinds) records.push(kind);
    }
    return {
      format: "viewport-history/1",
      page: this.page,
      version: this.version,
      exported: new Date().toISOString(),
      elapsed: Math.round(performance.now()),
      // `wheelGlides` (#s1131): the browser loses a write under a wheel, and the engine absorbs it.
      // The page names no browser (`version` is the server's, and the app's own pages have none), so
      // this says which of the two paths a wheel took. `losesWrites` (#s1361) says whether the rows near
      // the top are measured ahead there.
      // `scrollLeft`, `scrollWidth` and `clientWidth` (#s1186): a report that the page slid sideways
      // could not be read from its history, which named nothing but the height.
      frame: { clientHeight: Math.round(this.frame.clientHeight()), ...this.frame.sideways?.(), overscan: this.overscan, slacks: this.slacks, userIntentMs: this.userIntentMs, floors: this.floors, historyMs: this.historyMs, wheelGlides: !!this.wheelGlides, losesWrites: !!this.losesWrites },
      session: { count: this.count, items, records: spans ? records : null },
      actions: this.history.actions.slice(),
      states: this.history.states.slice(),
      deltas: this.history.deltas.slice(),
      violations: this.violations.slice(),
    };
  }

  /** The placement a transaction ends with. An anchor or a model position is written now; the
   *  tail waits for rest unless the reader asked for it (#165: the pin does not outrank a hand on
   *  the wheel — a tail rewrite once a second slammed a reader crawling up inside the hold slack
   *  back to the end, seven times), and for the event of a move the transaction met unheard
   *  (#s481), which says whether the reader left the end. */
  placeAfter(p0, options, drift, smooth = false) {
    if (!p0) return null;
    if (p0.source === "tail") {
      if (this.tailWaits(options)) { this.defer("tail"); this.trace("tail:deferred", {}); return "deferred"; }
      this.pendingTail = false;
      return this.place(p0) ? "tail" : "none";
    }
    const placed = this.place(p0, drift, smooth);
    if (this.yielded) { this.yielded = false; return "yielded"; }
    return placed ? "placed" : "unmounted";
  }

  /** Whether the tail waits rather than being placed now: for rest while the reader's hand is on
   *  the view (#165), and for the event of a move a transaction met unheard (#s481). A placement
   *  the reader asked for never waits. */
  tailWaits(options) {
    return !options.commanded && (this.readerOwnsPosition() || !!this.unheard);
  }

  /** The window for where the reader is: the scroll batch's own update (#180 — the correction it
   *  needs is this engine's own mount replacing floor estimates above them, and it lands now), the
   *  end of a drag, an own write that arrived past the window. While following, the reader's
   *  scroll batch leaves the tail alone: their scroll is theirs, and `classifyScroll` has already
   *  decided whether it dropped the pin. */
  updateWindow() {
    if (!this.count) return;
    this.transact("update", { range: p0 => this.keepLeadingEdge(this.rangeFor(p0)), tail: false });
  }

  /** #s961: during a touch glide, the scroll batch's window keeps the edge the reader is moving
   *  toward. The window is chosen around `P` from the heights known at the time, so units just
   *  mounted at its edge at the estimate and measured taller fill the overscan with fewer of them,
   *  and the next update gave back the ones beyond: the window's first unit stepped back by one or
   *  two units in an upward drag. It did so in 2 of 60 slow drags on the classic page at a phone's
   *  transcript width (#s957), where a 540px unit at its edge was estimated at 138. The glide needs
   *  them again a moment later, and each one mounted again is measured again under the finger. So
   *  while the glide lasts the edge ahead is not trimmed: up, the first unit stays where it is; down,
   *  the last one. The edge behind is trimmed as ever, so the window stays bounded. Once the glide
   *  is over the window stays as it left it, a few units past the overscan at most, until the next
   *  transaction that chooses a range trims it (the estimates or the tail that waited for the glide,
   *  else the next scroll update); the settle itself mounts nothing. A window away from the mounted
   *  one (a jump) is taken as it is.
   *
   *  The heading is the glide's own (#s978), never the offset's last move: it is taken once the
   *  offset has gone `GLIDE_TURN_PX` one way from where the glide began (`onScroll` notes the offset
   *  before its first move), measured from then on from the furthest it has gone that way, and it
   *  turns only when the offset comes back `GLIDE_TURN_PX` from there. Until the glide has a
   *  heading the window trims neither edge, which it can grow by no more than that distance asks.
   *  A Simulator walk's downward fling read 3px up at its second update as a live record arrived,
   *  and a heading taken from that last move kept the first unit and let the last one go; so did a
   *  heading taken from a first move of 3px up. Each scroll update samples the offset; other
   *  transactions only apply the heading (`leadingEdge`). It is forgotten when the glide ends
   *  (`settleDebt`). */
  keepLeadingEdge(range) {
    if (!this.absorbCorrections()) { this.glideEdge = null; return range; }
    const top = this.frame.scrollTop(), edge = this.glideEdge;
    if (!edge) this.glideEdge = { far: top, heading: 0 };
    else if (edge.heading && Math.sign(top - edge.far) === edge.heading) edge.far = top;
    else if (Math.abs(top - edge.far) >= GLIDE_TURN_PX) { edge.heading = Math.sign(top - edge.far); edge.far = top; }
    return this.leadingEdge(range);
  }

  /** #s961: `range` with the edge the glide heads toward kept from the mounted window, while a touch
   *  glide lasts; both edges while it has no heading yet (`keepLeadingEdge` samples it). Clamped to
   *  the count, which a records change may have moved under the mounted window. */
  leadingEdge(range) {
    const edge = this.glideEdge;
    if (!edge || !this.absorbCorrections() || range.lo >= this.hi || range.hi <= this.lo) return range;
    const lo = edge.heading > 0 ? range.lo : Math.min(range.lo, this.lo);
    const hi = edge.heading < 0 ? range.hi : Math.min(this.count, Math.max(range.hi, this.hi));
    return { lo, hi };
  }

  /** The reader changed what is ON the page — opened a fold, expanded a cap, asked for the whole
   *  of a capped output. **The pin is dropped** (#185).
   *
   *  Growth the reader ASKED for is not the tail moving away from them; it is them choosing
   *  something to read. Parked at the tail, following, a fold opens BELOW them: nothing above them
   *  moves — which is the anchor doing exactly its job — and the page is simply taller than it
   *  was, so it is no longer at its tail. The follow rule then does its own job on that, converges,
   *  and scrolls away the very thing the click asked to see. Reported as: "the block unfolds
   *  downward correctly (anything above it is not moved), so now the page is no longer at the
   *  bottom. However, apparently the engine did not think so and immediately snaps the page to the
   *  bottom."
   *
   *  Unconditional, on purpose. A height test was considered and withdrawn by the owner: converge
   *  when the opened block is short, unfollow when it is tall, means the same click does two
   *  different things depending on the block, which nobody can predict from the outside. "It is
   *  just one scroll away to re-pin the tail, and feels natural."
   *
   *  This is NOT #165's rule and does not weaken it. #165 defers a converge while a GESTURE is in
   *  flight and keeps the pin, because there the tail really did move — new content arrived. Here
   *  nothing arrived; the reader reshaped the page themselves, and who caused the growth is the
   *  whole distinction. So every path where the growth is not the reader's keeps the converge it
   *  has today, which is why this could not be "delete the converge from `render`".
   *
   *  Safe to arm from any control without asking: unpinned, the only thing it does is release the
   *  click's intent (#190, below) — and every caller IS a click, on both pages. */
  readerReshaped() {
    // A reshape is not a scroll, and the click that caused it started the intent window (#190).
    // That used to matter: inside the window the correction was deferred as owed and then dropped,
    // and the reader was left in a pad thirteen thousand pixels below the content on the owner's
    // 1210-turn session — even "Show 2 more" did it. Nothing waits for the window now except the
    // tail and the estimates, and the pin is dropped right here, so there is no stamp to release.
    this.trace("reshaped", { wasFollowing: this.following });
    this.record("actions", { kind: "reshaped" });
    // The reader acted (a synthetic click fires no pointerdown, so nothing else would): a landing
    // they asked for is released, or every later measure would place the stale target instead of
    // the head they just toggled (§4.10).
    this.releaseHold();
    if (!this.following) return;
    this.following = false;
    this.followChanged();
    // A tail placement waiting for rest is void; `P` is re-read because from here the reader's own
    // position is the reference.
    this.pendingTail = false;
    this.unheard = null;
    this.syncPosition();
  }

  /** Rebuild what is mounted — a fold opened, a filter changed, the raw view — holding the
   *  reader's place: the same window (the tail's while following), every element built again.
   *  A rebuild that reflows code (`reflow`, a block's own wrap or size, #s985) holds what the reader
   *  could see before it, noted while the old elements still stand. One that draws rows out of sight
   *  otherwise too (`every`: all folds at once, the raw view) leaves no height known for the rows near
   *  the top (#s1361): the first process row, measured shut, stood 385px taller open. */
  rerender(options = {}) {
    if (!this.count) return;
    if (options.every) this.measuredNow.clear();
    const reflow = options.reflow ? this.noteReflow() : null;
    this.transact("render", { range: p0 => p0 && p0.source === "tail" ? this.rangeAtEnd() : { lo: this.lo, hi: this.hi }, dirtyFrom: 0, reflow });
  }

  gapToBottom() {
    return this.endTop() - this.frame.scrollTop();
  }

  /** The end the gaps, the tail and the follow verdicts read (#s987): the frame's furthest offset
   *  where that comes before the box's (`scrollHeight - clientHeight`) or where the frame is zoomed
   *  in, and the box's otherwise. On iOS with Safari's bars collapsed the document scrolls by the
   *  taller window (754 against the box's
   *  714 upright, 402 against 292 sideways), so the box's end is one no scroll reaches: read against
   *  it, the true end showed a gap of the bars' height, the page stopped following there and offered
   *  the jump again, which went to the same place. Zoomed in (`zoomedIn`, #s995) the furthest offset
   *  is the end too, though it lies past the box's: the document scrolls by the visual viewport's
   *  height there, and the box's end left the follower's view short of the document's end by what
   *  the zoom hides (511px at 3.714 on an iPhone 17 Pro), so each turn moved the view by that much.
   *  At scale 1 with the keyboard up (#s767) the box's end still decides, as it did: `innerHeight`
   *  there follows the finger through a drag (714, 640, 464, 279 in one), and following there was
   *  found whole. Zoomed in with the keyboard up, the zoom decides: the furthest end. */
  endTop() {
    const far = this.furthestTop();
    if (this.frame.zoomedIn && this.frame.zoomedIn()) return far;
    return Math.min(this.frame.scrollHeight() - this.frame.clientHeight(), far);
  }

  /** The furthest the offset can go, the bound of every write (#s767): the frame's own answer, which
   *  on iOS's document is not always `scrollHeight - clientHeight` (`documentFrame`'s `maxTop`). */
  furthestTop() {
    return this.frame.maxTop ? this.frame.maxTop() : Math.max(0, this.frame.scrollHeight() - this.frame.clientHeight());
  }

  /** Measured on the EVENT'S clock, never on the handler's (#156). A scroll event carries the
   *  time it was CREATED, and the handler can run much later because a long task on the main
   *  thread holds the queue. Measured on the classic page, which had the same bug: a 908ms
   *  handler lag turned the reader's own scroll into "560ms since input" — outside the window —
   *  so the page called it displacement and healed them back to the tail, throwing away 1400px
   *  they had just scrolled. On the event's clock that same scroll is -348ms from the input:
   *  created before the gesture that followed it. `dragging` still answers for a held thumb,
   *  which produces no input event of its own. */
  onScroll(event) {
    // Hidden, an offset the box lost is no move of the reader's (`laidOut`).
    if (!this.laidOut()) return;
    // Before the offset is read: the browser may clamp it as the held room goes.
    this.giveBackHeight();
    // #340, the glide's still test (#s947): every scroll event, of any kind, is the view moving. A
    // hidden box has no glide to time (the classic page's document is always laid out).
    if (this.glides) this.lastScrollAt = performance.now();
    // Where the engine believed the offset was before this event, read from what it knows (no
    // layout read): a move up from there is the reader's move up, which keeps following only at
    // the true end (#s524, the owner's #s542). The reader's input has usually made the engine forget
    // its writes by now, and `keepBelief` kept where they put the offset; an event read while a
    // smooth write travels (no input forgot it) is read against where it was last seen on its path.
    // With no belief yet (the first scroll after a load) the move is not taken as one up.
    const before = this.wrote && typeof this.wrote === "object" ? this.wrote.last : this.topBelief();
    // Where the last event the engine heard (or its own write since) left the offset, which no window
    // update moves: a glide's move is read from here (`glided`, #s1089).
    const seen = this.wrote == null ? this.topSeen : typeof this.wrote === "object" ? this.wrote.last : this.wrote;
    // And the furthest down a transaction read it since then (`transact`), which `P` may no longer say.
    const furthest = this.furthestRead;
    // One read, for the classification, kept as the engine's belief of the offset for the history
    // (`topBelief`): the reader's own scroll is the one move the engine does not make.
    const top = this.frame.scrollTop();
    // The browser reporting an earlier write of the engine's after a later one (#s568): not the
    // reader's, and nothing to classify or re-read. The later write's own event follows; taken as
    // the reader's, this one released a jump's hold and re-read `P` a turn early on an iPad.
    if (this.echoOf(top, event && event.timeStamp ? event.timeStamp : performance.now())) {
      this.trace("scroll:echo", { top: Math.round(top), to: Math.round(this.wrote) });
      return;
    }
    // The same echo after the reader's input made the engine forget its writes (`keepBelief`, #s524):
    // nothing to classify and no belief to move, or a move up merged into the later write's event
    // would read as one down from the echo, and an echo beyond the hold would let go of the end.
    // Any other event ends it, as one that reports the latest write ends `echoOf`'s (`latestHeard`):
    // what comes after it is the reader's.
    if (this.echoesAfterInput(top, event && event.timeStamp ? event.timeStamp : performance.now())) {
      this.trace("scroll:echo", { top: Math.round(top), afterInput: true });
      return;
    }
    // The offset from before a clamp the engine took as its own, reported once more after the clamp's
    // own event (#s1013, `clampEcho`): nothing to classify and no belief to move.
    if (this.clampEcho(top, event && event.timeStamp ? event.timeStamp : performance.now())) {
      this.trace("scroll:echo", { top: Math.round(top), clamp: true });
      return;
    }
    this.echoAfterInput = null;
    this.topSeen = top;
    this.furthestRead = null;
    // The event a transaction's unheard move waited for (`confirmFollow`): whatever wrote since,
    // what it says is classified below, and what waited for it may run.
    const waited = this.unheard;
    if (this.unheard) { this.unheard = null; if (this.pendingTail || this.estimatesPending) this.armRest(); }
    // The engine's own write (framework §4.1): `place` recorded what it wrote, and an event at that
    // offset is neither the reader's nor displacement — nothing to classify, nothing to re-read,
    // no window to update (the transaction that placed already mounted around `P`). Except the
    // event a held follower waited for (`transact`): the hold wrote the offset it reports, and the
    // event is the move's all the same.
    if (!(waited && waited.held) && this.ownScroll(top)) {
      this.trace("scroll:own", { top: Math.round(top) });
      this.afterScroll();
      return;
    }
    // A step the engine forgot may be what moved the view: where it is now is what is left of it (#s1456).
    if (this.sent) this.walks(this.sent, top);
    // Once: the write that puts the view back ends no step, so a second event past the place is the reader's.
    const over = this.runsOver(top);
    this.cut = null;
    if (over) {
      this.trace("flight:over", { top: Math.round(top), to: Math.round(this.wrote) });
      this.transact("flight", { spontaneous: true, commanded: true });
      this.afterScroll();
      return;
    }
    this.forgetWrites();
    // Theirs: a landing they asked for is theirs to leave (§4.10).
    this.releaseHold();
    const at = event && event.timeStamp ? event.timeStamp : performance.now();
    const user = this.dragging || at - this.lastInputStamp < this.userIntentMs;
    if (user && (before == null || Math.abs(top - before) > 0.5)) this.lastMovedInput = this.lastUserInput;
    // #s978: a touch glide's first move. Where the offset stood before it is where the glide began,
    // so its first update knows which way it heads (`keepLeadingEdge`).
    if (!this.glideEdge && before != null && this.absorbCorrections()) this.glideEdge = { far: before, heading: 0 };
    const gap = this.gapToBottom();
    // Past the end, the lowest end of this stretch (a turn landing under the finger raises the end, and
    // the band springs back to the one it knew) and the furthest the band reached; above that end, or
    // below that reach by more than the hold (reading into what landed, #s631), the stretch is over.
    if (gap < -1) {
      this.springEnd = this.springEnd == null ? top + gap : Math.min(this.springEnd, top + gap);
      this.springPeak = this.springPeak == null ? top : Math.max(this.springPeak, top);
    } else if (this.springEnd != null && !this.springsBack(top)) this.springEnd = this.springPeak = null;
    // A move up that stays at or below that end is the rubber band springing back, and a follower
    // keeps following through it whatever the gap (#s631): a turn that landed under the finger made the
    // gap, its tail placement waits for the touch, and the band is not the reader leaving.
    const spring = this.springsBack(top);
    // Nor is a pinch's move up the reader heading up (#s995): zooming out at the end moves the offset
    // up with the view's bottom held on the document's end, and a follower is judged by where the
    // pinch leaves the view, within the hold, so an `innerHeight` a frame behind the visual viewport
    // does not let go. Zoomed in, the follower's end is the furthest, and before it was the rubber
    // band that carried them through.
    const up = before != null && top < before - 0.5 && !spring && !this.pinching;
    // A reader not following acquires the end only where the offset can go no further (#s989). Zoomed
    // in on iOS the document scrolls past the box's end (by `innerHeight`, `furthestTop`): a spread at
    // the end moved the offset 119px past it, the visual viewport still 80px short of the document's
    // end, and read against the box's end the finger that spread acquired it, so the next turn carried
    // the reader's search hit off the top. A follower's end is `endTop`'s, which the tail writes: the
    // furthest zoomed in (#s995), the box's with the keyboard up. A frame with no end of its own
    // (`maxTop`) ends at the box's.
    const reach = this.following || !this.frame.maxTop ? gap : this.frame.maxTop() - top;
    // Nor does a pinch acquire it, wherever it leaves the offset (`pinching`): with the fingers at the
    // foot of the screen the zoomed view stays on the document's end, and the walk's spread there read
    // 1px short of the furthest end on its first scroll. A pinch is the reader zooming, never asking for
    // the end; a follower's pinch is judged by where it leaves the view, within the hold, whichever way
    // it moves (`up`, #s995).
    // #s1089: the momentum of the reader's own fling is their move too. A fling glides on with no
    // input behind it, so once the intent window has closed its scroll events are no one's by the
    // clock (`user`), and one that carried a reader not following onto the true end took nothing: the
    // next turn left them 3,493px above it on an iPhone, where a finger pushing to the end took the pin.
    // So, for a reader not following only, a move DOWN made while the touch glide lasts is judged as
    // the reader's: at the true end it takes the pin, anywhere short of it nothing. Only down: a clamp
    // as the page got shorter pulls the offset up onto the end, and while a glide lasts a move across a
    // relayout is counted the reader's (`movedByReader`), so the transaction does not take that clamp
    // as its own (#s1004). Nor a pinch (#s989). A follower's glide is judged as before.
    // The move is read from the offset the event before reported (`seen`), not from `P`: on iOS the
    // window update about 1ms after each event reads the offset already moved to what the next event
    // reports, and re-reads `P` there, so read against `P` most of a glide's frames were no move and
    // its arrival took the pin only after a skipped frame (19 of 30 on an iPhone). Nor may it be a move
    // up from the furthest a transaction read the offset since that event (`furthest`), or from `P`
    // (`before`): a transaction that read the offset a frame ahead and then laid the page out shorter
    // (units at the end measured under their estimates) had the browser clamp the offset onto the new
    // end inside it, and re-read `P` there, so the clamp's event, which comes after, is level with `P`
    // and down from the event before. That is #s1004's clamp, and it takes nothing. In iOS's order
    // the transaction's read is the next event's offset, so a glide's frames still count.
    const ceiling = furthest != null && before != null ? Math.max(furthest, before) : before;
    const glided = !user && !this.following && !this.pinching && this.gliding() && before != null && seen != null && top > seen + 0.5 && top >= ceiling - 0.5;
    // Nor does a reader acquire it on a page laid out again since the engine last read where they are
    // (#s1387): a column that widens makes the page shorter, and the browser pulls the offset onto the
    // new end. A wheel in the frame of the widening had that pull heard as the reader's own scroll to
    // the end, 40px or 300px above it: the page followed from then on, and the row they were reading
    // went. The transaction that takes the new layout says where they are; their next move decides. Nor
    // from there on by what the page does as it settles, inside the window of the input before it: held at
    // their row, they still stand on the end, and each height that comes in moves the offset once more. An
    // input after the pull that moves the view, a Tab too (`readerLeft`), is their own again; one that pushes
    // at the end moves nothing and comes through no scroll event (`takeEnd`). Nor by the last pixel there: the
    // pull may leave one below them, and a wheel sideways over a code block, or the rest of a flick through a
    // box, takes the page down it. Who stood on the end before a scroll and does after it asks by the push alone.
    const stays = this.leftOnEnd && !this.dragging && before != null && Math.max(reach, reach + top - before) <= this.slacks.acquire;
    const relaid = !this.following && (stays || (!!this.position && this.relaidSince(this.position)) || (!this.dragging && Math.max(this.lastMoveInput, this.lastMovedInput) <= this.pulledAt));
    const verdict = this.following && spring ? "none" : !this.following && (this.pinching || relaid) ? "none" : classifyScroll(this.following, user || glided, reach, this.slacks.acquire, this.slacks.hold, this.slacks.heal, up);
    // What they were refused here a push down may still ask for (`takeEnd`); a move of their own ends that.
    if (relaid && reach <= this.slacks.acquire) this.leaveOnEnd();
    else if (user && !relaid) this.leftOnEnd = false;
    this.trace("scroll", { user, up, spring, pinch: this.pinching, relaid, verdict, gap: Math.round(gap), reach: Math.round(reach), lag: Math.round(at - this.lastInputStamp), glide: glided });
    if (verdict === "follow" || verdict === "unfollow") {
      this.following = verdict === "follow";
      this.followChanged();
    }
    // A glided move (down, by a reader not following) is saved as the finger's is (#s1089): the pin it
    // took is remembered for a reload. A fling up that outlasts the window still saves nothing (#s667).
    if (user || glided) this.scheduleRemember();
    else if (verdict === "heal") this.convergeBottom();
    // This scroll moved the reader, and that is all it does to `P` (framework I1): the position
    // keeps the offset it was read at, so what they scrolled since is known to the pixel without a
    // read, and the window update below re-reads it: deferred, once per batch of scroll events
    // rather than per event, while the window still covers the reader, and at once when it does not.
    // Nothing is owed and nothing is dropped (#138): a correction that
    // reads where they are now replays nothing.
    this.afterScroll();
    // A scroll past the window, into a pad, gets its window now, in this event, not after the
    // frame (#s626). The observer delivers after the frame's scroll events: a size report in this
    // frame found the reader in the pad and mounted the window inside its delivery, which moved the
    // content's height under observers whose turn had passed, and Chrome reported a ResizeObserver
    // loop. Mounted here, the frame's layout and its reports take the new window in one round. That
    // holds for a move heard as a scroll event before the frame's reports; a move made after them in
    // the same frame (a `scrollTo` from a frame callback, a clamp as the content shrinks) still meets
    // a report first, and the report mounts the window as before.
    if (!this.viewportMounted()) {
      this.pendingScroll = false;
      this.updateWindow();
      return;
    }
    if (this.pendingScroll) return;
    this.pendingScroll = true;
    setTimeout(() => {
      if (!this.pendingScroll) return;
      this.pendingScroll = false;
      this.updateWindow();
    }, 0);
  }

  /* ── moves the reader asked for (framework §4.10) ──
   * A jump, a page, a reveal, a restore, a drag tick, the pill. Each is a transaction, not a
   * correction: `P` set to the destination, the window around it, the one write, and then what the
   * scroll event the own-write guard swallows would have done — the memory, and the follow decision
   * the classic page stated (#94, #103): keep the pin within the hold slack when it was held,
   * acquire it only at the true end — except a move passed `pin: "acquire"` (a turn step, #s487, the
   * owner's #s502), which acquires or keeps it only at the true end, and a move passed `pin: "drop"`
   * (a search's or a filter's step, #s762), which keeps it nowhere. Intent is the PAGE's to stamp (`intent: true` exactly where
   * the old code stamped) and is never invented here: the rendering audit reaches the fold hold
   * and the sliver nudge by synthetic click, and v1.254.0 is what an invented stamp did there. The
   * two re-land loops and the classic page's 2s `holdLanding` timer are the hold `syncPosition`
   * keeps: the target stays where it landed through everything that settles under it, until the
   * reader moves. */

  /** The bookkeeping every commanded move shares. */
  command(cause, position, options = {}) {
    if (!this.count || !position) return false;
    // The page's stamp forgets the engine's writes, as the reader's input does (`markIntent`). A
    // command that then writes nothing leaves the offset at the latest of them, and where no scroll
    // event has reported it yet, its event is still coming: it is kept for that (`keepUnheardWrite`,
    // #s1081).
    const unheard = options.intent ? this.unheardWrite() : null;
    if (options.intent) this.markIntent();
    // The history (design/viewport-history.md §2.1): the move the page asked for, with its target.
    this.record("actions", { kind: cause, index: position.index == null ? null : position.index, key: position.key == null ? null : position.key, top: position.top == null ? null : Math.round(position.top), offset: position.offset == null ? null : Math.round(position.offset), intent: !!options.intent, smooth: !!options.smooth });
    if (options.smooth) this.stepAt = performance.now();
    const wasFollowing = this.following;
    // A jump is the reader choosing a place (I1); `positionFor` would answer the tail otherwise.
    if (wasFollowing) this.following = false;
    this.pendingTail = false;
    this.unheard = null;
    this.transact(cause, {
      position,
      commanded: true,
      smooth: !!options.smooth,
      range: p0 => this.rangeFor(p0),
      dirtyFrom: options.dirtyFrom,
      fields: Object.assign({ intent: !!options.intent, smooth: !!options.smooth }, options.fields || {}),
      // Once it has run — now, or after the transaction a page callback issued this from inside.
      // Decided once, at the destination (the offset a smooth write is still travelling to), and
      // announced only if it changed, so a jump to the end does not flip the pill twice.
      after: () => {
        if (unheard) this.keepUnheardWrite(unheard);
        // A landing a further command refines in the same task (the search walk's, §4.11) does
        // not decide: the pin is what it was, and the refining command decides once.
        if (options.decide === false) { if (this.following !== wasFollowing) this.following = wasFollowing; this.scheduleRemember(); return; }
        // Hidden, there is no gap to read (`laidOut`, every size 0): the jump is the reader choosing
        // a place, and the pin stays dropped. The end is `follow`, which reads no gap.
        if (!this.laidOut()) {
          if (wasFollowing) this.followChanged();
          this.scheduleRemember();
          return;
        }
        const top = this.inFlight() ? this.wrote.to : this.readTop();
        const gap = this.endTop() - top;
        // A turn step (`pin: "acquire"`, #s487, the owner's #s502) keeps the pin only where a jump
        // to the end would take it, at the true end: a step back from the end can land within the
        // hold slack, and a pin kept there let the tail's converge take the reader back to the end.
        // A search's or a filter's step (`pin: "drop"`, #s762) keeps it nowhere, the true end
        // included: the reader asked for that hit, and with the pin kept the next turn the session
        // tailed carried it off the top (measured on an iPhone, 7 of 8 steps at the end of a live
        // session out of view 0.6 s later).
        const following = options.pin === "drop" ? false : wasFollowing && options.pin !== "acquire" ? gap <= this.slacks.hold : gap <= this.slacks.acquire;
        if (following !== this.following) this.following = following;
        if (following !== wasFollowing) this.followChanged();
        this.scheduleRemember();
      },
    });
    return true;
  }

  /** The anchor form for a landing: item `index` (or the item carrying `key`), its row `block`
   *  when given, sitting `top` px below the viewport's top; the model form as the fallback, which
   *  is what `streamTop() + P()[i] − top` computed on the classic page. */
  landingAt(index, key, top, block) {
    const position = { source: "anchor", key, index, top, block: null, blockTop: 0, at: null, commanded: true, fallback: { source: "model", index, offset: -top, at: null } };
    // `offsetOf` reads `blockTop` when the row resolves and `top` otherwise (a row not rendered
    // lands its item's top there instead).
    if (block != null) { position.block = String(block); position.blockTop = top; }
    return position;
  }

  /** Land item `target.index` (or the item carrying `target.key`) — its row `target.block` when
   *  given — `target.top` px below the viewport's top. `options`: `intent`, `dirtyFrom`,
   *  `smooth`, `decide: false` for a landing another command refines in the same task,
   *  `pin: "acquire"` for a move that keeps the pin only at the true end (a turn step, #s487), and
   *  `pin: "drop"` for one that keeps it nowhere (a search's or a filter's step, #s762). */
  jumpTo(target, options = {}) {
    const index = target.index != null ? target.index : this.indexOfIdentity(target.key);
    if (index < 0 || index >= this.count) return false;
    const key = target.key != null ? target.key : this.identityAt(index);
    return this.command("jump", this.landingAt(index, key, target.top || 0, target.block), options);
  }

  /** The anchor for an element inside the run, translated so the ELEMENT's top lands at `top`:
   *  `offsetOf` places the row (or the item), and the element sits some way below it. */
  anchorOn(element, top) {
    const item = element && element.closest ? element.closest("[data-unit-key]") : null;
    if (!item || !this.mount.contains(item)) return null;
    const index = Number(item.dataset.unitIndex);
    const row = element.closest("[data-block-index]");
    const holder = row && item.contains(row) ? row : item;
    const shift = element.getBoundingClientRect().top - holder.getBoundingClientRect().top;
    return this.landingAt(index, item.dataset.unitKey, top - shift, holder === row ? row.dataset.blockIndex : null);
  }

  /** Is the view on its way to where the last step put it, as the browser has it (#s1456)? A key makes the engine forget. */
  travels() { return !!this.sent; }

  /** A step of `j` (`by` 1) or `k` (-1) past the heads mounted (#s1456): the next item that way with a head (`hasHead`) is
   *  mounted, and its first head, or its last for `k`, stands `top` px down the view at once. Answers that head for the page
   *  to focus, or null, with nothing moved, where there is none before the session's end or before a turn that isn't
   *  loaded: a head in there would be passed over. `heads` finds the heads in an item. */
  stepBeyond(by, heads, top) {
    let index = by > 0 ? this.hi : this.lo - 1;
    while (index >= 0 && index < this.count && !this.placeholderAt(index) && (this.skipAt(index) || !this.hasHead(index))) index += by;
    if (index < 0 || index >= this.count || this.placeholderAt(index)) return null;
    // The head's own place in the item is known once it is mounted: the second command puts it on the line, and decides.
    this.jumpTo({ index, top }, { intent: true, decide: false });
    const item = [...this.mount.children].find(child => Number(child.dataset.unitIndex) === index);
    const shown = item ? [...item.querySelectorAll(heads)].filter(head => head.offsetParent !== null) : [];
    const head = shown[by > 0 ? 0 : shown.length - 1] || null;
    this.reveal(head || item, { top, intent: true });
    return head;
  }

  /** Bring `element` to `top` px below the viewport's top. The page keeps its own "already on
   *  screen" tests; the engine writes or does not. */
  reveal(element, options = {}) {
    const position = this.anchorOn(element, options.top || 0);
    return position ? this.command("reveal", position, options) : false;
  }

  /** The model form of a raw offset: the item whose span it falls in, and how far into it. */
  modelAt(y) {
    const rel = y - this.contentTop();
    const index = Math.max(0, Math.min(this.indexAt(rel), this.count - 1));
    return { source: "model", index, offset: rel - (this.prefix[index] || 0), at: null };
  }

  /** Move to a raw offset (a restore to a remembered `y`). Never held: a model position is one
   *  the sums shift under. */
  scrollTo(y, options = {}) {
    if (!this.count) return false;
    return this.command("move", this.modelAt(Math.max(0, y)), options);
  }

  scrollBy(dy, options = {}) {
    // Hidden, the offset and the viewport's height read 0 (`laidOut`): there is nothing to move from.
    if (!this.laidOut()) return false;
    return this.scrollTo(this.frame.scrollTop() + dy, options);
  }

  /** PageUp / PageDown: most of a viewport. */
  pageBy(direction, options = {}) {
    return this.scrollBy(direction * Math.round(this.frame.clientHeight() * 0.85), options);
  }

  /** The page is about to change the DOM in place — a fold toggling (#138) — and the reader must
   *  see nothing move: one transaction, `P` read where they are, the page's mutation, a measure,
   *  the placement. The classic page's own rule was "keep the clicked head where it was", which is
   *  this whenever the head is on screen (its row is the reader's row or below it, and nothing
   *  between them changes) and held NOTHING when the head was above the viewport — a head's top
   *  does not move when its body grows below it, so the page's `scrollBy(y1 − y0)` wrote zero and
   *  the engine's measure held the reader's own row. Holding the head there instead moved a
   *  reader parked under a nested record by its whole growth (299px, the #176 case). Not a
   *  landing: nothing is held afterwards. */
  holdThrough(mutate) {
    return this.transact("hold", { mutate, measure: true });
  }

  /** The reader asked for the end (the pill, End, a session opening at its tail): the pin set,
   *  the commanded converge — the one that does not wait for rest (#165) — the page told, the
   *  memory written. */
  follow(options = {}) {
    // Asked for by the reader, it takes them elsewhere (`readerLeft`, #s1336). It is no input that moves
    // the view, as a jump's stamp is: the engine moves it, and where the browser then clamps the offset
    // (a phone turned just after), that read as the reader leaving the end they had asked for (#s1370).
    if (options.intent) this.lastMovedInput = performance.now();
    this.record("actions", { kind: "follow", intent: !!options.intent });
    // The pin is set even before there is anything to converge on (a live page opening ahead of
    // its first records, #196 stage 4: bailing on an empty page left every fresh classic open
    // unpinned): the first records that arrive find it set and converge.
    this.following = true;
    this.pendingTail = false;
    this.unheard = null;
    this.followChanged();
    this.convergeBottom(true);
    this.remember();
    return true;
  }

  /** Sit on the tail (framework §4.5): mount the end's window and place the end. What the
   *  heights under it do AFTER this — an image arriving, a font, an estimate replaced — the
   *  observers hear, and each is a transaction that places the tail again; the seven timed passes
   *  this used to run are that, driven by what actually changed. `commanded` is the reader asking
   *  for the end — the jump-to-end pill, a keyboard End, a session opening at its tail. That click
   *  stamps input like any other, so without it the one converge the reader ASKED for would be the
   *  one that waited (#165). */
  convergeBottom(commanded) {
    if (!this.following || !this.count) return;
    this.transact("converge", { range: () => this.rangeAtEnd(), commanded: !!commanded, fields: { commanded: !!commanded, gap: Math.round(this.gapToBottom()) } });
  }

  /** The layout changed under everything: a pane opened, the font arrived, the window resized.
   *  What that does to a height is not "unknown" — a block of text is about as tall as its
   *  measure is narrow — so a width change SCALES the remembered heights (#132 step 4) rather
   *  than throwing them away and falling back to per-kind floors, which shrinks the page under
   *  the reader until they have scrolled through it again. The mounted ones are corrected
   *  exactly by the observer a frame later; only the invisible groups keep the guess. A change
   *  that is not a width change (a font) has no ratio to apply, and there the old rule stands.
   *
   *  The ratio alone cannot tell the two apart under `WIDTH_STEP` (#s513): a font step at an
   *  unchanged width reads 1, and so does a window resize that moved the column by a few pixels or
   *  only its height. So the caller says which it is. With `widthOnly` (a window resize, a column's
   *  own observer, a pane's layout) every ratio is a width change, and the heights are scaled by it
   *  however small it is: an edge dragged slowly sends many steps each under 1%, and keeping the
   *  heights at each would leave them stale by the whole drag. At a ratio of exactly 1 (the height
   *  alone) they are kept as they are. The transaction runs either way: a taller window needs its
   *  rows mounted, and a pinned view its tail. Without `widthOnly` (a filter that opens folds, a
   *  text size) the heights are relearned under the step, as before. With no width to compare
   *  (`ratio` 0), nothing says what the heights were measured at, and they are relearned either
   *  way. The state says what was done (`did`: scale, width, clear). */
  remeasure(options = {}) {
    // Hidden, there is no width to scale to (`laidOut`): the heights stay as measured, for the width
    // the view comes back at.
    if (!this.laidOut()) return;
    const width = this.mount.getBoundingClientRect().width;
    const ratio = this.lastWidth && width ? this.lastWidth / width : 0;
    this.lastWidth = width || this.lastWidth;
    const did = !ratio ? "clear" : Math.abs(ratio - 1) > WIDTH_STEP || (options.widthOnly && ratio !== 1) ? "scale" : options.widthOnly ? "width" : "clear";
    this.transact("remeasure", {
      mutate: () => {
        if (did === "scale") { this.scaleHeights(ratio); this.scaleGuesses(ratio); } else if (did === "clear") { this.clearHeights(); this.resetGuesses(); }
      },
      range: p0 => this.rangeFor(p0),
      dirtyFrom: 0,
      // The page is already laid out anew: `P` is not read from it (#s886, `relaidSince`).
      relaid: true,
      // A step that reflowed code noted what the reader could see before the page moved (#s985).
      reflow: options.reflow || null,
      // Six places: a slow drag's ratios are each near 1 and multiply to the column's widths, so a
      // product of ratios rounded to three would drift from them (#s513).
      fields: { ratio: Math.round(ratio * 1e6) / 1e6, did },
    });
  }

  scheduleRemember() {
    clearTimeout(this.rememberTimer);
    this.rememberTimer = setTimeout(() => this.remember(), this.rememberMs);
  }
}

/** How a scrolling element stands sideways (#s1186), for the export. */
const sidewaysOf = el => ({ scrollLeft: Math.round(el.scrollLeft), scrollWidth: el.scrollWidth, clientWidth: el.clientWidth });

/** End a scroller's own smooth scroll where it is, and say where (#s1411): a write of the offset it stands at. */
const stopScrollOf = el => { const top = el.scrollTop; el.scrollTop = top; return top; };

/** The element-scroller frame: a div that scrolls its own content. */
/** The same contract over the DOCUMENT scroller (#140 step 4). The classic page scrolls the page
 *  itself, not a box inside it, and the differences are all real ones rather than aliases:
 *  `viewportTop` is 0 because the document's own client box IS the viewport; the events are on
 *  `window`, since `scroll` does not fire on `document.scrollingElement`; and a pointer on the
 *  document's scrollbar lands on `<html>`, which is the scrolling element itself — the same test
 *  `elementFrame` makes, but its target is the one the document reports. */
function documentFrame() {
  const el = () => document.scrollingElement || document.documentElement;
  return {
    scrollTop: () => el().scrollTop,
    // The frame's ONE write (framework I2, §4.10): an assignment, or the browser's own animation
    // toward the same offset when the engine asks for a smooth move.
    scrollTo: (y, smooth) => { if (smooth) window.scrollTo({ top: y, behavior: "smooth" }); else el().scrollTop = y; },
    stopScroll: () => stopScrollOf(el()),
    clientHeight: () => el().clientHeight,
    sideways: () => sidewaysOf(el()),
    scrollHeight: () => el().scrollHeight,
    // The furthest the document's offset can go, the bound of every write (#s767): not always
    // `scrollHeight - clientHeight` on iOS, which scrolls the document by `innerHeight`. Measured on
    // iOS 27 at #s767's holds: zoomed out below 1, 723 where the box is 714, so a write at the box's
    // end went 9px past it and bounced; zoomed in, 237 where it is 292, and the keyboard up sideways,
    // 223, each letting the offset go further. Measured on an iPhone 17 Pro with Safari's bars
    // collapsed (#s987): 754 where the box is 714 upright, 402 where it is 292 sideways. A desktop's
    // `innerHeight` also holds a horizontal scrollbar, which the box does not, so the box's height
    // bounds it there. A visual viewport more than a pixel taller than the box is the window's own
    // height, and the document scrolls by it: zoomed out below 1, or, where no scrollbar takes room
    // (the window no wider than the box: iOS, Android), the browser's bars collapsed. Where a
    // scrollbar does take room the box decides at scale 1 whatever the visual viewport says: Chrome's
    // holds no scrollbar (box 742, visual viewport 742, `innerHeight` 757), and one that held it
    // would put the end a scrollbar short of the true one, with the gap reading none. A window wider
    // than the box by more than a scrollbar takes is zoomed out, whatever its scale says (#s1028):
    // Safari's fast pinch out overshoots below 1 with `scale` held at 1, the visual viewport 986 where
    // the box is 714 and the window wider with it; read as a scrollbar's room, the end was the box's,
    // 90px above the offset the view showed the document's end from, and the follower let go there.
    maxTop: () => {
      const box = el().clientHeight, inner = window.innerHeight || 0, vv = window.visualViewport;
      const wider = (window.innerWidth || 0) - el().clientWidth;
      const scrollbar = wider > 1 && wider <= SCROLLBAR_ROOM;
      const seen = vv && vv.height > box + 1 && (vv.scale < 1 || !scrollbar) ? Math.ceil(vv.height) : box;
      return Math.max(0, el().scrollHeight - (inner > 0 ? Math.min(inner, seen) : seen));
    },
    // Zoomed in by the reader's pinch (#s995): the visual viewport's scale over 1. There the document
    // scrolls by the visual viewport, and its furthest offset is the end the follower is kept at
    // (`endTop`). That rests on the offset reaching `maxTop` wherever `innerHeight` is shorter than
    // the box, as iOS's Safari does (measured, #s767, #s989), and as the reach a reader not following
    // acquires at already assumes. A desktop's pinch zoom keeps `innerHeight` the window's, so its end
    // stays the box's. Zoomed in with the keyboard up, the furthest end decides as well.
    zoomedIn: () => { const vv = window.visualViewport; return !!vv && vv.scale > 1.001; },
    viewportTop: () => 0,
    // The document is always laid out.
    laidOut: () => true,
    on: (type, fn, options) => window.addEventListener(type, fn, options),
    // A pointer on the DOCUMENT's scrollbar lands on the scrolling element itself. It must NOT
    // also accept `body`: the classic page centres `.layout` at max-width 1160px (export.css:338),
    // so on any wider window the left and right GUTTERS are body — and treating a gutter click as
    // a thumb grab would put the page in drag mode, where `onScroll` calls every scroll the
    // reader's and the drag-select auto-scroll would silently unpin a followed view. Where a
    // classic scrollbar reserves a gutter the coordinate test catches it; where an overlay one
    // does not (macOS), it sits over the scrolling element and the target test does.
    isScrollbarTarget: event => event.target === el()
      || (event.clientX != null && event.clientX > document.documentElement.clientWidth),
  };
}

/** The keys a browser scrolls a box with, natively. Bound here only while no control has the
 *  focus; `inputMovesView` reads them as a move of the reader's wherever they land, but Space on a
 *  button, a summary, a select or a `role=button` (#s905). */
const NATIVE_SCROLL_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

function elementFrame(scroller) {
  return {
    scrollTop: () => scroller.scrollTop,
    scrollTo: (y, smooth) => { if (smooth) scroller.scrollTo({ top: y, behavior: "smooth" }); else scroller.scrollTop = y; },
    stopScroll: () => stopScrollOf(scroller),
    clientHeight: () => scroller.clientHeight,
    sideways: () => sidewaysOf(scroller),
    maxTop: () => Math.max(0, scroller.scrollHeight - scroller.clientHeight),
    scrollHeight: () => scroller.scrollHeight,
    viewportTop: () => scroller.getBoundingClientRect().top,
    // A box inside a page can be hidden (its host's `hidden`, #s464, or a hidden ancestor): it then
    // has no box at all, and every size in it reads 0.
    laidOut: () => scroller.clientWidth > 0 || scroller.clientHeight > 0,
    on: (type, fn, options) => scroller.addEventListener(type, fn, options),
    // A key is the reader's input where the browser sends it. With the focus inside the box it
    // passes through the box, and is heard there as every other input is. A click on the
    // transcript's text leaves the focus on the page's body, and the browser still scrolls the box
    // with a key from there, since it scrolls the box the last press landed in (WebKit and Chrome),
    // but that key never passes through the box: a follower's Page Up was read as the browser's move
    // and undone (#s431, the iOS Simulator walk). So a key on the body is heard at the window too,
    // as the reader's only when the browser scrolls with it, the last press on the page landed in
    // the box, and no handler took it (`defaultPrevented`, read in the bubble phase, after the
    // page's own). Any other key there (the page's `+`, `\` folding the list), one after a press
    // elsewhere (the browser scrolls that box, or nothing), and one a host's keymap took are no move
    // of the reader's in this box (the review of 500ae62b).
    //
    // The box ITSELF with the focus (a page may make it focusable, as the app shell does on a
    // mouse's press, #s488) is the body's case, not a control's: the browser scrolls it with a
    // scroll key nothing took, and any other key there is the page's, so it is heard by the body's
    // rule, without the press, which the focus stands in for.
    onKey: (fn, options) => {
      scroller.addEventListener("keydown", event => { if (event.target !== scroller) fn(event); }, options);
      const doc = scroller.ownerDocument, win = doc?.defaultView;
      if (!win) return;
      let pressedInside = false;
      win.addEventListener("pointerdown", event => { pressedInside = !!event.target?.nodeType && scroller.contains(event.target); }, { passive: true, capture: true });
      win.addEventListener("keydown", event => {
        const target = event.target;
        if (event.defaultPrevented || !NATIVE_SCROLL_KEYS.has(event.key)) return;
        if (target === scroller || (pressedInside && (target === doc.body || target === doc.documentElement))) fn(event);
      }, { passive: true });
    },
    // A pointer that lands on the scroller ITSELF is on its scrollbar OR in a GUTTER: content
    // lands on a descendant, but a centred child leaves the scroller's own background exposed on
    // both sides, and `.transcript-inner` is `margin: 0 auto` inside `min(880px, 100% - 76px)`.
    // Reading a gutter press as a thumb grab puts the engine in drag mode for as long as the
    // button is held — where every scroll counts as the reader's and no anchor is held at all —
    // which is the whole of a drag-select. So the target test stays and a coordinate band is
    // added: a scrollbar sits against the inline end whichever kind it is. `clientWidth` EXCLUDES
    // a classic scrollbar's gutter and INCLUDES an overlay one (macOS), and the 20px band covers
    // both without a media query. (#140 step 4 — the twin of `documentFrame`'s predicate, which
    // wrongly accepted `body` for the same reason, found on the other page.)
    isScrollbarTarget: event => {
      if (event.target !== scroller) return false;
      if (event.clientX == null) return true;
      return event.clientX > scroller.getBoundingClientRect().left + scroller.clientWidth - 20;
    },
  };
}

/**
 * TEST KNOB — `?mountall=1` mounts every item and turns the virtual window off (#232).
 *
 * A parity audit cannot accept "it was not mounted" as an answer: two pages that render the same
 * session must be comparable record by record, and on the app shell only the window's slice is in
 * the DOM. Rather than teach the audit to walk and stitch — which measures the WALK as much as the
 * rendering, and quietly hides a record that only fails when mounted mid-scroll — the page is
 * asked to render the lot.
 *
 * It is a knob and not a mode: mounting a real session's thousands of records means every fold,
 * every code pane and every image at once, which is how a tab runs out of memory. Only a fixture
 * small enough to hold whole should ever ask. Off unless the parameter is present, so no reader
 * reaches it by accident.
 */
function mountEverythingRequested(search) {
  try {
    const query = search != null ? search : (typeof location !== "undefined" ? location.search : "");
    return new URLSearchParams(query).get("mountall") === "1";
  } catch (_) {
    return false;
  }
}

export { GLIDE_STILL_MS, GLIDE_STILL_READ_MS, mountEverythingRequested, prefixSums, indexAt, rangeForScroll, rangeAround, clampRange, padHeights, heightChanged, HeightGuess, correction, firstVisible, classifyScroll, itemHeight, VirtualWindow, elementFrame, documentFrame, traceWanted, inputMovesView, pinchAfter, wheelKeepsWrites };
