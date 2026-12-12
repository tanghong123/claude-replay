import { clampPrompts, renderUnit } from "./components.js";
// The window's arithmetic — the sums, the search, the ranges, the pads, the anchor correction,
// the follow rule — is the shared module's (#107, html/shared/virtual-window.js): one set of
// scroll rules for both pages. What reads layout and what writes the DOM stays here.
import { GLIDE_STILL_MS, GLIDE_STILL_READ_MS, VirtualWindow, elementFrame, mountEverythingRequested } from "./shared/virtual-window.js";
import { renderMermaid } from "./shared/mermaid.js";
import { placeholderUnit } from "./view-model.js";
import { backend } from "./backend.js";

export function revealNavigationContext(units, index, state, recordIndex, reveal = "record") {
  const unit = units[index];
  if (!unit) return;
  if (unit.type === "user" && reveal !== "turn") state.promptExpanded.add(unit.key);
  if (unit.type === "process") {
    state.processFolds.set(unit.key, false);
    state.processExpanded.add(unit.key);
    const target = unit.views.find(item => item.index === recordIndex)?.view;
    if (target?.id && target.t !== "assistant") state.folds.set(target.id, false);
    // A navigated-to record shows whole: every cap in it opens (#108), so a search hit or a
    // deep link behind "⋯ N more lines" is on screen, as the classic page's revealMark does —
    // and for a search or a deep link the records NESTED in it open too, folds and caps (#100):
    // a hit on line 55 of a Read inside an activity is inside a closed row with a closed cap.
    if (target?.id && state.capOpen) state.capOpen.add(`${target.id}:*`);
    if (reveal === "search" || reveal === "hash") {
      const openAll = view => { for (const child of view?.children || []) { if (child?.id) { state.folds.set(child.id, false); state.capOpen?.add(`${child.id}:*`); } openAll(child); } };
      openAll(target);
    }
  } else if (reveal === "turn") {
    const process = units[index + 1];
    if (process?.type === "process" && process.turn === unit.turn) {
      state.processFolds.set(process.key, false);
      state.processExpanded.add(process.key);
    }
  }
}

// This adapter carries the original viewer's three scroll invariants into the demo's
// `.transcript` scroller: incremental materialization, DOM-identity anchoring, and an
// explicit follow mode changed only by user input.
import { applyViewChoices, parseViewMemory, serializeViewMemory, viewChoices, viewMemoryKey } from "./view-memory.js";

// Rule 5 (#107 step 3), as #184 amends it: estimate CLOSE, and let the floor stand only while
// there is nothing to learn from. The numbers below are still floors — a prompt is at least one
// line in its card, an assistant note the same, a process at least its head row — but a floor is
// now the SEED of a running mean (`HeightGuess`, one per kind, kept by the engine since #196
// stage 3), not the answer. The original rule said
// estimate UNDER because learning a real height then only grows the page BELOW the reader; what
// it missed is that a floor MAXIMISES the gap between guess and truth, and that gap is exactly
// what displaces a reader when a run mounted above them is measured (#180 measured 2355px and
// 2854px of drift here for a 900px request). The shell before #107 guessed 132px for everything,
// which was the wrong side of the old rule and the wrong distance from this one.
// The tail-first open's pending card (#314) is a kind of its own: its 84px (a 64px minimum and its
// margins) used to fall through to the process mean, which it then taught (#s277).
const ESTIMATES = { user: 44, assistant: 40, process: 34, pending: 84 };
const ESTIMATE = 34;
const REMEMBER_MS = 250;
const OVERSCAN = 1500;
const HOLD_SLACK = 80;
const ACQUIRE_SLACK = 2;
const USER_INTENT_MS = 320;
// #340: how long the view must go without a scroll event before it may be still, and how far apart
// the two reads that confirm it are: the engine's `GLIDE_STILL_MS` and `GLIDE_STILL_READ_MS`, one
// pair for both pages' glides (#s955). A fling on iOS goes on for seconds after the finger lifts
// with no input behind it, only scroll events, and the main thread can go 100ms without delivering
// one while the glide carries on in the compositor, so quiet alone is not enough: two reads must agree.
const STILL_MS = GLIDE_STILL_MS;
const STILL_READ_MS = GLIDE_STILL_READ_MS;
// #s759: how far below the stuck head of its process group a jump lands a record: as far as a phone
// lands any record below the transcript's top (its `scroll-padding-top`).
const GROUP_HEAD_GAP = 12;

