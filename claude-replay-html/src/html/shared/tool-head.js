// The tool head both pages compose (#117, design/rendering-parity-audit.md row 3.4): the
// display-name rule and the STATE a head's chips carry — exit code, status word, duration and
// line count. The server ships chips as text ("exit 1 · 2.50s", "declined · 42ms", "12 lines",
// "+3", "−1", "launched") with a class for failure presentation; the classic page shows the
// chips as they are and the app shell folds them into one state pill. Until now the app shell
// derived that state by regex over the chip text (/fail|error/ and /running|active/ — the
// second matched nothing the server writes) and lost the exit code the moment it said
// "failed". Now both pages read the head through this module: the words are pinned HERE, from
// the emitters (present.rs tool_execution_summary and spawn_chip, model.rs done_verb, mod.rs
// chips), and a head's state, exit and duration are facts rather than a pattern match.
//
// Shared-module conventions (html_export/shared.rs): no imports, one trailing `export` line.

/** Claude Code labels Edit/MultiEdit as Update; every other tool keeps its name (present.rs
 *  display_name, which the server already applies — this is the same rule on the page, so a
 *  head that reaches a page unnamed by the server still reads the same). A null-prototype map:
 *  a tool called "constructor" or "toString" must not pick up an Object.prototype member. */
const DISPLAY_NAMES = Object.assign(Object.create(null), { Edit: "Update", MultiEdit: "Update" });

function displayName(name) {
  const n = String(name ?? "");
  return DISPLAY_NAMES[n] || n;
}

/** The status words the server writes into a chip, and what each means for the head.
 *  A head carries NO liveness: "launched" is the launch EVENT of an async spawn
 *  (present.rs spawn_chip — it reads "launched" whatever the spawn's status, because the
 *  terminal verb arrives on a separate AgentDone record), so it must never be read as
 *  "still running" or every finished sub-agent in a closed session looks in-flight. */
const FAILED_WORDS = new Set(["failed", "killed"]); // failure presentation, each keeping its word
const REFUSED_WORDS = new Set(["declined", "blocked", "cancelled"]); // failure presentation, each keeping its word (#s600: blocked)
const DONE_WORDS = new Set(["completed", "done", "finished", "stopped", "launched", "waiting"]);
/** #s929: a sub-agent's report that it waits on its own background work (model.rs done_verb,
 *  #s917) is no failure and no finish: the head's state is its own, "waiting", until the agent's
 *  next report, which is a record of its own. */
const WAITING_WORD = "waiting";
const EXIT = /^exit (-?\d+)$/;
const LINES = /^(\d+) lines$/;
/** format_tool_duration: "42ms", "2.50s", "7s", "1m 5s", "12µs", "40ns". */
const DURATION = /^\d+(?:\.\d+)?(?:ms|µs|ns|s)$|^\d+m \d+s$/;

/** The chips' text as one line — what a completed pill shows. */
function chipText(chips) {
  return chips.map(c => (c && c.x) || "").filter(Boolean).join(" · ");
}

/** Read a record head: its display name, target and chips, and the facts the chips carry —
 *  `state` (failed | waiting | completed, or null when there is no chip at all, so a chipless
 *  head keeps its renderer's own word), `status` (the wire word), `exit`, `duration`, `lines`. */
