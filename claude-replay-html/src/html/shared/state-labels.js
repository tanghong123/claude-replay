// SHARED between the app shell (served as an ES module at /monitor-ui/shared/…) and the html
// crate's pages (inlined by html_export/shared.rs). Conventions the inliner relies on: no
// imports, exactly one trailing `export { … };` line.
//
// ONE table from the tracker's verdict (`agentState`: busy / wait / idle, `stateReason`: the
// reasons claude-replay-engine's StateReason emits) to the words a person reads — the chip and
// the info pane in the app shell — so every surface says the same thing about the same row
// (#44, design/monitor-shell-duplication.md §1(f)). A row from an index that has not derived a
// verdict yet carries only the legacy `state` (growing / idle / finished); the fallbacks below
// read it the way every shell always did.

/** Labels by coarse state — the fallback when a reason has no wording of its own. */
const STATE_LABELS = { busy: "Running", wait: "Needs you", idle: "Idle" };

/**
 * Labels by reason. Every StateReason the engine emits has a row here; the monitor's
 * `every_tracker_reason_has_a_label` test holds this table to the Rust enum.
 */
const REASON_LABELS = {
  permission: "Awaiting permission",
  question: "Awaiting an answer",
  "plan-approval": "Awaiting approval",
  "ended-question": "Awaiting a reply",
  "queued-prompt": "Prompt queued",
  done: "Done",
  exited: "Done",
  error: "Tool failed",
  failed: "Turn failed",
  stalled: "Stalled",
  quiet: "Last updated a while ago",
  "exited-mid-work": "Exited abnormally",
  thinking: "Thinking",
  tool: "Running a tool",
  "background-work": "Waiting on background work",
  fleet: "Running a fleet",
  starting: "Starting"
};

/** The reasons the table knows — the contract test enumerates the engine's list against it. */
const REASONS = Object.keys(REASON_LABELS);

/** The verdict a row displays: `{ state, reason, label }`, legacy `state` folded in. `now` is epoch
 *  seconds: a quiet row's words count from its last record, so they move with the clock (#s1286). */
function displayState(row, now = Date.now() / 1000) {
  const state = row.agentState || (row.state === "growing" ? "busy" : "idle");
  const reason = row.stateReason || (row.state === "finished" ? "exited" : row.state);
  const label = reason === "quiet" ? lastUpdated(row.lastRecordAt, now) : REASON_LABELS[reason];
  return { state, reason, label: label || STATE_LABELS[state] || reason };
}

/** "Last updated 12 min ago" (#s1286, the owner's words on #s1283), then hours and days. A row with no
 *  time, or one later than `now` (another machine's clock), says "a while ago". */
function lastUpdated(at, now) {
  const minutes = Math.floor((now - Date.parse(at || "") / 1000) / 60);
  if (!(minutes >= 0)) return REASON_LABELS.quiet;
  if (minutes < 60) return `Last updated ${minutes} min ago`;
  const days = Math.floor(minutes / 1440), count = days || Math.floor(minutes / 60), unit = days ? "day" : "hour";
  return `Last updated ${count} ${unit}${count === 1 ? "" : "s"} ago`;
}

/**
 * The three buckets a reader sorts the list by (#202) — a PARTITION of the tracker's vocabulary,
 * every row in exactly one, keyed by the reason the row displays (a `wait` state always carries
 * a wait reason, so the reason decides; the state is the fallback for a reason this table has
 * never heard of):
 *
 *   active  — busy: more progress is coming without anyone — thinking, running a tool, waiting on
 *             its own background work, starting, a queued prompt about to run;
 *   blocked — nothing more happens until a person acts: a WAIT state (a modal — permission, a
 *             question dialog, plan approval), or an idle reason that cut the agent's own work
 *             short — a turn that ended with a question, a failure, a stall, an exit mid-work;
 *   idle    — finished with nothing owed: the turn ended with an answer (`done`), or the process
 *             is gone (`exited`); or gone quiet in a turn nobody can tell the end of (`quiet`).
 *
 * "Needs attention" IS the blocked bucket — `needsPerson` below is that test and nothing else.
 * A session whose turn simply ended is idle even though its agent now waits for the next
 * prompt: that is the reader's move, not the agent's need, and `denoteState` marks such a row
 * "New result" until the reader opens it. The monitor's `every_tracker_reason_has_a_label` test
 * holds this table to the Rust enum as it holds the labels.
 */