export class Viewport extends VirtualWindow {
  constructor(scroller, inner, state, actions) {
    const top = document.createElement("div");
    top.className = "virtual-pad";
    const mounted = document.createElement("div");
    mounted.className = "virtual-window";
    const bottom = document.createElement("div");
    bottom.className = "virtual-pad";
    const empty = document.createElement("div");
    empty.className = "monitor-empty";
    empty.hidden = true;
    inner.replaceChildren(top, mounted, bottom, empty);
    // The engine is the shared one (#107, html/shared/virtual-window.js): the window and its
    // pads, the anchor, the observers, the follow state, the thumb, the converge, the remember
    // debounce. What this shell brings is what a unit IS, how one renders, and where the
    // reader's choices are kept.
    // The engine binds listeners on the window as it is built (the end of a scrollbar drag, a blur), and
    // offers no way to take them away: it is shared with the offline pages, which never unmount. So
    // the window's `addEventListener` is watched for the length of the build, and `destroy` takes away
    // what it bound (#s429 stage 7).
    const bound = [], own = Object.prototype.hasOwnProperty.call(globalThis, "addEventListener"), add = globalThis.addEventListener;
    globalThis.addEventListener = function (type, listener, options) { bound.push([type, listener, options]); return add.call(this ?? globalThis, type, listener, options); };
    try {
      super({
        frame: elementFrame(scroller),
        mount: { top, window: mounted, bottom, content: inner },
        overscan: OVERSCAN,
        // The viewport trace's stored switch (#192): the host reads it, so the shared engine,
        // which the offline export inlines too, touches no store (#s124).
        traceStored: (() => { try { return localStorage.getItem("viewportTrace"); } catch (e) { return null; } })(),
        // Rule 7's hysteresis (#127): acquiring the pin needs the true end, KEEPING it only the
        // old slack. Held at the true end too, a nudge of three pixels dropped the tail — which
        // is what this shell did, where the classic page has held at 80 since #103.
        slacks: { acquire: ACQUIRE_SLACK, hold: HOLD_SLACK, heal: HOLD_SLACK },
        userIntentMs: USER_INTENT_MS,
        rememberMs: REMEMBER_MS,
        // #184: the floors seed one running mean per unit type; a unit of a type with no floor
        // learns as a process. The means, and what each unit taught them, are the engine's (#196
        // stage 3) — on its instance, never in `state`: a persisted share against a fresh mean would
        // withdraw what was never learned.
        floors: ESTIMATES,
        // `?mountall=1` (#232): render every record, so a parity audit can compare the two pages
        // record by record instead of comparing one page against whatever the other happened to
        // have mounted. Test-only, and only ever safe on a fixture small enough to hold whole.
        renderAll: () => mountEverythingRequested(),
        defaultKind: "process",
        page: "app",
        version: backend().version,
      });
    } finally { if (own) globalThis.addEventListener = add; else delete globalThis.addEventListener; }
    this.scroller = scroller;
    this.inner = inner;
    this.state = state;
    this.actions = actions;
    this.units = [];
    this.top = top;
    this.window = mounted;
    this.bottom = bottom;
    this.empty = empty;
    // Per-session position memory (parity #6): the session this viewport is showing, the
    // remembered anchor still to be applied once its unit has streamed in, and a debounce.
    this.session = "";
    this.pending = null;
    this.pendingTries = 0;
    this.windowListeners = bound;
    this.life = new AbortController();
    addEventListener("pagehide", () => this.remember(), { signal: this.life.signal });
    // #340: whether the view is still moving, by ANY means — a scroll event of any kind, or a
    // finger on the glass — for `whenStill`. This page keeps its own copy of the glide: the
    // engine's (`touchGlide`, #s947) serves the classic page. The two still timings are the
    // engine's, imported (#s955).
    this.lastScrollAt = -1e9;
    this.touching = 0;
    this.stillWaiters = [];
    this.stillTimer = 0;
    // `touching` counts every finger on the glass (`touches`), so every touch's end is heard: at the
    // window, wherever it began (a thumb resting on the session list that lifts last, the review of
    // 500ae62b), and on the element it began on too. A touch's events go to that element wherever it
    // is by then, and one the page redraws under the finger (the live turn, growing) is out of the
    // page, so its touchend reaches neither the scroller nor the window: `touching` stayed 1, the
    // tail waited for good and the view went blank (#s431, the iOS Simulator walk). A touch heard
    // twice sets the same count. The same listener is never added to an element twice, so each keeps
    // two at most, and they go with it: no signal, which would hold every element touched until the
    // view is unmounted.
    const touchEnded = event => { this.touching = event.touches.length; this.lastScrollAt = performance.now(); };
    scroller.addEventListener("touchstart", event => {
      touchEnded(event);
      const target = event.target;
      if (target && target !== scroller && target.addEventListener) {
        for (const type of ["touchend", "touchcancel"]) target.addEventListener(type, touchEnded, { passive: true });
      }
    }, { passive: true, capture: true });
    for (const type of ["touchend", "touchcancel"]) addEventListener(type, touchEnded, { passive: true, capture: true, signal: this.life.signal });
    // #372: a TOUCH glide — from the finger moving until the view is still again. While it lasts
    // the engine absorbs its corrections into the top pad instead of writing the offset (a write
    // into an iOS glide does not stick); once still, the debt is settled with one write. A wheel or
    // a key is the desktop's own input, whose momentum honours a write: it ends the touch glide.
    this.touchGlide = false;
    // #s25: the glide begins when the finger MOVES, never at the touch: a TAP is not a glide. It
    // used to begin at `touchstart`, so a tap on a file reference opened this window, and the
    // layout change of the pane it opened was absorbed or yielded inside it — the reader re-taken
    // around an offset that meant nothing, several turns back once the pane closed (the owner's
    // export: turn 40's anchor became turn 33's). A fling always moves the finger first.
    scroller.addEventListener("touchmove", () => {
      if (this.touchGlide) return;
      this.touchGlide = true;
      // Still: the absorbed corrections are written back (one write, which sticks now), then
      // whatever waited for the reader to rest runs — the estimates first (#194).
      this.whenStill(() => { this.touchGlide = false; this.settleDebt(); this.rest(); });
    }, { passive: true, capture: true });
    scroller.addEventListener("wheel", () => { this.touchGlide = false; }, { passive: true, capture: true });
    addEventListener("keydown", () => { this.touchGlide = false; }, { capture: true, signal: this.life.signal });
  }

