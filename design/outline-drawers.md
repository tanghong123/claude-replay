# The outline column as drawers

**Status: built.** The drawers shipped in v1.219.0 (#139), the gesture as the input in v1.234.0
and v1.236.0 (#157), and the amendments in v1.267.0 (#206), v1.269.0 (#214) and v1.286.0 (#260);
each has its section below. Nothing is left.

*Owner's model, 2026-09-06, written for review and comment as the thing to correct before code.
It follows `one-engine-two-pages.md` in the same series: state the
model, draw the arithmetic, name what it costs, ask the questions that change the build.*

---

## What was asked for

> "The implementation of the sliding and collapsing/expanding of outline panes are still not
> correct. You may imagine that each of those panes are like a drawer, it already has this
> open/close toggle, but with sliding, it is a smooth close operation. And when it is partially
> closed, clicking the toggle would close it when the part still visible is more than 50%, and
> expand it when the part is less than 50%. When closing, always close the top 'drawer' first,
> and then second, and third, etc. Keep the same amount of space between panes — those are
> invisible but rigid space."

Four rules, and they are all one idea: **the column is a stack of drawers, and scrolling it is a
gesture that closes them.**

### The chain, and the friction (owner's elaboration)

> "These drawers are chained (invisibly). And when the whole chain is sliding, it is as if
> someone is pulling or pushing the drawers from the very bottom. The 'friction' of these drawers
> grow from the top drawer to the bottom drawer. So when push, the top drawer starts collapsing.
> The top drawer's head is fixed."

This is the *why* under rule 2, and it is worth keeping because it settles cases the rule alone
does not:

- The drawers are **linked**, and the force is applied **at the bottom** — the reader's scroll
  pushes the whole chain.
- **Friction increases downward**, so the top drawer offers the least resistance and yields
  first. "Top drawer closes first" is not a policy; it is what the least-resistance drawer does.
- **The top drawer's head is fixed** — it never moves, whatever the chain does.

**And the friction runs both ways** (owner): *"On closing, the top drawer has the least friction.
On opening, the bottom drawer has the least friction."*

That completes the metaphor, and it turns out to be exactly the arithmetic below:

```
  closing (push):  least friction at the TOP     → drawers close  0, 1, 2, 3 …
  opening (pull):  least friction at the BOTTOM  → drawers open   … 3, 2, 1, 0
```

Opening in the reverse of the closing order is what "spend the budget top-first, release it
bottom-first" means, so **openness stays a pure function of the scroll offset**: scroll down and
back up and the column retraces exactly, and one offset always means one state. The owner's
reading and the budget loop are the same model.

| # | Rule | What it replaces |
|---|---|---|
| 1 | Openness is **continuous** — a drawer can sit anywhere between open and shut | a boolean per pane (`uiState.navCards`) |
| 2 | **Scrolling closes** drawers smoothly, **top one first**, then the second, then the third | scrolling moves a viewport over fixed-height cards |
| 3 | The **toggle completes the last movement** — was it closing, close it; was it opening, open it | the toggle flips the boolean |
| 4 | The **gaps between drawers are rigid** — the same at every openness | gaps are margins between cards, which is already true and must stay true |

---

## What is there today (v1.216.0, #88)

Each card is `position: sticky` at its own slot, opaque, with a z-index rising down the column:

```
  scrolled to the top                 scrolled down a little
  ─────────────────────               ─────────────────────
  ┌─ OUTLINE ─────────┐  ← caption    ┌─ OUTLINE ─────────┐
  ├───────────────────┤               ├───────────────────┤
  │ ▾ Turns        40 │  head         │ ▾ Turns        40 │ ← pinned at its slot
  │   01 question 0   │               │   18 question 17  │   (body still under
  │   02 question 1   │  body         │   19 question 18  │    its own head, but
  │   03 question 2   │               ├───────────────────┤    COVERED, not closed)
  │   …               │               │ ▾ Tasks         0 │ ← scrolled OVER it
  ├───────────────────┤               ├───────────────────┤
  │ ▾ Tasks         0 │               │ ▾ Agents        0 │
  └───────────────────┘               └───────────────────┘
```

It satisfies "no pane shows its body above its own head", and the heads stack in order. **But a
body never shrinks** — the next card slides over it. That is a different physical metaphor:
sheets of paper overlapping, not drawers closing.

---

## The drawer model, drawn

Let each drawer *i* have a head of fixed height `H` and a body whose natural (fully open) height
is `B(i)`. Openness `p(i)` runs 1 → 0. The rigid gap between drawers is `G`.

```
  s = 0   (nothing closed)        s = 250  (top drawer half shut)     s = 500 (top shut)
  ┌─────────────────┐             ┌─────────────────┐                 ┌─────────────────┐
  │ ▾ Turns      40 │ H           │ ▾ Turns      40 │ H               │ ▸ Turns      40 │ H
  │ 01 question 0   │             │ 01 question 0   │                 ├─────────────────┤ G
  │ 02 question 1   │ B₀·p₀       │ 02 question 1   │ B₀·p₀           │ ▾ Tasks       0 │ H
  │ 03 question 2   │  (p₀=1)     └─────────────────┘  (p₀=0.5)       │ (its body now   │
  │ …               │             ────────────── G                    │  begins to      │ B₁·p₁
  └─────────────────┘             │ ▾ Tasks       0 │ H               │  close)         │
  ────────────────── G            │ (still fully    │                 └─────────────────┘
  │ ▾ Tasks       0 │ H           │  open)          │ B₁·p₁           ────────────────── G
  └─────────────────┘             └─────────────────┘  (p₁=1)         │ ▾ Agents      0 │ H
```

**The arithmetic.** One number drives everything: how far the column has been scrolled, `s`.
Spend it on the drawers in order, top first:

```
  budget = s
  for i in 0..n:
      closed(i) = min(budget, B(i))      ← how much of drawer i is shut
      p(i)      = 1 − closed(i) / B(i)   ← its openness, 1 → 0
      budget   −= closed(i)              ← what is left closes the next one
```

Two consequences fall straight out, and they are the rules:

- **Top-first** is not a special case; it is what "spend the budget in order" means. Drawer 1
  cannot begin to close until drawer 0 has spent all of `B(0)`.
- **The gaps are outside the arithmetic.** `G` never appears in the budget, so it is constant at
  every openness — "invisible but rigid".

Total column height is then `Σ(H + G) + Σ B(i)·p(i)`.

**How far it can be pushed** — *"we don't need to fully close the bottom drawer when its bottom
is visible"*. So the chain stops when there is nothing left to gain:

```
  s_max = max(0, Σ(H + G) + Σ B(i) − columnHeight)
```

which is the ordinary scroll extent — content height minus the viewport. Drawers close only as
far as it takes to bring the rest into view, and the bottom one keeps whatever openness the
remaining room allows. On the way up, `s = 0` is everything open: *"for scroll up, no"*, there is
nothing beyond it.

**The toggle** — *"if we know whether the drawer was opening or closing in the last movement,
then the toggle just completes the action if the drawer is partially open"*:

```
  p = 1                        →  close it        (a fully open drawer shuts, as today)
  p = 0                        →  open it         (a shut one opens, as today)
  0 < p < 1, last was closing  →  close it        finish the movement
  0 < p < 1, last was opening  →  open it         finish the movement
```

So each drawer remembers the **direction** of its last movement, and the toggle finishes it
rather than reversing it. The endpoints behave exactly as the control does today; only the middle
is new. (Where a drawer is partly open with no movement behind it — the first paint — there is no
direction to complete; see question C.)

---

## What this costs, honestly

**1. Scroll position becomes state, not a viewport.** Today the column is an ordinary scroller
and the browser owns the offset. In the drawer model the scroll offset *is* the openness vector,
and the content height changes as you scroll — the scrollbar shrinks under your thumb as drawers
close. Native scrolling fights that. The usual answers: drive it from `wheel`/`touch` deltas with
the column no longer natively scrollable, or keep a native scroller with a spacer whose height is
`Σ B(i)` so the offset stays honest while the drawers absorb it. **The second is the one to
build** — it keeps trackpad momentum, keyboard paging and the accessibility tree.

**2. Two scrolls have to compose.** The Turns list already has its own scrollbar
(`max-height: min(48vh, 560px)`). If the wheel over an open Turns body closes the drawer, a
reader cannot scroll the list; if it scrolls the list, the drawer never closes while the pointer
is over the biggest target in the column. The conventional resolution is *the inner scroller
first, the drawer when it is at its end* — the same rule `overscroll-behavior` expresses. **This
is question 2 below and it is the one most likely to make or break the feel.**

**3. Openness must survive a reload.** `am-prod-nav-cards` stores a set of open pane keys. A
continuous `p` per pane is a different shape. Storing partial openness restores a reader to a
half-shut drawer, which may read as broken rather than faithful.

**4. Everything that measures the column assumes fixed slots.** `stackOutlineHeads` computes each
card's slot from the heads above it, `landOutlineCard` scrolls so an opened head meets its slot,
and `revealInPane` scrolls the current turn's row into view inside the pane's own scroller. All
three change meaning when the column's height is a function of the scroll offset.

---

## Answered (owner, 2026-09-06)

| Question | Answer |
|---|---|
| Does a shut drawer's head stay in the stack? | **Yes** — all four heads are always there. |
| Wheel over an open body: scroll the body, or close the drawer? | **The list first, then the chain** — *"when the mouse is over the list, we will first apply the scroll to the list, and only when the list cannot be scrolled, then the scroll will be applied to the chain of drawers."* (Revises the owner's first answer, "close the drawer", after the long-list consequence below.) |
| Anything left to scroll when everything is shut? | **No** on the way up; and the bottom drawer need not fully close while its bottom is visible (the `s_max` clamp above). |
| Is partial openness remembered across a reload? | **No need.** |
| Does the drawer animate on the toggle? | **Yes** — *"the drawer toggle is the only way to explicitly open/close one drawer."* |
| A window too short for the head stack itself? | **The outline column's own scrollbar takes it**, as it does today. |

Two of the original questions dissolve with those answers: nothing partial is stored, so there is
nothing to restore on load; and the short-window case is the existing scroll behaviour.

**The consequence that produced that revision.** The Turns list has its own scrollbar
(`max-height: min(48vh, 560px)`) and a long session gives it forty-plus rows. Had the wheel always
closed the drawer, the wheel could no longer scroll that list. The rule above is the standard
nested-scroll one — the inner scroller consumes the wheel until it is at its end, and only then
does the gesture reach the chain — which is what `overscroll-behavior: contain` expresses, and
what the options popover already does since #139.

## The rest, answered

| Question | Answer |
|---|---|
| On the way back up, which drawer opens first? | **The bottom-most one that is not fully open** — two-way friction, which is the budget loop (see above). The column retraces exactly. |
| A drawer part-way with no movement behind it | Cannot arise from a reload: **all drawers are fully open when first drawn.** If it arises another way, fall back to the static rule — *"if <50% open, do open, otherwise, do close."* |
| 1:1 or damped? | **1:1 first**, and see how it feels. |

**Every question is now answered, and this document is the specification.** What it asks for, in
one place:

1. Openness is continuous; `p(i)` for each drawer.
2. The scroll offset drives it through the budget loop — closing top-first, opening bottom-first,
   with `s_max` the ordinary scroll extent so the bottom drawer need not shut while its bottom is
   visible.
3. The gaps `G` are outside the budget and never change.
4. All four heads are always in the stack; the top head is fixed.
5. The toggle completes the drawer's last movement, animated; with no movement behind it, the
   static 50% rule decides. The toggle is the only explicit open/close.
6. A wheel over a scrollable body scrolls that body first and reaches the chain only at its end.
7. Sliding tracks the wheel 1:1; the animation belongs to the toggle.
8. Nothing partial is remembered — every drawer opens fully on first paint.
9. A window too short for the head stack falls back to the column's own scrollbar.

## Where this sits in the record

- `#88` (v1.216.0) — sticky cards, opaque, rising z-index: no body above its own head, and an
  opened pane lands at its slot. **Shipped, and its guards stay green** under whatever replaces
  it: those two rules are still true of drawers.
- `#74` — the head stack, and each pane keeping its own height and its own scrollbar.
- This task — the drawer model above, which replaces #88's *mechanism* while keeping its rules.

---

## The toggle on a drawer that is not the frontier (added at build time, 2026-09-06)

Building the arithmetic turned up the one case the rules above do not decide, and it needs a
sentence from you. It comes out of a property worth naming first, because it makes everything
else simpler:

**Only one drawer is ever part-way.** The budget is spent in order, so every drawer above the one
currently absorbing it is fully shut and every drawer below is fully open. Call that one the
**frontier**. Rule 5 — "the toggle completes the last movement" — is a rule about the frontier,
because it is the only drawer that has a movement to complete.

```
   s = 640                      p        state
   ┌──────────────┐
   │ ▸ Turns   40 │  shut       0        above the frontier — the budget passed through it
   │ ▾ Tasks    3 │  part-way   0.45  ←  THE FRONTIER: the only drawer with a direction
   │ ▾ Agents   2 │  open       1        below — the budget never reached it
   │ ▾ Session    │  open       1
   └──────────────┘
```

So a click lands on one of four things, and only the first two are rule 5:

| Where the click lands | What it does | What else moves |
|---|---|---|
| the frontier, last movement was closing | finish shutting it: `s += B(i)·p(i)` | nothing — the budget stops exactly at its end |
| the frontier, last movement was opening | give its budget back: `s = Σ_{j<i} B(j)` | nothing — the drawers above still consume exactly that much |
| a fully OPEN drawer below the frontier | shut that drawer alone, as the control does today | nothing |
| a fully SHUT drawer above the frontier | open that drawer alone, and clamp `s` so the budget cannot immediately re-spend it | nothing |

**Why the last two are not "move `s` until that drawer is open/shut".** Under a pure `s`, shutting
Session would mean spending the whole budget — which shuts Turns, Tasks and Agents on the way. The
owner's own words are that "the drawer toggle is the only way to explicitly open/close **one**
drawer", so a drawer at an endpoint keeps the boolean it has today, and the slide only ever acts
on the frontier. Two mechanisms, but for two different gestures: **the slide is a chain, the
toggle is a drawer.**

**What this does to rule 8.** "Every drawer opens fully on first paint" was the answer to *can a
drawer be part-way with no movement behind it* — and the answer stands with the boolean kept:
a drawer restored shut is at an ENDPOINT, where the toggle is unambiguous ("open it"), never
part-way. So the build persists the per-drawer boolean exactly as today (a reader who shut Agents
last week still finds it shut) and resets the slide `s` to 0, which is the part that could be
partial. If you would rather every drawer came back open, that is one line — say so.

**One consequence to accept.** `revealInPane` scrolls the current turn's row into view inside the
Turns list as the transcript scrolls. When Turns is part-way shut, the list's viewport is mostly
clipped, so revealing inside it would either do nothing visible or have to re-open the drawer on
every transcript scroll — which would fight the reader who just shut it. **The build reveals only
while Turns is fully open**, and leaves a shut drawer shut.

## How it is built, and why that shape

Two mechanisms, each doing the job it is good at.

**The slide box carries the steady state.** A box above the stack, as tall as the budget already
spent, is what keeps the heads where they are: the scroller lifts the stack by `s`, the slide
pushes it back down by `s`, and the two cancel. It also holds the column's `scrollHeight`
constant — `caption + spent + Σ(H + G) + Σ B·p` with `spent = ΣB − ΣB·p` — so the scrollbar does
not shrink under the reader's thumb as the drawers close, and `s_max` is the ordinary extent the
model asks for. When every drawer is shut the slide stops growing and the stack scrolls normally,
which is rule 9 for free.

**#88's sticky slots stay, to absorb the lag.** The column scrolls on the compositor and the
handler that grows the slide runs on the main thread, so for a frame or two of a fling the
scroller has moved and the slide has not caught up. A card that is `position: sticky` at its own
slot cannot rise above it, so that lag is clamped instead of seen. The slot now counts the gap as
well as the head — `slot(i) = caption + Σ_{j<i}(H + G)` — so a fully compacted card rests exactly
on its slot and the clamp catches at the first pixel rather than after eight of them.

```
   what each mechanism owns

   slide box   ──  where the stack sits in steady state   (main thread, exact)
   sticky slot ──  where a head may never go above        (compositor, catches the lag)
   body height ──  how open each drawer is                (main thread, one frame behind on a fling)
```

A body's height is the only thing that can visibly lag, and a size change a frame late reads as
the drawer closing — which is what it is — where a position change a frame late reads as a jump.

## Built, and what the build measured (2026-09-06)

On a 60-turn session, the outline column at four scroll offsets — the numbers the browser case
asserts:

```
   scroll     Turns   Tasks   Agents    gaps     top head
   ────────────────────────────────────────────────────────
   0           238      97       97     8/8/8      119
   200          38      97       97     8/8/8      119
   298           0      37       97     8/8/8      119
   back to 0   238      97       97     8/8/8      119
```

Every rule the document asks for is in that table. The top drawer takes the whole push and nothing
below it moves until it is empty (rule 2); a 200px push closes exactly 200px (rule 7); the gaps do
not change (rule 3); the top head does not move (rule 4); the column's scroll EXTENT does not
change either, so the scrollbar keeps its size under the thumb; and scrolling back to 0 returns
every drawer to exactly where it was, because openness is a pure function of the offset.

**One thing the build had to fix that the model did not predict.** A border box can never be
shorter than its own padding, so a body with `padding: 4px 3px 5px` floored at 9px and a shut
drawer still showed a sliver of itself. The padding moved inside, onto the list, where the height
the engine writes can take it all the way to nought.

**And one thing the model DID predict, which the first build got wrong.** `s_max` is supposed to be
the ordinary scroll extent — "the chain stops when there is nothing left to gain" — and #88's floor
box (`::after`, as tall as the caption plus the head stack) sat under the cards adding its own
height to that extent. Measured on the fixture: at the very bottom of the column every drawer was
shut and the budget fully spent, with **140px of scroll left over which nothing moved at all**. It
also pushed `s_max` past `Σ(H + G) + ΣB − column`, which is the clamp that lets the bottom drawer
stay part-way open while its bottom is visible. The floor is gone: a drawer column never lifts a
card above its slot in steady state, because the slide holds the stack, so the floor's only
remaining job was catching a lag frame on the LAST card — and the last card only reaches its slot
when the budget is fully spent, which, whenever there is anything left to close, is exactly when it
cannot be. The browser case now asserts the property directly: at the end of the column, either a
drawer is still part-way or the shut stack itself overflows. It was confirmed to FAIL with the
floor put back.

**And one thing to look at and decide.** A closing drawer clips its list mid-row — the row at the
cut is sliced through. That is what a drawer sliding shut does to what is inside it, so it is left
as it is; if it should instead fade at the cut edge, that is a couple of lines.

## Two controls, two questions (#159, 2026-09-07)

The column now has a second control, and the reason it is a second control rather than another
drawer state is the owner's:

> the only reason why a user may want a pane being closed and always stay closed is when they
> don't care about that info. In that case, we don't even want to pay for the cost of the head
> pane.

So the two answer different questions, and neither can answer the other's:

|  | the drawer | the pane selector |
|---|---|---|
| the question | *not right now* | *I do not care about this* |
| what stays | the head, so the reader can bring the body back | nothing at all |
| where it lives | the card's own toggle, and the column's scroll | a control on the Outline caption |
| what it costs | one head's height, always | zero |

**Nothing.** A pane turned off is not `display:none` on a body — the whole card leaves the
column: no head, no gap, no sticky slot, and no part in the budget. That last one is the
integration, and it is one line: `drawerCards()` selects `:scope > .outline-card:not(.pane-off)`,
and the budget loop, the slot stack, the prefix and the toggle all read the column through that
one function. None of them can see a pane that is not there.

**A pane comes back OPEN.** Restoring it into whatever `navCards` state it had before would drop
the reader into a column where the thing they just asked for is still hidden, behind a second
control they would have to find.

**The last pane cannot be turned off.** An outline with no panes has no card to put a control
on; the only way back would be the popover the reader just emptied.

This also settles something for the drawer model (#157): it does **not** need to carry "shut and
stays shut". That state is this control now, and a drawer state that means "forever" would be the
same information in two places, disagreeing.

## #157, attempted: one state per pane, and the constraint that stops it (2026-09-07)

> **Superseded the same day by "#157, built" below.** The constraint described here is real, but
> it is a property of driving the chain from the scroll OFFSET, not of the owner's model. Driving
> it from the reader's PUSH removes it.

*If the spacer and the constant `scrollHeight` below are unfamiliar, read
[`outline-spacer-explained.md`](outline-spacer-explained.md) first — it builds both up from
the column's anatomy, with diagrams.*

**This supersedes "The toggle on a drawer that is not the frontier" above.** That section records
the owner approving the two-mechanism model on 2026-09-06 — "the slide is a chain, the toggle is a
drawer" — and on 2026-09-07 they reversed it, having found what it does:

> when a pane is explicitly toggled shut, we cannot re-open it via scrolling down. And when a pane
> is shut via scrolling up, a click on the header does not pop it open. … capture each drawer
> state via (open%, direction (open, close, unknown)) … The scrolling needs to be able to reason
> about which drawer to open or close based on the current states of all outline panes.

Both reported bugs come from one line of the old model: `applyDrawers` reads a toggle-shut pane's
natural height as 0 — "has no body to close, and takes no budget" — so it is invisible to the
budget, can never be given anything back, and no amount of scrolling reopens it.

### The model that was built

Openness stops being a function of the offset and becomes STATE; the offset tracks it, so
`s == Σ B(i)·(1 − open(i))`. A scroll is read as a DELTA and routed by the current states —
closing spends on the topmost pane with anything left, opening returns to the bottommost pane not
yet full — which is what lets a pane the toggle shut be reopened by scrolling: it is a pane at 0%,
and the walk finds it like any other. The toggle sets a state and moves the offset under it: at
either end it flips, part-way it follows the direction, and with no direction it makes the bigger
visual change. The slide box, the sticky slots and the compositor-lag clamp all keep working.

Four things this got wrong on the way, all found by the existing cases and all worth keeping:

1. **A scroll event can land before the column has ever been measured.** A `?? 1` default then
   reads every unseeded pane as fully open and paints it that way. Openness has to be seeded on
   FIRST READ from the stored boolean, in an accessor, not in an initialiser.
2. **Paint before writing `scrollTop`.** The slide box is what makes the column's scrollHeight big
   enough to hold the offset, so writing the offset first lets the browser CLAMP it — and the next
   scroll event reads the difference as the reader opening a drawer. Measured: a column seeded
   shut landed with `session` at 63% open, direction "opening", from a delta nobody made. Resync
   the tracked offset from the REAL `scrollTop` afterwards, never from what was asked for.
3. **Reconcile in one direction only.** `B(i)` moves for reasons that are not the reader's — a
   resize reflows the lists, a live session grows them — so recompute the OFFSET from the states,
   never the states from the offset, or the drawers snap on every resize.
4. **A pane at 100% must be painted at its list's height read NOW.** `B(i)` is otherwise only
   refreshed when the column is stacked, and a pane whose list gained its `max-height` after that
   is painted at a stale `B` — 27px of empty space under the session list, and a pane that reopens
   to a different height than it had at rest.

### The constraint, and the question for the owner

**A bounded scroller cannot represent an unbounded per-pane state.** The design's own
constant-scrollHeight property is what does it: as panes close, the bodies shrink by exactly
`spent` and the slide grows by exactly `spent`, so `scrollHeight` is CONSTANT and the offset range
`scrollHeight − clientHeight` is fixed. But `spent` can reach `Σ B(i)`, which is larger. The old
model never met this because openness was DERIVED from a clamped offset — you could only close as
much as the range allowed. With states as the truth, a column that starts with three panes shut
needs an offset it cannot have, so scrolling back to 0 returns only the range, not the state, and
the last pane stops part-way open. That is `the_app_shell_outline_panes_are_drawers` failing on
"scrolling back opens them again, bottom-first, to exactly where they were".

The ways out are a decision, not a detail:

- **Proportional control.** Map the scroller's `[0, max]` onto `[0, Σ B(i)]`. Everything lines up
  and scrollTop 0 means fully open — but the wheel stops tracking the drawers 1:1, which is the
  property this design was built around.
- **A taller slide.** Make the slide `spent + shortfall` so the range can hold the offset — but
  the slide is above the stack and the excess pushes every head down.
- **Accept the clamp.** Keep the states as truth and let the offset be best-effort: scrolling
  reopens what it can reach, and the toggle reaches the rest. Both of the owner's bugs are fixed,
  but "scroll all the way up and everything is open" stops being exactly true.

The third is the smallest change and still delivers what was asked; the first is what most people
mean by a drawer chain. The work is not committed — it is a patch on the session's scratch, and
the four findings above are the part worth keeping either way.


## #157, built: the gesture is the input (2026-09-07)

**This supersedes both "The toggle on a drawer that is not the frontier" and "#157, attempted".**
The owner's rule: build the behaviour as described unless it contradicts the physics. It does not.
What contradicted the physics was one implementation choice, and it was not theirs.

**The contradiction.** Closing a drawer REMOVES content, and a scroll offset only exists because
there is content to scroll — so spending `scrollTop` on the drawers eats the room it needs to keep
going. Every symptom followed from that: the invisible spacer re-adding the height the bodies gave
up, the frozen scroll extent that came with it, and the cap it imposed (584px of state, 386px of
range, three panes that could never be scrolled back open).

**A push has no such limit.** The input is the wheel delta:

| | |
|---|---|
| push down | spend it CLOSING, topmost pane with anything still open first; only the remainder scrolls the column |
| pull up | give the scroll back FIRST, then reopen from the bottom, so a push and an equal pull cancel exactly |

Which pane a delta reaches is read off the states of all of them — the owner's "scrolling needs to
be able to reason about which drawer to open or close based on the current states of all outline
panes" — and a pane the toggle shut is simply a pane at 0 that the walk finds like any other. The
toggle is exactly as specified: flip at either end, follow `dir` part-way, and with no direction
make the bigger visual change.

**Deleted:** `drawerSlide` and its CSS, `applyDrawers`'s budget, `drawerPrefix`, `slideDrawersTo`,
the column's scroll listener, and the constant scroll extent. The sticky slots stay and now have
only one job — the pile is the browser's own mechanism and no longer competes with anything.

**Three bugs of mine that the existing cases caught**, each worth keeping:

1. **Seed openness on FIRST READ**, in an accessor. A gesture can land before the column has ever
   been measured, and a bare `?? 1` then reads every unseeded pane as fully open.
2. **Write the state classes before anything MEASURES.** The list's `max-height` is addressed to
   `.outline-card.open`, so a pane measured without the class reports the wrong natural — 390
   rather than 363 for the session pane, which is 27px of empty space under its rows.
3. **The paint path reads no layout.** `B` changes only in `stackOutlineHeads`, on a render and a
   resize. Refreshing it on every paint made a pane appear to *move* because its `B` had been
   corrected underneath it, which a case read as "another drawer began to close".

**Two existing cases needed correcting, not adapting.** One asserted the scroll extent never
changes — that was the spacer's compensation, and it now asserts the extent is shorter by exactly
what closed. Another asserted the column scrolled, which it no longer needs to; it now asserts the
pile it was really about. A third class of change was mechanical: a test that drove the column with
`scrollTop = N` was setting an ABSOLUTE position, and a wheel delta is RELATIVE, so the second
drive in a sequence had to become the remainder.

The reader-facing explanation, with diagrams, is
[`outline-spacer-explained.md`](outline-spacer-explained.md).

## #206: where a gesture begins, and where the pressure comes from (owner, 2026-09-13)

Three amendments to the gesture model, in the owner's words:

> if at the beginning of the scroll, the mouse is inside a pane, the behavior should be scroll the
> content of the pane only (no more transition to drawer motion), if the mouse is outside a pane,
> then the behavior would be pulling and pushing drawers. Note that if the mouse is outside the
> drawer but during the scrolling inside, we will continue with the drawer motion unless the user
> stops. Lastly, I see no point of closing the bottom drawer once it is all visible (then that
> means if the second to the last drawer is also all visible, then no need to further collapse it
> because there can be no pressure from below).

**1. Where it begins decides what it drives.** A gesture that starts inside a pane's BODY scrolls
that pane's list and nothing else; when the list reaches its end the gesture is spent and the
drawers do not take over. A gesture that starts anywhere else — the column, a card's head, the gap
between cards — works the chain. `paneBodyAt(event.target)` at the first event of a run decides it,
and `wheelOwner` holds it until the run ends.

**2. The run keeps what it began with.** The pointer landing inside a pane mid-run changes
nothing: the chain keeps the push. Only stopping (`WHEEL_IDLE_MS`, 200 ms of quiet) ends a gesture,
and the next one aims from wherever the pointer is then.

**What this deletes.** #157's static friction (`WHEEL_RESIST_PX`) existed to make the handover
from an exhausted list to the chain cost something, so a fling through a long list could not carry
on and shut every pane behind it. With no handover at all there is nothing to resist, and the
constant is gone.

**3. No pressure from below, no collapse.** Closing a drawer buys room for what is under it. When
the last card is already wholly inside the column's viewport, nothing under it is asking for room,
so a closing push spends nothing on it — and the same then holds for the card above it, and so on
up the run. `drawersUnderNoPressure` walks from the bottom and exempts that run; the walk skips
them. Opening is never exempt: a pull gives back in the order the push took, so a push and an
equal pull still cancel exactly.

The consequence a reader sees: with the whole column visible, scrolling down over it does nothing
— which is right, because there is nothing it could reveal. Make the window shorter and the same
push closes from the top again.

**Held by** `the_app_shell_a_panes_own_list_takes_the_wheel` (rule 1, both halves: the list
scrolls and the gesture is spent at its end; then, in a short window, a push from outside moves
the drawers) and `the_app_shell_drawers_answer_where_the_gesture_began_and_the_pressure_below`
(rule 3 in a tall window and its converse in a short one, then rule 2: a run begun outside keeps
the chain after the pointer enters a pane). The node contract pins the ownership, the absence of
the friction, and the exemption.

## #214: a push with nothing left to reveal, and the gap that is rigid at every offset (owner, 2026-09-14)

The owner photographed the column mid-push: the Agents card resting ON the Tasks list, a task row
cut in half behind its head, and the 8px between them gone.

> the last drawer should stop pushing when it is fully revealed … instead, now it can continue
> push, but somehow the second drawer was not, so it overlaps with the second drawer … regardless
> whether the last drawer stops or not, there should always be a gap between these two panes

Two claims, and the second holds whatever the first decides. Both were true, and they turned out to
be one mechanism plus two pieces of arithmetic that had never been asked to be exact.

**The column had somewhere to go that showed nothing.** `.session-navigator` ends with 90px of
breathing room, written as `padding-bottom`. The browser counts that as scrollable overflow, so a
column whose cards all fit still reports 45px of it. #206's rule then exempts every card — nothing
below is asking for room — the closing walk spends nothing, and the whole delta falls through to
`nav.scrollTop`. The push "continues", and what it buys is empty space.

**And an offset the drawers did not pay for is what breaks the gap.** The cards are `position:
sticky` at their slots with a z-index rising down the column, so an offset moves each card up until
it catches its slot — a card that has caught it holds still while the next one keeps coming.
Measured on the owner's shape: Turns held at its slot while Tasks flowed 45px up into it, ending
**37px inside** the Turns body with a gap of −37 and Tasks, one z-index higher and opaque, painting
over a task row. That is the photograph.

So the offset answers the same question the drawers do, in both directions:

| | |
|---|---|
| **spend** | a push's remainder moves the column only while `cardTailOffset()` is positive — while there is still CARD below the fold, never the padding under it |
| **give back** | whatever closing a drawer makes empty is returned at once (`reclaimColumnScroll`), because the browser's own clamp is held too high by that same padding |

The give-back is what the first rule alone misses: a push in a short window legitimately scrolls
while the cards are still tall, and without it that offset survives the close and leaves every card
stuck a little too high.

**Two pieces of arithmetic that had to become exact,** because with the offset under control the
gap is now a promise rather than a coincidence:

- **A slot steps by the card's SHUT height, not its head's.** A shut card here is 41px and its head
  is 35px: a border and the head's own margin. Six pixels per card, so three stacked cards came to
  rest 2px apart where the gap is 8, and enough of them would have overlapped outright. The step is
  measured as the card minus the body it is currently showing, so it is right whatever the box
  model does.
- **The last card cannot stick past the end of its own containing block.** The cards' containing
  block is the column's content box, which stops at the last card — the 90px below it is padding,
  outside the box. So the last card can never reach its slot, and any leftover offset lands it
  inside the card above. Moving that room into the flow would fix it (measured: worst gap −1px
  before, 8px after, over thirty pushes) but it reinstates the floor box #139 deleted as dead
  scroll. The give-back reaches the same state without it: with no offset left over, the last card
  never needs its slot.

**Held by** `the_app_shell_a_push_with_nothing_below_to_reveal_moves_nothing`, in two legs. With the
last card wholly visible: the column does not scroll, nothing closes, and the gap is untouched. Then
in a short window, thirty pushes with the gap measured at **every step** — an overlap mid-gesture is
exactly what the owner saw — ending with the panes shut from the top, the offset given back, and the
last card wholly in view. The node contract pins the two clamps, the slot's step, and that the floor
box is still gone.

## #260: the column holds only the offset the chain sold it (owner, 2026-09-20)

The owner watched a recording of the demo, saw the Tasks card resting on the Turns list, and said
the two panes were overlapping. Then: *"I am not able to reproduce it with my window."* And, when
it was measured: *"This should never happen."*

**The non-reproduction was the whole clue, and it took a wrong turn to see it.** The first reading
was that three open panes at `min(48vh,560px)` ask for ~144vh of a 100vh column, so the column
overflows and #214's mechanism does the rest. A share was built: the open panes divided the column
max-min fair so it could never overflow. It made the owner's screenshot impossible and broke the
model — six of the drawer cases went red at once, and they were right to. If the bodies always
fit, the chain has nothing to close: a push does nothing, and toggling one drawer silently resizes
the others, which #159 forbids in as many words. The owner's correction is the model, restated:

> Each pane is like a drawer and can be fully closed, so the minimum size should just be the
> header (when the drawer is fully shut). If anything, each drawer should have a maximum size.
> When displaying the panes, we just stack them from the top to bottom. The only requirement is
> that the column needs to fit all the header portion of the panes + some gap space between them.

And: *"The three panes are a chain of drawers with different frictions when pulling or pushing."*

### What the model already guarantees

A push is not a scroll. It is a budget spent closing drawers from the top, and the column's own
`scrollTop` moves only with whatever is left **once every drawer is shut** — by which point the
content is heads and gaps. So the owner's one requirement is also the model's own invariant:

> If the heads and the gaps fit, the column never rests scrolled.

That is what keeps the sticky heads in order. They are sticky at slots with a z-index rising
downward, so Tasks paints over Turns — harmless at offset zero, and at any other offset each head
rises until it catches its slot, whereupon it holds while the next one keeps coming. Give the
column an offset it did not earn and the lower card lands *inside* the upper card's body. That is
the photograph, and the trackpad cannot produce it: a wheel goes through the chain, and the chain
sells that offset only when there is nothing left to cover.

### The actual defect

`scrollTop` has writers the chain never sees — `scrollIntoView` on a card or a row, a focus ring
following a click, a scrollbar drag. The demo tape framed each pane for the camera with
`element.scrollIntoView({block:"center"})` and a bare `col.scrollTop +=` (`tape.mjs:527`, `591`).
Measured on the pre-fix build at 1680×1050: one `scrollIntoView` on the last card left the column
at `scrollTop 66` with a gap of **−58px** — Tasks 58px inside the Turns body — and at
`scrollTop 120`, 106px of cover, which is the row cut in half that the owner photographed.

So the fix is a rule, not a layout:

| | |
|---|---|
| **the ceiling** | the largest offset the chain could ever have sold = the overflow of the SHUT column (`chainOffsetLimit`). It is invariant under openness: open a body by δ and the tail moves down by δ, so the two cancel |
| **enforced** | on every `scroll` event, not only after a wheel — that is the point, since the writers this is about are the ones the wheel handler never hears from. Idempotent, so the chain's own write survives it |
| **and removed** | the column is `overflow-y:hidden`: no scrollbar to drag, no native wheel. The chain still writes `scrollTop` programmatically, which is the only writer the model recognises |

### The corner case, kept a corner

The column ends with 90px of breathing room, and at a very short window that padding is the whole
difference between the heads fitting and not. It reveals nothing (#214), so it goes when the shut
chain needs the room — `.heads-tight`. The owner: *"fine with me to make the model also work with
very short window, but that should be a corner case and don't break the model because of that
case."* It is off at every ordinary size, nothing else in the model consults it, and the natural
tail is read with the class OFF so the decision is made against the padding the stylesheet
actually wants at that width (90px by default, 30px under 900px).

**Held by** `app_shell_the_outline_column_holds_only_the_offset_the_chain_sold`, at seven window
sizes from 1680×1050 down to 950×520. At each: a `scrollIntoView` on a card buys no offset and the
gaps survive it; a bare `scrollTop` write is given back; a push that spends the whole budget leaves
the column at rest with every head inside it; and `.heads-tight` is on only at the corner. It is
red on the pre-fix build at the first size, with the owner's symptom in the failure message. The
node contract pins the ceiling, the scroll listener, the `overflow-y:hidden` and the tight rule.