function toolHead(head) {
  const h = head || {};
  const chips = Array.isArray(h.chips) ? h.chips : [];
  let exit = null;
  let duration = "";
  let status = "";
  let lines = null;
  let failed = false;
  for (const chip of chips) {
    if (chip && chip.c === "fail") failed = true;
    for (const piece of String((chip && chip.x) || "").split(" · ")) {
      let m;
      // The exit code is a fact, not the verdict (#s126): the server classes a failure chip
      // "fail" (present.rs tool_execution_failed), and a non-zero exit the client called no
      // failure (Qwenwork's grep exit 1, "No matches found") reaches the page unclassed.
      if ((m = EXIT.exec(piece))) exit = Number(m[1]);
      else if (DURATION.test(piece)) duration = piece;
      else if ((m = LINES.exec(piece))) lines = Number(m[1]);
      else if (FAILED_WORDS.has(piece) || REFUSED_WORDS.has(piece)) {
        status = piece;
        failed = true;
      } else if (DONE_WORDS.has(piece)) status = piece;
    }
  }
  const state = failed ? "failed" : status === WAITING_WORD ? "waiting" : chips.length ? "completed" : null;
  return { name: displayName(h.name), target: h.target || "", chips, text: chipText(chips), state, status, exit, duration, lines, failed };
}

/** The one-pill label: a failure keeps the server's own word (failed, killed, declined,
 *  blocked, cancelled — "failed" when only the chip's class says so) and names its exit code; anything
 *  else shows the chips' text. */
function stateLabel(th) {
  if (th.state !== "failed") return th.text;
  const word = th.status || "failed";
  const text = th.text || "";
  // CHIP-FAITHFUL (#234). A failure used to DISCARD `th.text` and rebuild the pill from two
  // fields, so whatever else the chips carried was lost — the parity audit caught a failed Bash
  // reading `1 lines failed` on the classic page and bare `failed` on the shell.
  //
  // The first fix appended `th.lines`, and it was wrong in the other direction: on the fixture
  // behind `tool_heads_carry_state_exit_and_duration` the classic chip is `exit 1 · 2.50s` with
  // no count at all, so the shell then said MORE than the page it was matched to. Two fixtures,
  // two chip sets, and a rule keyed on one field is right for one and wrong for the other — the
  // tell that the rule had the wrong shape. That attempt shipped in v1.274.0 and was reverted.
  //
  // So: show what the chips say, and add the failure word only when they do not already say it.
  // Nothing is invented and nothing is dropped, and neither fixture is special.
  return text.split(" · ").includes(word) ? text : text ? `${word} · ${text}` : word;
}

/* ── the head's click cycle (#129) ────────────────────────────────────────
 * A tool head shows its target on one line: for a Bash call that is the command, and a long
 * command is clipped. The output was the only thing a click could reveal, so the command a
 * reader wanted — the flags, the heredoc, the far end of a pipeline — was unreachable.
 *
 * The owner's cycle, from folded: one click opens the OUTPUT, the next opens the COMMAND
 * (output stays), and the next folds it all back to the one line. #129 had a fourth step that
 * folded the command back with the output still open, so the way out took two clicks; the
 * owner dropped it (#s698, Hong: "one-line message -> expand output -> expand command line ->
 * collapse command line -> collapse output. I'd like to skip the third step").
 *
 * A head with nothing clipped keeps the plain two-state toggle: an extra click to close a fold
 * whose target already fits would be a tax on every short call, and row density is what makes a
 * long transcript readable. */
const HEAD_STEPS = [
  { open: false, full: false },
  { open: true, full: false },
  { open: true, full: true },
];

/** Where a click takes a head. `clipped` is the page's measurement — does the target overflow
 *  its one line — because only then is there a third state worth stopping at. */
function nextHeadStep(step, clipped) {
  const at = Number(step) || 0;
  if (!clipped) return at === 0 ? 1 : 0;
  return (at + 1) % HEAD_STEPS.length;
}

/** What a step shows: the output open, and the target at full length. */
function headStepState(step) {
  return HEAD_STEPS[Number(step) || 0] || HEAD_STEPS[0];
}

/** The step a head is at, given what it is showing — for a head whose state a page restored
 *  (a remembered fold, an authored-open block) rather than clicked into. */
function headStepOf(open, full) {
  if (!open) return 0;
  return full ? 2 : 1;
}

export { displayName, toolHead, stateLabel, HEAD_STEPS, nextHeadStep, headStepState, headStepOf };