  /** The view is unmounted (#s429 stage 7): everything the engine and this page started outside the
   *  scroller stops (its listeners on the window, its observers, its timers), and nothing it was
   *  waiting to do runs. The reader's place was remembered first, as a page leaving remembers it. */
  destroy() {
    this.life.abort();
    for (const [type, listener, options] of this.windowListeners) removeEventListener(type, listener, options);
    for (const observer of [this.observer, this.contentObserver, this.outerObserver]) observer?.disconnect();
    for (const timer of [this.stillTimer, this.restTimer, this.rememberTimer]) clearTimeout(timer);
    this.stillWaiters = [];
    // What the engine put on the window for a bug report (its violations and its history, whose
    // export reads this engine) goes, unless a newer engine has put its own there since.
    if (typeof window !== "undefined") {
      if (window.__viewportViolations === this.violations) delete window.__viewportViolations;
      if (this.history && window.__viewportHistory?.actions === this.history.actions) delete window.__viewportHistory;
    }
    // What a timer already queued (a scroll's window update, a rest) finds nothing to do.
    for (const name of ["updateWindow", "rest", "remember", "measureNow", "displaced", "transact", "checkStill", "scheduleRemember"]) this[name] = () => {};
  }

  /** #372: the engine asks before a correction whether a write would stick; during a touch glide
   *  it would not, and the glide begins at the finger's first move (#s943). Under a moving finger
   *  iOS's pan sets the offset from where the drag began at its next move, so a write there was
   *  lost too: on the #s911 walk 21 of 60 slow drags moved the page by exactly what a unit mounted
   *  above changed the sums, and the engine took the moved offset as the reader's. The debt is
   *  settled once the view is still, after the lift. (I14, where the engine does not place at all,
   *  is the held scrollbar thumb, not a finger on the content.) */
  absorbCorrections() {
    return this.touchGlide;
  }

