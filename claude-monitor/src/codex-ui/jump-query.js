// The ⌘K box's own query (design/global-search.md): a jump-to over agents, projects and sessions.
// It knows exactly two qualifiers, `agent:` and `project:`, and everything else is text matched
// against names. It shares NOTHING with the in-session search grammar (shared/search.js) — the
// owner, 2026-09-28: "we should decouple mac-K from the shared grammar entirely" — so a change to
// the session box's filters can never change what this box finds.

/** `raw` → `{agents, projects, words, text}`: the values of every `agent:`/`project:` token (lowercased,
 *  deduplicated, in the order typed) and the rest of the box, trimmed: `words` as typed, for the search in
 *  conversations, and `text` lowercased, for matching names. A key with no value (`project:` mid-type) is text, so a reader mid-word is not suddenly
 *  searching nothing; a token's own leading space goes with it. */
function parseJumpQuery(raw) {
  const out = { agents: [], projects: [] };
  const rest = String(raw ?? "").replace(/(^|\s)(agent|project):(\S+)/gi, (whole, lead, key, value) => {
    const list = key.toLowerCase() === "agent" ? out.agents : out.projects;
    const v = value.toLowerCase();
    if (!list.includes(v)) list.push(v);
    return "";
  });
  out.words = rest.trim();
  out.text = out.words.toLowerCase();
  return out;
}

/** Whether an answer of the index holds a list to match against (#s1424). One monitor's always does
 *  (`machines` is empty). Over several machines (how each answered) one of them must have answered,
 *  now (`live`) or before (`stale`): the merged source stops waiting long before a machine's first
 *  scan need end. */
const listHasCome = machines => !machines.length || machines.some(m => m.state === "live" || m.state === "stale");

/** Empty-state wording for the ⌘K jump-to dialog when no row matches: keeps neutral "No matches"
 *  for an empty input (e.g. a fresh install with no sessions), otherwise explains that ⌘K matches
 *  names only: agents', projects' and sessions', and over several machines the machine's a row
 *  names; under `project:` a project's path too, and under `agent:` an agent's id. It does not say
 *  that nothing has the name: `agent:` or `project:` may have left out the session that does. Until
 *  a list has come (`read` false) there is nothing to match, typed or not: it says the list is being
 *  read; that no machine has answered, once each of `machines` has failed to; or, when the last
 *  reading failed, what the list's own toast says (#s1424). */
function emptyJumpMessage(raw, read = true, failed = false, machines = []) {
  if (!read) {
    if (failed) return "Session scan failed — retrying";
    return machines.length && machines.every(m => m.state === "failed") ? "No machine has answered yet" : "Reading the session list…";
  }
  return String(raw ?? "").trim()
    ? "No agent, project or session name matches."
    : "No matches";
}

/** How many past searches are kept (#s1493), and how many stand before the rest are asked for. */
const PAST_KEPT = 30, PAST_SHOWN = 5;
/** Two searches are the same one whatever case they were typed in. */
const samePast = (one, other) => one.toLowerCase() === other.toLowerCase();
/** The past searches as the page's store holds them (`stored`, its string or null), the newest first. */
function readPast(stored) {
  let list = null;
  try { list = JSON.parse(stored || "null"); } catch (_) {}
  return Array.isArray(list) ? list.filter(words => typeof words === "string" && words.trim()).slice(0, PAST_KEPT) : [];
}
const dropPast = (list, words) => list.filter(kept => !samePast(kept, words));
/** `list` with `raw`, the box as typed, as its newest. One letter is no search yet, and a pasted page none to
 *  offer again. */
function keepPast(list, raw) {
  const words = String(raw ?? "").trim();
  return [...words].length < 2 || words.length > 200 ? list : [words, ...dropPast(list, words)].slice(0, PAST_KEPT);
}

export { parseJumpQuery, listHasCome, emptyJumpMessage, PAST_SHOWN, readPast, dropPast, keepPast };
