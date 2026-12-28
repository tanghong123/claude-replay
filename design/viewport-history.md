# The viewport history: an hour of what the reader did and what the engine saw (#197)

Status: stage A landed 2026-09-13 (§8), stage B 2026-09-13 (§9). Points 3 and 4 of the owner's directive (recorded on #195): "enhance the
diagnostic approach, keeping a limited history of user actions and corresponding app states (one
hour is sufficient), so if a user reports an issue, you should be able to tell exactly the sequence
of events (you may want to document the position of the tail, this way you can simulate growth in a
sandbox)" and "you should still try to reproduce bugs with shorter synthetic transcripts, otherwise,
the debugging process will just take too long." The engine it instruments is
`design/virtual-window-framework.md`; this is a different instrument from the engine's invariants
(§4.12 there checks what the engine promised; this records what happened), so it has its own page.

## 0. The one sentence

The engine keeps, always, the last hour of three streams — the reader's actions, its own state after
every transaction, and the shape of every records change — built from what it already knows,
exportable without a session's content, and replayable in the harness against a synthetic transcript
with the same shape.

## 1. What exists

- **The trace (#192).** `trace(event, fields)`: off unless `?trace=viewport` or
  `localStorage.viewportTrace`; a 500-entry ring at `window.__viewportTrace` and one `console.debug`
  line per entry. An entry carries the geometry read LIVE — `frame.scrollTop()`,
  `frame.scrollHeight()` — which is why it is opt-in: two layout reads per seam, on every seam. It
  records transaction summaries under their cause and the seams inside them (`place`, `scroll`,
  `scroll:own`, `measured`, `reshaped`, `estimates:*`, `tail:deferred`, `rest`).
- **The check mode (#196 stage 6).** `violations`, a ring of 50, always on.
- **Reader input reaches the engine at one place.** `noteIntent` (the constructor's capture
  listeners: pointerdown, pointermove with a button, wheel, touchstart, touchmove, keydown outside a
  field) → `markIntent(stamp)`; the scrollbar thumb through `beginDrag`/`endDrag`; commanded moves
  through `command(cause, position, options)` — `jump`, `move`, `reveal`, `hold`, `follow`; a page
  reshape through `readerReshaped()`. A fold toggle or a control is the page's handler, then
  `rerender()`: the engine sees the transaction, not the click.
- **Records reach the engine at one place.** `recordsChanged(mutate)`; the mutate returns the first
  rewritten index (`Infinity` when the batch only appended); the count before and after are the
  engine's own.

The gap the directive names: a report from a real session carries the trace only if the reader had
turned it on beforehand, the trace has no actions in it (a wheel is visible only as the scroll
verdicts it caused), and nothing in it says what the records did — so a sequence of events cannot be
told from it, and growth cannot be simulated from it.

## 2. The model: three streams, one clock

The history is the engine's, one implementation for both pages, **always on**, and **bounded by
time**: an entry older than `historyMs` (a constructor parameter, default 3 600 000) is dropped when
a new one is pushed; a count cap per stream is the backstop, never the bound. Every entry carries
`t`, `performance.now()` rounded to the millisecond, so a replay has the timing between events.

### 2.1 Actions — what the reader did

| from | entry |
|---|---|
| `noteIntent` | `{kind: "wheel", dy, n}` — consecutive inputs of one type within 300 ms COALESCE: `n` inputs, `dy` the summed `deltaY`, `t` the first, `until` the last. A wheel gesture is one action, not forty. `{kind: "key", key, n}`, `{kind: "pointer", n}`, `{kind: "touch", n}` likewise. |
| `beginDrag` / `endDrag` | `{kind: "drag", ms}` — one entry, closed at the end. |
| `command` | `{kind: cause, index, key, top, intent, smooth}` — the move the page asked for, with its target. |
| `readerReshaped` | `{kind: "reshaped"}` |
| the page, `noteAction(kind, target)` | `{kind, target}` — a fold toggle (`fold`, the record key and whether it opened), a control (`control`, its id), a filter or a search step. The page names what only it knows; the engine timestamps and stores. |
| the app shell, `keepUpright` | `{kind: "sideways", target: {scrollLeft, scrollWidth, clientWidth}}` — the transcript had moved sideways, and was put back (§4, #s1186). |

### 2.2 States — the engine after each transaction

The summary `transact` already assembles for the trace — `cause`, `p0`, `anchor`, `placed`, `range`,
`fresh` — is built ONCE and pushed to the history unconditionally; the seam entries and the console
line stay behind the trace flag. Each state carries, with **no layout read the engine did not
already make** (the #192 lesson, now the cost rule):

- `lo`, `hi`, `count`, `following`, `dragging`, `position` (`source:key|index`), `pending`;
- `pads` (the two pads' heights as the sums have them), `sums` (`prefix[count]`), `estimate` and `live` (the
  applied and the live mean of the default kind — model values);
- `debt` and `glide` (#372, present only when set): how far the top pad is shorter than the sums say
  (corrections absorbed during a touch glide, settled by one write once still), and whether the page
  said a write would not stick (a touch glide) when the transaction ran;
- `held` (#s1351, present only when set): how far the bottom pad is taller than the sums say, from a
  correction absorbed inside a size report until the next task or scroll event gives it back. Giving it
  back is no transaction and writes no state: the next state lacks the field. So the top pad on the page
  was `pads[0] - debt`, the bottom one `pads[1] + held`, and `pads` and the window add up to `sums`;
- `top`: the engine's BELIEF of the offset — `position.at` when the position carries the offset it
  was read or written at; else what it wrote (`wrote`, or `wrote.to` while a smooth write travels);
  else `topSeen`, the last offset `onScroll` read for its own classification. Never a fresh read.
- `turn`: the turn of the record under `P` (`describeAt(index).turn`, §3) — the vocabulary the
  scenarios already compare in (`turn_at_top`, `at_tail`), and the one that means the same thing on
  both pages (§2.4).

### 2.3 Deltas — the shape of every records change

One entry per `records` transaction: `{count0, count1, from, kinds, tail0, tail1}` — the count
before and after; `from` the first rewritten index (`from < count0` is a rewrite — a queued prompt
picked up, a provisional turn replaced; otherwise an append); `kinds`, the kinds of `[from, count1)`
as the page describes them (the final records array shows only final kinds, and a rewrite CHANGES
the kind at an index — without this a pickup cannot be rebuilt); `tail0`/`tail1`, the last record
before and after: `{index, height, kind}` with `height` the measured height or `null`. Whether the
open turn GREW is derived by the sandbox from consecutive tail snapshots (the same index, a larger
measured height), never written back onto a past entry by a later measure.

### 2.4 The two pages index different things

The shell's engine index is a UNIT (a process group spans several records); the classic page's is a
block. A history keyed by engine index therefore describes two different arrays for the same
transcript, and a cross-page diff on `lo`/`hi`/`count` is meaningless by construction. So: the
export's session shape is RECORD-level, from the page's own records array, with the map from engine
index to record range beside it (`units: [[from, to], …]` on the shell; the identity on the classic
page); and the replay diffs by TURN, the way the scenarios do.

### 2.5 Cost

No layout reads (§2.2), but for a `sideways` action's two widths, read only when the scroller has moved sideways.
One small object per entry; coalescing keeps the actions stream at the
number of gestures. Caps: 2 000 actions, 4 000 states, 2 000 deltas — a live session at one
transaction a second is 3 600 states an hour, so the time bound is what normally applies. Worst case
under two megabytes.

## 3. The seams

| seam | who | contract |
|---|---|---|
| `historyMs` | construction | the bound; default an hour; a scenario passes a small value to prove it |
| `noteAction(kind, target)` | page → engine | one entry in the actions stream, stamped now |
| `describeAt(i)` | page → engine | `{kind, turn, from, to}` for engine index `i`: the record kind(s) the page's own vocabulary uses, the turn, and the record range the index covers (default: `kindOf(i)`, no turn, `[i, i]`) |
| `exportHistory()` | anyone → engine | the export object (§4) |
| `window.__viewportHistory` | the console | `{actions, states, deltas, export()}` — `copy(__viewportHistory.export())` pastes it into a bug |

## 4. The export

One control on both pages — the classic topbar beside the theme button, the shell's Reading popover
— saves `viewport-history-<page>-<stamp>.json`; the console does the same through
`window.__viewportHistory.export()`. The file:

```
{ format: "viewport-history/1", page: "classic" | "app", version, pageVersion (app only),
  exported: <ISO>, elapsed: <ms>,
  frame: { clientHeight, scrollLeft, scrollWidth, clientWidth, overscan, slacks, userIntentMs, floors, historyMs,
           wheelGlides, losesWrites },
  session: { count, items: [[kind, height | null, turn | null, from, to], …], records: [kind, …] | null },
  actions: [...], states: [...], deltas: [...], violations: [...] }
```

`version` is the server's release, or null where it names none (the native app's server handles do
not). The app shell also names `pageVersion`, the release its own code is (#s1135): the kit's in the
native app, the page's on the monitor's, where the two are one. The classic page's `version` is its
own, and it names no other.

The frame's `scrollLeft`, `scrollWidth` and `clientWidth` (#s1186) say how the scroller stood sideways as
the history was saved: a `scrollWidth` past the `clientWidth` is something wider than the column. The app
shell's transcript moves up and down only, and a move sideways that the focus or a script made is put
back and kept as an action, `{ kind: "sideways", target: { scrollLeft, scrollWidth, clientWidth } }`.

`items` is one row per ENGINE index — the item's kind in the page's vocabulary, its measured height
or null, its turn, and the record range it covers; `records` lists the record-level kinds when some
item spans records (the shell's process unit), and is null when the items are the records (the
classic page). Sessions are private: the export carries kinds, heights, indices, turns and timings —
no text, no path, no session id, and the filename carries none either; a state's `anchor` and
`position` name a record by its KEY, which is the stream's positional id (`b16678`,
`assistant:b16822`), not content. A key is named only
when it is not a character (an arrow, Page Down, Home, Enter); any character is `char`, and a key
in a field or an editable element is not recorded at all. An export committed as a fixture
(§5) is checked for exactly that.

## 5. The sandbox

`claude-replay-browser-tests/tests/harness/history.rs`:

1. **`Export`** — the file, deserialized.
2. **`synthetic(&Export) -> String`** — a transcript with the same record kinds and heights: the
   builders exist (`user_at`, `assistant_at`, `tool_result_lines`, `pasted_image_sized`, …); the
   text length for a height comes from a calibration table (px per line at the harness width, the
   block's chrome) and is verified ONCE in Chrome — mount the synthetic session, read the measured
   heights, report the residual per kind; a residual beyond a line is the calibration's bug, not the
   case's.
3. **`growth(&Export) -> Vec<String>` + timings** — the delta timeline as a `LiveGrowth` script:
   each delta an append of `kinds` records; a rewrite is a queued record followed by its pickup (the
   parser rewrites, as it does in production); the intervals are the recorded ones.
4. **`replay(&Export, Surface) -> Vec<State>`** — drives the recorded actions with their timing
   (`scroll_by` for a wheel, `key` for a key, `jump_to_turn` for a jump, `open_last_fold`/the fold
   key for a fold) on either surface and returns the engine's states; `diff(&recorded, &replayed)`
   compares by turn and by `following`, step by step, and names the first divergence.

A report is then a reproduction: export → synthetic + growth + replay, and a SHORT one — the
synthetic transcript has the height profile, not the content, so it is as long as the window it took
to show the bug. The two #194 probes (`tmp_walk`, `tmp_runaway`) become the first exports and the
first sandbox cases.

## 6. Held by what

- **The node contract**: the history push path contains no `frame.scrollTop()`, `scrollHeight()` or
  `getBoundingClientRect` call (the cost rule made checkable); `historyMs` is a constructor
  parameter with the hour as its default; both pages call `noteAction` from their fold handlers
  (`toggleFold` on the classic page, the `data-process-toggle` branch on the shell) and their export
  control; the export's top-level keys.
- **A scenario on both surfaces**: with a small `historyMs`, entries age out; after a wheel, a jump,
  a fold and a live delta the three streams hold what happened in order, the delta's `from` and
  `kinds` describe the batch, the export has the format and no content.
- **The fixtures**: the probes' exports, identifiers stripped, replayed by the sandbox on both
  surfaces with the diff named.

## 7. Stages

- **A** — the engine's history, the cost rule, the seams, the controls, the pins, the scenario,
  CLAUDE.md (how to read and replay a history; the rule that a viewport bug is reproduced from the
  shortest synthetic transcript that shows it before it is fixed). A release.
- **B** — the sandbox helper, the probes as exports, the replay probe. A release; `#197` done after
  B.

## 8. Stage A as landed (2026-09-13)

As designed, with these corrections found by the code and the scenario:

- **The delta's `from` is the count before when the batch only appended**, so `from < count0` reads
  as a rewrite and `from == count0` as an append; `kinds` covers `[from, count1)` capped at 64 with
  `more` counting the rest, since the opening batch is the whole session and the export's shape
  carries it. The shell's open is TWO deltas — its units cleared (empty to empty, recorded as the
  transaction it is) and then the fixture in; a reader of a history takes the first delta that
  brought records in as the open.
- **The belief of the offset** needs no wrapper over the engine's 32 read sites: `P` carries `at`
  whenever it was read or written, `wrote` is the last placement, and the one site with neither —
  the reader's own scroll — keeps its single read as `topSeen`. The node contract holds the push
  path (`record`, `noteInput`, `noteAction`, `topBelief`, `stateEntry`, `tailSnapshot`,
  `closeDelta`) free of `scrollTop()`, `scrollHeight()`, `clientHeight()`,
  `getBoundingClientRect` and `getComputedStyle`; the export's one `clientHeight` read is the
  reader's own action.
- **A drag is recorded after the model's own reset**, not before it: the stage-2 pin that the
  window updates the moment a thumb is released stands, and the entry is dated from the press.
- **`describeAt` on the shell returns the unit's `kinds`** (the records it spans) and the export
  lists record-level kinds only when some item spans records — otherwise `records` is null and the
  items ARE the records. Consecutive tool calls nest into ONE top-level record (#176), and a
  thinking block ahead of a call nests with it, so a synthetic process unit spans two records only
  across two different process kinds — the scenario appends a tool call and then a queued prompt.
- **The classic page keeps `recTurn`** beside its other per-record arrays (pushed with each record,
  truncated with them), so the turn under `P` costs no scan; the shell's units carry their turn.
- **Controls**: the classic top bar's ⧗ button and a capture-phase listener that records every
  `.tbtn` press by id; the shell's Reading popover row "Viewport history — Save" and a listener that
  records every `button[id]` press outside the transcript. The download is the page's own blob
  link; the console's `__viewportHistory.export()` is the same object.
- **What `noteAction` names**: a fold (both pages), a prompt toggle (the shell), and every control by
  id. A search step is visible as the `reveal` command it issues, a filter change as the `btn-tools`
  control (the shell's `filterTranscriptBtn`) followed by its `rerender` transaction; neither needed
  a word of its own.
- **Held by**: `scenario_the_history_records_what_happened` on both surfaces (§6's list, with the
  bound proved at 1.5 s by reopening with `?historyMs=1500`), the #197 block of the node contract,
  the real-session probes printing the streams' sizes and last entries beside the violation ring.

## 9. Stage B as landed (2026-09-13)

`claude-replay-browser-tests/tests/harness/history.rs` and `tests/sandbox.rs`. An `Export` is loaded
from the JSON; its `profile` is record-level (the shell's units spread their measured height over
the records they span); `calibrate` opens a session of known prose lengths, one pasted image of
each of two heights and the folded kinds, and reads the heights back through the page's own export
— a linear model per prose kind, the folded heights, and the pasted image's scale and chrome;
`synthetic` writes the transcript; `growth` turns the deltas after the open into timed appends;
`steps` turns the actions into the harness's gestures; the replay reads the engine's state after
each and `summarize` names the first step past the tolerance.

What the code found, and the design did not know:

- **The engine's shaping is the structure.** Bash and Read calls and thinking coalesce into one
  `act` record; Edit, Write and Skill stand alone; WebFetch, WebSearch, TodoWrite and ToolSearch
  are `tool`; Task is `agent` (measured with `--dump-html`). A rebuilt page has the recording's
  record count only when each kind maps to a builder the engine shapes the same way (`call_at`,
  by tool NAME) — the first attempts merged 411 of 8 954 records and every index after a merge
  compared a different record.
- **An assistant's phase is part of its kind.** The shell files commentary (`stop_reason:
  tool_use`) among the process rows and gives a final answer its own unit, and a turn can end and
  be continued, so the phase cannot be inferred from position: `describeAt` on both pages reports
  `commentary` as the kind, and the builder writes the `stop_reason` the engine reads.
- **A wheel's `dy` is not the distance.** The action sums the deltas the frame heard — the
  harness's `scroll_by` dispatches its wheel twice on a retry, and a browser scrolls a real wheel
  by its own curve — so the replay scrolls by the offset the states recorded before and after the
  gesture (`moved_between`).
- **Attachments are records without turns**: a user message whose only block is an image is an
  attachment of the prompt before it. The page scales a pasted image to its column, so the card is
  sized by source rows through the calibrated scale (a 32-pixel-wide PNG written by the harness).
- **The classic page clamps a long prompt**, so the user model is fitted on the lengths below the
  clamp.

Measured on the walk export (the owner's session, 8 954 records, 226 of them measured; the walk
probe's 35 and 33 actions): the rebuilt classic page has 8 954 records; over the records measured
in both, the residual is 0 px for act, user, think, write, command and skill, −0.2 px commentary,
+12.6 px assistant, +2.3 px attachment and −82 px tool (seven records, some of them open); the
replay's turn under `P` stays within 2 of the recording after every action. The shell: 2 101 units
of 2 101; residuals −0.9 px user, +0.1 px assistant, −56 px process (its rows are the builders' own
heights, not the recording's — the export carries a unit's height, not a row's); the replay within
3. Three runs of each on this machine: the classic replay's worst delta 2, 2, 2; the shell's 3, 3, 3
— the bound is the range's top, not a guess.

The runaway exports (the #194 probe's live cases: the owner's session at 2 946 and 2 956 records
when the page opened, 21 wheels while the tail grows; classic 13 deltas, 5 of them rewrites; shell
23, 14 rewrites) are the fixtures that make `growth` execute — the deltas after the open replayed as
timed appends on the recorded clock (`steps` and `growth` count from the open, so the two stay in
step). The rebuilt classic page has 2 961 records of 2 961 (residuals 0 px act, user and think,
−1.1 px commentary, +17.4 px assistant); the replay within 3 after every action. The shell: 675
units of 675 (−44 px process, +5 px assistant); within 1.

**The parity instrument**: the classic walk export replayed on the SHELL — the synthetic session is
surface-neutral, so `replay` takes the surface, and the same gestures are run on the other page
against the classic recording. What it measured: the shell builds 2 101 units from the same
transcript (as its own export said), its page is 448 501 px tall where the classic page is
866 468 (−48 %: the process rows are compact by design); after the commanded moves both pages show
the same turn (the end: 863 and 863; the jump: 766 and 766); over the walk's thirty wheels of
400 px the shell runs AHEAD of the classic page, monotonically, by 5 or 6 turns at the end (five
runs: 6, 6, 5, 5, 5 — the classic page moved 766 → 772, the shell 766 → 776/778), and is never behind
it. That is the two pages' layouts, not the engine — the same pixels cover more turns on the
shorter page — so the case pins it two-sided: a commanded move within the within-surface
tolerance, a wheel never behind by more than that tolerance (a shell that moved less than the
classic page is broken), ahead by at most the measured 6 (`CROSS_SURFACE_DRIFT`). The number is
the height ratio's and so the platform's fonts'; a different figure on CI is recorded here and
re-pinned as a stated decision, never widened past a red run.

Approximations that stand: a rewrite is replayed as an append (the runaway exports carry 19 of
them and the replay still lands within 3), a fold as the fold nearest the reader, and drags,
controls and pointer moves are not replayed.

Held by `sandbox_calibration_measures_prose_on_both_surfaces`, `sandbox_walk_classic_replays`,
`sandbox_walk_app_replays`, `sandbox_runaway_classic_live_replays` and
`sandbox_runaway_app_live_replays` (each asserting an empty violation ring and the turn within 3
after every action), `sandbox_walk_classic_export_replays_on_the_shell` (the parity pin above),
`history_fixtures_carry_no_content` over `tests/fixtures/history/` (the walk and the runaway
exports of both pages: no uuid, no path, no transcript name, no string long enough to be prose),
and the node contract's pin on both pages' `commentary` kind.