  /** #372: a touch glide is the reader moving the view, though no input stands behind it — so what
   *  waits for them to rest waits for it too: the sums taking a moved estimate (#194), which on the
   *  owner's export shifted the page by tens of thousands of pixels in one transaction mid-glide.
   *  The engine's own clock sees only input; the glide's end is `whenStill`'s, which runs `rest`. */
  readerOwnsPosition() {
    return super.readerOwnsPosition() || this.touchGlide;
  }

  /** #s886: so a move of the offset across a relayout made while a glide carries on is the reader's,
   *  though their last touch came before `P` was read. */
  movedByReader(position) {
    return super.movedByReader(position) || this.touchGlide;
  }

  /** The rest timer re-arms from the last input, which a glide has none of: during a touch glide
   *  it would spin. `whenStill` runs `rest` when the glide ends instead. */
  armRest() {
    if (this.touchGlide) return;
    super.armRest();
  }

  /** #340: every scroll event, of any kind, is the view moving — noted on the way through to the
   *  engine's own handler (the one scroll listener, the engine's). */
  onScroll(event) {
    this.lastScrollAt = performance.now();
    super.onScroll(event);
  }

  /** #340: is the view moving under the reader — a finger down, their input within the intent
   *  window, or a scroll event within `STILL_MS`? The last is what the engine's own rest clock
   *  cannot see: on iOS a fling glides on for seconds after the finger lifts, and a scroll offset
   *  written into it does not stick — the glide carries on from its own position, and the write can
   *  surface later, out of order. The owner's export (2026-09-30) shows a head landing written into
   *  such a glide, read back 8ms later as the reader at turn 4, and a bounce to turn 82. */
  readerMoving() {
    // The ENGINE's clock, not this page's `readerOwnsPosition`: that one includes the touch glide,
    // whose end is decided here — asking it would wait on itself.
    return this.touching > 0 || super.readerOwnsPosition() || performance.now() - this.lastScrollAt < STILL_MS;
  }

  /** #340: run `fn` once the view is still — `readerMoving` false, and two reads of the offset
   *  `STILL_READ_MS` apart agreeing with no scroll event between them. */
  whenStill(fn) {
    this.stillWaiters.push(fn);
    this.checkStill();
  }

  checkStill() {
    clearTimeout(this.stillTimer);
    if (!this.stillWaiters.length) return;
    if (this.readerMoving()) { this.stillTimer = setTimeout(() => this.checkStill(), STILL_MS / 2); return; }
    const top = this.scroller.scrollTop, seen = this.lastScrollAt;
    this.stillTimer = setTimeout(() => {
      if (this.scroller.scrollTop !== top || this.lastScrollAt !== seen || this.readerMoving()) { this.checkStill(); return; }
      const waiters = this.stillWaiters;
      this.stillWaiters = [];
      for (const waiter of waiters) waiter();
    }, STILL_READ_MS);
  }

  /** Drop whatever waits for stillness — the session it was for is gone. */
  cancelStill() {
    clearTimeout(this.stillTimer);
    this.stillWaiters = [];
    // #372: the session the glide's debt belonged to is gone too; the next records change lays the
    // pads out afresh.
    this.touchGlide = false;
    this.padDebt = 0;
  }