const REASON_BUCKETS = {
  permission: "blocked",
  question: "blocked",
  "plan-approval": "blocked",
  "ended-question": "blocked",
  error: "blocked",
  failed: "blocked",
  stalled: "blocked",
  "exited-mid-work": "blocked",
  "queued-prompt": "active",
  thinking: "active",
  tool: "active",
  "background-work": "active",
  fleet: "active",
  starting: "active",
  done: "idle",
  exited: "idle",
  quiet: "idle"
};

/** The bucket names, in the order a filter lists them. */
const BUCKETS = ["active", "blocked", "idle"];

/** Which bucket the row is in: `active`, `blocked` or `idle`. */
function sessionBucket(row) {
  const s = displayState(row);
  return REASON_BUCKETS[s.reason] || (s.state === "busy" ? "active" : s.state === "wait" ? "blocked" : "idle");
}

/** Whether the row needs a person — the blocked bucket, by the one definition above. */
function needsPerson(row) {
  return sessionBucket(row) === "blocked";
}

/**
 * What the Blocked checkbox selects, in the words of the predicate — the ONE text the control
 * shows (its title), so it says exactly what `needsPerson` tests.
 */
const BLOCKED_SUMMARY = "Blocked sessions — waiting on you for a permission, an answer or a plan approval, or stopped short by a failure, a stall or an exit mid-work";

/** Six hours: how far back the filter's recent choice reaches (#202 set an hour; #s253, the owner:
 *  "make it 6 hours", after an idle session an hour and five minutes old dropped out of view). */
const RECENT_SECS = 6 * 3600;

/** The session filter's three checkboxes, in the order the sheet lists them. */
const FILTER_BUCKETS = ["recent", "blocked", "idle"];
const FILTER_LABELS = { recent: "Active in the last 6 hours", blocked: "Blocked", idle: "Idle" };

/**
 * Which of the filter's buckets a row is in — one or two (#202): `recent` when the row is busy
 * or its last activity (`activityTs`, epoch seconds) is within `RECENT_SECS`; `blocked` when it
 * needs a person (`needsPerson`); `idle` when neither. Recent and blocked overlap on purpose —
 * the owner's recent choice is everything with activity in the last six hours, a blocked
 * session among them — so the three COVER the rows rather than partition them; the state
 * partition (`sessionBucket`) is what a chip and the design's table read.
 */
function sessionFilterBuckets(row, now = Date.now() / 1000) {
  const out = [];
  if (displayState(row).state === "busy" || (Number(row.activityTs) || 0) > now - RECENT_SECS) out.push("recent");
  if (needsPerson(row)) out.push("blocked");
  if (!out.length) out.push("idle");
  return out;
}

/**
 * The marker a session row carries — `{ label, tone }` — or null when there is nothing to
 * say: running, waiting (tone `wait`, `wait inferred` when the tracker only inferred it),
 * a reply owed, a failure, else "New result" when the row moved past `lastRead` (the
 * viewer's own read mark, epoch seconds; 0 = never read).
 */
function denoteState(row, lastRead = 0) {
  const s = displayState(row);
  if (s.state === "busy") return { label: STATE_LABELS.busy, tone: "busy" };
  if (s.state === "wait") return { label: s.label, tone: `wait${row.stateConfidence === "inferred" ? " inferred" : ""}` };
  if (["question", "ended-question"].includes(s.reason)) return { label: "Awaiting reply", tone: "attention" };
  // Every other row that needs a person (a failed tool or turn, a stall, an exit mid-work) is
  // marked as the danger it is. The test is the blocked bucket's own (`needsPerson`), not a list
  // of reasons: a list of its own once left out `failed`, and a turn the API killed drew the
  // green "New result" mark, which reads as success (#s1024).
  if (needsPerson(row)) return { label: s.label, tone: "danger" };
  // #s1286: its turn isn't finished, so there is no result to mark as new.
  if (s.reason === "quiet") return null;
  if ((row.activityTs || 0) > Number(lastRead || 0)) return { label: "New result", tone: "unread" };
  return null;
}

export { STATE_LABELS, REASON_LABELS, REASONS, REASON_BUCKETS, BUCKETS, BLOCKED_SUMMARY, RECENT_SECS, FILTER_BUCKETS, FILTER_LABELS, displayState, sessionBucket, sessionFilterBuckets, needsPerson, denoteState };