  // ── what a unit is, for the engine ──────────────────────────────────────
  get count() { return this.units.length; }
  get following() { return this.state.following; }
  set following(value) {
    this.state.following = value;
    if (value) this.state.newRecords = 0;
  }
  identityAt(index) { return this.units[index]?.key; }
  /** One mean per unit TYPE (#184): a prompt card, an assistant note and a process group are
   *  three populations with three different shapes, and one mean over all of them would be wrong
   *  about each. The shell names the kind; the engine keeps the means (#196 stage 3). */
  kindOf(index) { return this.units[index]?.type; }
  /** Stage 2 (#s277, design/slow-links.md §6.2): a unit some of whose records have not arrived is a
   *  placeholder — drawn at its height in the sums, never measured, never learned from. */
  placeholderAt(index) { return placeholderUnit(this.units[index]); }
  /** A unit in this shell's vocabulary, for the history (#197, design/viewport-history.md §3): its
   *  type, its turn, the records it spans and their kinds (an assistant's commentary phase folded
   *  into its kind — it is what puts the text among the process rows) — a process group is one
   *  engine item over several records, which is what the export's record-level shape needs. */
  describeAt(index) {
    const unit = this.units[index];
    if (!unit) return { kind: null, turn: null, from: index, to: index };
    const records = this.state.records || [];
    const kinds = [];
    for (let i = unit.from; i <= unit.to; i++) kinds.push(records[i] ? (records[i].kind === "assistant" && records[i].phase === "commentary" ? "commentary" : records[i].kind) : null);
    return { kind: unit.type, turn: unit.turn == null ? null : unit.turn, from: unit.from, to: unit.to, kinds };
  }
  // Where the measured heights live — per session, in `state` — and nothing else: the engine
  // learns from every measure before it hands the height over.
  heightFor(index) { const unit = this.units[index]; return unit ? this.state.heights.get(unit.key) : 0; }
  setHeight(index, height) { this.state.heights.set(this.units[index].key, height); }
  clearHeights() { this.state.heights.clear(); }
  /** #132 step 4: the same heights, re-guessed for a new measure. A text block's height moves
   *  roughly with the inverse of its width, and rule 5 still holds — an estimate is a FLOOR, so
   *  a widen that scales a height down may not take it under this shell's own floor. The engine
   *  re-guesses what it has LEARNED by the same ratio (`scaleGuesses`, #184). */
  scaleHeights(ratio) {
    for (const [key, height] of this.state.heights) this.state.heights.set(key, Math.max(ESTIMATE, height * ratio));
  }
  renderItem(index) {
    const root = this.stampNeighbours(renderUnit(this.units[index], this.state), index);
    this.actions.drawn?.(root);
    return root;
  }
  /** A unit here is its markup (#s755): its handlers are delegated from the scroll host and read the
   *  unit's attributes, so a unit drawn again into the same markup may stay as it is. */
  get keepsEqualUnits() { return true; }
  afterMount(fresh) {
    clampPrompts(fresh, this.state);
    // A diagram's source toggle releases the pin before the source grows the page; the host hears of
    // the growth once the click has made it (#s700: the jump to the latest, painted at the release,
    // was drawn hidden at the end with the source opening below).
    fresh.forEach(root => renderMermaid(root, () => { this.readerReshaped(); queueMicrotask(() => this.actions.afterReshape?.()); }));
  }

  /** What the cascade may read of a unit's NEIGHBOURS comes from the model, not from what happens
   *  to be mounted (#201). A rule keyed on a mounted sibling — the demo's
   *  `.process-surface + .turn.assistant{padding-top:4px}`, production's own
   *  `*:has(+ .process-surface){margin-bottom:8px}` — made a unit at the window's edge measure
   *  11px differently from the same unit with its neighbour mounted, and the engine's sums assume a
   *  height is a property of the unit. `production.css` carries each such rule again, keyed on
   *  these stamps, so the edge unit is padded as it will be once its neighbour arrives. */
  stampNeighbours(root, index) {
    const prev = this.units[index - 1], next = this.units[index + 1];
    // Written only where they change (#s753): a set of the value an attribute holds is still a write.
    if (!prev) delete root.dataset.prevType; else if (root.dataset.prevType !== prev.type) root.dataset.prevType = prev.type;
    if (!next) delete root.dataset.nextType; else if (root.dataset.nextType !== next.type) root.dataset.nextType = next.type;
    return root;
  }
  afterRender() { this.actions.afterRender?.(); }
  afterScroll() { this.actions.afterScroll?.(); }
  afterTransaction() { this.actions.afterTransaction?.(); }
  followChanged() { this.actions.followChanged?.(); }

  /** A session is opening: read what was remembered for it. A remembered anchor is applied by
   *  `setUnits` once its unit has streamed in (the stream arrives in batches); until then the
   *  viewport does not follow, so the tail never flashes past before the restore. Nothing
   *  remembered — or "following" remembered — means the tail, as it always did. */
  beginSession(session) {
    // #s667: the session being left keeps the place the reader left it at. A place is otherwise
    // saved 250 ms after a scroll that is the reader's own, and a scroll is theirs only within the
    // intent window of their last input, so a fling's glide that outlasts the window went on moving
    // the view and saved nothing (measured on the iOS Simulator: one turn further up than the
    // place kept for it). Its elements are still the old session's here: the stream starts after.
    this.remember();
    this.session = session || "";
    this.pendingTries = 0;
    let memory = null;
    try { memory = parseViewMemory(sessionStorage.getItem(viewMemoryKey(this.session, backend().base))); } catch (_) {}
    this.pending = memory && !memory.following ? memory : null;
    this.state.following = !this.pending;
    this.state.newRecords = 0;
    // #s489: the reader's hand on the session they left is no hand on this one. A wheel on the old
    // transcript just before the click that opened this session kept the intent window open, so
    // this session's tail waited for rest (`placeAfter`) and the page sat at offset 0 with nothing
    // mounted until the window ran out (WebKit: 15 frames, about 230 ms). So is a move of the old
    // view whose event never came. Input from here on is the reader's on this session, as before.
    this.lastUserInput = -1e9;
    this.lastMoveInput = -1e9;
    this.lastInputStamp = -1e9;
    this.unheard = null;
    // The reader's choices come back with the first batch (#114): a fold they opened, a turn
    // they read raw, a cap they expanded, an image they showed. Applied in `setUnits`, after the
    // record store's reset has cleared the state for the new session — not here, before it.
    this.pendingView = memory?.view || null;
  }

  /** Remember the current position for this session: following, or the anchor. */
  remember() {
    clearTimeout(this.rememberTimer);
    // Nothing is written for a session whose remembered place, or whose view choices, have not been
    // applied yet: its records have not arrived, so what is on screen says nothing of it, and a
    // write would replace what is kept (#s667's review: a switch away before the first batch
    // landed wrote `following` with no folds over the folds it had).
    if (!this.session || this.pending || this.pendingView) return;
    const value = this.state.following ? { following: true } : this.captureDomAnchor();
    if (!value) return;
    const view = viewChoices(this.state);
    try { sessionStorage.setItem(viewMemoryKey(this.session, backend().base), serializeViewMemory(value.following ? { following: true, view } : { following: false, key: value.key, top: value.top, view })); } catch (_) {}
  }

  /** The store's update (framework §4.11): one records transaction whose mutation is this
   *  shell's — the units swapped in, and the estimator told which measured keys are gone (the
   *  heights are this shell's, so it says). A remembered position, once its unit has streamed in,
   *  is the command it already was: the swap first — `jumpTo` checks the index against the count
   *  — and no mount before it, so the estimator learns nothing a restore never taught it. */
  setUnits(units, changedUnit = 0, shift = 0, renamed = null) {
    if (!this.empty.hidden) this.empty.hidden = true;
    if (this.pendingView) { applyViewChoices(this.state, this.pendingView); this.pendingView = null; }
    const swap = () => {
      const nextKeys = new Set(units.map(unit => unit.key));
      for (const key of this.state.heights.keys()) if (!nextKeys.has(key)) { this.state.heights.delete(key); this.forget(key); }
      // A rewritten unit KEEPS its last height as the provisional value until the measure in
      // this same task replaces it (#194). Dropping it to the estimate made the sums short by the
      // whole open turn for the length of one render; `afterMount`/`measureMounted` force layout
      // inside that gap, the browser clamps `scrollTop` to the shorter page (#179), and the
      // reader is pulled up by the difference — 31px on a 300px wheel with the tail growing,
      // measured. A stale real height is a far better guess than the mean, and `heightChanged`
      // corrects it on the measure; a unit outside the window keeps it until it is mounted.
      this.units = units;
      // A kept element's neighbours may have changed under it (the unit that was last has a
      // successor now; a rewrite renamed the one after it): the stamps follow the model.
      for (const child of this.window.children) this.stampNeighbours(child, Number(child.dataset.unitIndex));
      // #314: a tail-first open's head landed — `shift` more units stand where its pending card
      // stood, and the engine moves the reader's position with the index space, not the reader.
      return shift ? { from: changedUnit, shift, renamed } : changedUnit;
    };
    if (!units.length) {
      this.recordsChanged(swap);
      return;
    }
    if (this.pending) {
      const index = units.findIndex(unit => unit.key === this.pending.key);
      if (index >= 0) {
        const memory = this.pending;
        this.pending = null;
        swap();
        this.rebuildPrefix();
        // A session reopening where it was: a landing the engine holds through whatever settles
        // under it (framework §4.10). No stamp — a restore is not a gesture.
        this.jumpTo({ key: memory.key, index, top: memory.top }, { dirtyFrom: changedUnit });
        this.actions.followChanged?.();
        return;
      }
      // Not streamed in yet — keep waiting a few batches, then give the tail up as lost: the
      // transaction below reads `following` at its start and begins from the tail. While the head
      // of a tail-first open is still coming (#314) the unit may well be in it: the wait counts
      // only once everything has arrived.
      if (units[0]?.type !== "pending" && ++this.pendingTries > 12) { this.pending = null; this.state.following = true; }
    }
    this.recordsChanged(swap);
  }

  /** Where a jump LANDS its target: 18px under the scroller's top, unless something sticky sits
   *  there — the turn bar (#123) has the scroller declare a `scroll-padding-top` below it (52px
   *  under a bar about 31px tall), so a jumped-to record does not arrive behind it. The spy's line sits just below this (#199),
   *  as the classic page's does, so a turn the reader jumped to is the turn the spy names. */
  get landing() {
    return parseFloat(getComputedStyle(this.scroller).scrollPaddingTop) || 18;
  }

  /** #s977: a unit folded under the reader (collapse-all) lands where a jump lands one. */
  headLine() {
    return this.landing;
  }

  /** #s985: one row of a code pane (view-model's `APP_ROWS`), the line a wrap or size step holds. */
  lineSelector() {
    return ".line";
  }

  /** #s986: the band the turn bar covers, out of the reader's sight: the bottom it has where it
   *  sticks (its sticky `top` and its height, about 31px), while it is drawn (a phone hides it, and
   *  lands at 12px under no bar). Not the `landing` the transcript declares as its
   *  `scroll-padding-top` (52px): that leaves a gap below the bar for a landed record, and a head
   *  in the gap is in plain sight (the review of d4f13eb3). Whether the bar is drawn, never whether
   *  it is lit: it lights from the turn the engine's position is in, and a band that followed it
   *  would move the anchor that lights it. It keeps its space when off, so its height is the same
   *  lit or not. */
  coveredBand() {
    const bar = this.scroller.querySelector(":scope > .turn-stickybar");
    const height = bar ? bar.getBoundingClientRect().height : 0;
    return height > 0 ? (parseFloat(getComputedStyle(bar).top) || 0) + height : 0;
  }

  /** Where a jump lands record `recordIndex` of unit `index` (#s759): at `landing`, and inside a
   *  process group below the group's head, which sticks at the transcript's top whenever the group
   *  spans it, as it does once a record inside it is landed. At a phone's 12px the 40px head covered
   *  27px of a one-line record head, the element under its centre the head's own label (measured on
   *  an iPhone 17 Pro). A search hit keeps the plain landing: its mark is landed after it, below the
   *  same head (`searchCeiling`, #s267). The head's height is measured, the record's own group's
   *  where it is drawn and else any group's (one stylesheet draws every head); null where no group's
   *  head is drawn to measure. */
  groupLanding(index, recordIndex, reveal) {
    const landing = this.landing;
    if (reveal === "search" || this.units[index]?.type !== "process") return landing;
    const own = this.window.querySelector(`[data-block-index="${recordIndex}"]`)?.closest("[data-process-surface]");
    const height = (own || this.window).querySelector(".process-surface-headbar")?.getBoundingClientRect().height || 0;
    return height > 0 ? Math.max(landing, Math.ceil(height) + GROUP_HEAD_GAP) : null;
  }

  jumpToRecord(recordIndex, reveal = "record", pin = undefined) {
    const index = this.units.findIndex(unit => recordIndex >= unit.from && recordIndex <= unit.to);
    // A record the head of a tail-first open still owes is not a place to land (#314): the caller
    // tries again once it has arrived, as a link to it does. A TURN still on its way is (#s277,
    // design/slow-links.md §6.5): its placeholder shows the prompt's label and keeps its top while
    // the turn fills under the landing; a record inside one needs its row and the folds around it,
    // which only the real unit has.
    if (index < 0 || this.units[index].type === "pending") return false;
    // The top (#s967, `goToTop`): the unit at the run's start, at the scroller's very top
    // (`contentTop`, where the run starts at offset 0), whatever kind it is. Nothing is opened and
    // no row is needed, so a placeholder is a place to land too: it keeps its top while it fills.
    if (reveal === "top") return this.jumpTo({ index, top: this.contentTop() }, { intent: true, pin });
    if (this.placeholderAt(index) && !(reveal === "turn" && this.units[index].type === "user")) return false;
    // Outline navigation reveals one deliberate level of context. A turn opens its following
    // process list (including progressive items), while a task/agent/search hit additionally
    // opens the exact execution block. These are monotonic opens: an existing Expand all state
    // is never toggled back closed by navigation.
    revealNavigationContext(this.units, index, this.state, recordIndex, reveal);
    // The jump is one transaction (framework §4.10): `P` is the record's row at the landing, the
    // window is mounted around it, one write lands it, and the engine holds the row there through
    // whatever settles under it until the reader moves — the three-pass loop this replaced saw
    // only the heights that existed when it ran. Stamped, as every jump here always was.
    // `pin` is the engine's: "acquire" for a turn step, which keeps following only at the end (#s487),
    // "drop" for a search's or a filter's step, which keeps it nowhere (#s762).
    // Inside a process group it lands below the group's head (#s759); where no head was drawn to
    // measure, the jump mounts the record's own and lands again below it, the first landing leaving
    // the pin to the second, as the search walk's refined landing does (framework §4.11). Not from
    // inside a running transaction, which queues both before either runs: the second would measure
    // nothing, and decide on a pin the first had already dropped without telling the page.
    const top = this.groupLanding(index, recordIndex, reveal);
    const refine = top == null && !this.transacting;
    this.jumpTo({ index, block: recordIndex, top: top ?? this.landing }, { dirtyFrom: index, intent: true, pin, decide: refine ? false : undefined });
    if (refine) this.jumpTo({ index, block: recordIndex, top: this.groupLanding(index, recordIndex, reveal) ?? this.landing }, { intent: true, pin });
    this.window.querySelector(`[data-block-index="${recordIndex}"]`)?.classList.add("source-flash");
    return true;
  }

  showEmpty(title, detail, error = false) {
    // An empty model is a records change like any other (framework §4.11): the transaction
    // mounts nothing and the pads go to zero.
    this.recordsChanged(() => { this.units = []; });
    this.empty.hidden = false;
    this.empty.classList.toggle("monitor-error", error);
    this.empty.replaceChildren();
    const strong = document.createElement("strong");
    strong.textContent = title;
    const span = document.createElement("span");
    span.textContent = detail;
    this.empty.append(strong, span);
  }
}
