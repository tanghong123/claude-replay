// The merged source (#s541, design/monitor-hub.md D6; the owner's choice on #s539: "build the merge into
// the kit (each part its own server, a machine label and stale heads on rows)"). ONE server, answered
// in the page, over the session lists of several machines, each read through that machine's own
// backend handle. A host that lists the sessions of more than one machine (the native app, over
// every paired Mac) hands it to the session list as its `backend`; the list draws what it answers as
// it draws one monitor's, and reads the row's `machine` for its label.
//
// It answers the routes the list reads, and the search in all conversations, and no other:
// - `/api/sessions`: every machine's groups, each row and group naming its machine in `machine`, and
//   every id and key the list matches on written `<machine>/<id>`, so the same path on two machines
//   is two groups and nothing nests across machines; and `machines`, how each machine answered: its
//   label, `live`, `stale` (its last answer, kept), `waiting` (no answer yet) or `failed` (none, and
//   why), and since when its rows are from. What was hidden on a machine and has no row there
//   (`hiddenUnlisted`, #s1414) comes with its machine and key the same way.
// - `/api/ignore`: a hide or a restore, sent to the row's machine with the machine taken off the key.
//   One the machine refuses names that machine in its words (#s1426).
// - `/api/layout`: no other app's arrangement. Each machine has its own apps, and N apps' orders make
//   no one list; they come with the arrangement by machine (D7, phase 2). Each source is answered as
//   one that cannot be read, so the list offers it with the reason and lets nobody choose it.
// - `/api/find` (#s1437): what was said on every machine, each searching its own: the lines newest
//   first, their sessions' ids written as a row's, and `machines`, how each machine's search went:
//   `searched`, `searching` (no answer yet), `old` (its monitor has no such search) or `failed`. The
//   page asks the same words again while one is missing, and then only that one is asked again.
// Nothing else: the view reads one machine's handle, never this one (D8).
//
// It keeps nothing to stop. Each ask of the list asks every machine that has no ask still out, waits
// at most `timeout` for the machines that were on time before, and answers with each machine's last
// good answer, so one slow machine never holds the list (R6): a machine already late is not waited
// for again, and its answer is kept for the next ask when it comes. An ask still out after eight
// times `timeout` is given up (its fetch aborted), so a machine gone quiet is asked afresh.

import { machineShortLabel, olderAge } from "./session-list.js";

/** The routes the merged source answers in the page, and asks each machine's handle for. */
const SESSIONS = "/api/sessions", LAYOUT = "/api/layout", IGNORE = "/api/ignore", FIND = "/api/find";

/** How long a search waits for the other machines once it has begun (ms): a little more than a monitor
 *  itself takes at most to answer while it reads sessions. And the most lines it answers with, a
 *  monitor's own number. */
const FIND_WAIT = 600, FIND_ROWS = 40;

/** The other apps whose arrangement one monitor's list can follow (session-list.js `ARRANGE_SOURCES`). */
const SOURCES = Object.freeze(["claude-app", "codex-app", "herdr"]);

/** A row's fields that name a session, written `<machine>/<id>`: the ones the list matches on. */
const ROW_IDS = Object.freeze(["id", "family", "sideOf", "startedBy", "continuedIn", "ignoreKey"]);

const answer = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const tagged = (machine, value) => `${machine}/${value}`;

/** A merged id or key as its machine and the machine's own (`"mac-mini/s:abc"` → `{ machine:
 *  "mac-mini", id: "s:abc" }`), split at the first "/", which no machine's key holds; null for one
 *  with no machine. */
export function splitMachineId(id) {
  const text = typeof id === "string" ? id : "";
  const at = text.indexOf("/");
  return at > 0 ? { machine: text.slice(0, at), id: text.slice(at + 1) } : null;
}

/** One machine's group as the merged list holds it, its answer `minutes` old: each row's age grows
 *  with it, so a machine that is gone does not keep its rows at "just now" and at the top of the list
 *  that goes by age. */
function mergeGroup(machine, group, minutes) {
  const rows = (group.rows || []).map(row => {
    const out = { ...row, machine };
    if (minutes >= 1 && typeof row.activity === "string") out.activity = olderAge(row.activity, minutes);
    for (const field of ROW_IDS) if (typeof row[field] === "string" && row[field]) out[field] = tagged(machine, row[field]);
    return out;
  });
  const out = { ...group, machine, rows };
  if (typeof group.ignoreKey === "string" && group.ignoreKey) out.ignoreKey = tagged(machine, group.ignoreKey);
  return out;
}

/** The merged source over `machines`, each `{ machine, label, handle }`: a key of the host's with no
 *  "/" in it (the native app's machine id), the name a reader knows it by, and its backend handle.
 *  `timeout` is how long an ask waits for the machines (ms); `now` the clock, for a test.
 *
 *  It returns a backend handle the list takes as its `backend`, with three members of its own:
 *  `machines()`, each machine's state as the last answer said it; `locate(id)`, a merged row's
 *  machine (`{ machine, label, handle, id, row }`, `id` and `row` as that machine wrote them, or
 *  null); and `forView(list, machine)`, the session view's row options for a view mounted on that
 *  machine's handle (`selectedId`, `sessionRow`, `sessionWorkers`, in the machine's own ids), with
 *  `listId(id)`, the list's id for one of them. Its URLs are refused: nothing is read from it but
 *  the list's routes. */
export function mergedBackend(machines, { timeout = 4000, now = () => Date.now() } = {}) {
  if (!Array.isArray(machines) || !machines.length) throw new Error("mergedBackend takes the machines it merges, as [{ machine, label, handle }]");
  const parts = new Map();
  for (const entry of machines) {
    const machine = entry?.machine;
    if (typeof machine !== "string" || !machine || machine.includes("/")) throw new Error(`mergedBackend names each machine by a key with no "/" in it, not ${JSON.stringify(machine ?? null)}`);
    if (parts.has(machine)) throw new Error(`mergedBackend has two machines named ${machine}`);
    if (typeof entry.handle?.fetch !== "function") throw new Error(`mergedBackend reads ${machine} through a backend handle (backendHandle()), and was given none`);
    parts.set(machine, { machine, label: String(entry.label || machine), handle: entry.handle, data: null, rows: new Map(), at: null, error: null, overdue: false, out: null, finds: true });
  }
  const seconds = ms => ms >= 1000 ? `${Number((ms / 1000).toFixed(1))} s` : `${ms} ms`;
  const waited = seconds(timeout), hold = timeout * 8;

  /** A machine's answer kept, with its rows by id as the view reads them: each with its group, whose
   *  label and directory the view's head and Info name, as a monitor's own list gives its rows. */
  const keep = (part, data) => {
    part.data = data && typeof data === "object" ? data : { groups: [] };
    part.rows = new Map();
    for (const group of part.data.groups || []) for (const row of group.rows || []) if (typeof row?.id === "string") part.rows.set(row.id, { ...row, _group: group });
  };

  // One ask of a machine at a time: a machine still answering the last ask is not asked again. One
  // whose answer an ask stopped waiting for is overdue until it answers, or until it is given up. Its
  // last trouble stands until the new ask settles, so a machine read while it is being asked again
  // reads as it last did; while it is overdue, that is what its state says.
  const ask = part => {
    if (part.out) return part.out;
    const stop = typeof AbortController === "function" ? new AbortController() : null;
    let gaveUp = false;
    const timer = setTimeout(() => { gaveUp = true; stop?.abort(); }, hold);
    const out = Promise.resolve()
      .then(() => part.handle.fetch(SESSIONS, stop ? { cache: "no-store", signal: stop.signal } : { cache: "no-store" }))
      .then(response => { if (!response.ok) throw new Error(`HTTP ${response.status}`); return response.json(); })
      .then(data => { keep(part, data); part.at = now(); part.error = null; },
        error => { part.error = gaveUp ? `no answer in ${seconds(hold)}` : String(error?.message || error || "no answer"); })
      .finally(() => { clearTimeout(timer); part.overdue = false; if (part.out === out) part.out = null; });
    part.out = out;
    return out;
  };
  const state = part => {
    const trouble = part.overdue ? `no answer in ${waited}` : part.error;
    return {
      machine: part.machine,
      label: part.label,
      state: part.data ? (trouble ? "stale" : "live") : trouble ? "failed" : "waiting",
      since: part.at == null ? null : new Date(part.at).toISOString(),
      error: trouble,
    };
  };

  const sessions = async () => {
    const asks = [...parts.values()].map(part => [part.overdue, ask(part)]).filter(([late]) => !late).map(([, out]) => out);
    let timer = 0;
    await Promise.race([Promise.all(asks), new Promise(resolve => { timer = setTimeout(resolve, timeout); })]);
    clearTimeout(timer);
    for (const part of parts.values()) if (part.out) part.overdue = true;
    const groups = [], hiddenUnlisted = [];
    let ignoredCount = 0;
    for (const part of parts.values()) {
      if (!part.data) continue;
      ignoredCount += Number(part.data.ignoredCount) || 0;
      const minutes = Math.floor((now() - part.at) / 60_000);
      for (const group of part.data.groups || []) groups.push(mergeGroup(part.machine, group, minutes));
      // #s1414: what was hidden there and has no row, its key and its machine written as a group's are.
      for (const entry of Array.isArray(part.data.hiddenUnlisted) ? part.data.hiddenUnlisted : []) if (typeof entry?.ignoreKey === "string" && entry.ignoreKey) hiddenUnlisted.push({ ...entry, machine: part.machine, ignoreKey: tagged(part.machine, entry.ignoreKey) });
    }
    return answer({ groups, ignoredCount, ...(hiddenUnlisted.length ? { hiddenUnlisted } : {}), machines: [...parts.values()].map(state) });
  };

  const ignore = async query => {
    const op = query.has("add") ? "add" : query.has("remove") ? "remove" : null;
    const where = op ? splitMachineId(query.get(op)) : null;
    const part = where && parts.get(where.machine);
    if (!part || !where.id) return answer({ ok: false, error: "no machine of this list holds that key" }, 404);
    // #s1426: a refusal says which machine it is from, by the name the list shows for it. It
    // answers 200, since the list reads the words of no other answer.
    const refusal = why => answer({ ok: false, error: `on ${machineShortLabel(part.label, [...parts.values()].map(other => other.label))}, ${why}` });
    let response;
    try { response = await part.handle.fetch(`${IGNORE}?${op}=${encodeURIComponent(where.id)}`, { cache: "no-store" }); }
    catch (error) { return refusal(String(error?.message || error || "no answer")); }
    if (!response.ok) return refusal(`HTTP ${response.status}`);
    // No body, or none that is JSON, is done, as over one machine.
    let said = null;
    try { said = await response.json(); } catch (_) {}
    if (said?.ok === false) return refusal(said.error || "the monitor changed nothing");
    return answer(said ?? { ok: true });
  };

  // #s1437: the words last searched for, with each machine's part: its answer, or its ask still out.
  // Another search takes its place and leaves it to end by itself; one its reader gave up is stopped.
  let searched = { path: "", found: new Map() };
  const look = (part, mine, path) => {
    const each = mine.found.get(part.machine) || { machine: part.machine, label: part.label, reply: null, error: null, old: false, out: null };
    mine.found.set(part.machine, each);
    if (each.out || each.old || (each.reply && !(each.reply.read < each.reply.of))) return;
    const stop = typeof AbortController === "function" ? new AbortController() : null;
    let gaveUp = false;
    const timer = setTimeout(() => { gaveUp = true; stop?.abort(); }, hold);
    each.stop = stop;
    each.out = Promise.resolve()
      .then(() => part.handle.fetch(path, stop ? { cache: "no-store", signal: stop.signal } : { cache: "no-store" }))
      .then(async response => {
        // A host may answer a path it doesn't know with a page of its own; an answer that breaks off is none.
        const reply = response.ok ? await response.json().catch(error => { if (error?.name === "SyntaxError") return null; throw error; }) : null;
        const found = reply?.t === "find" && Array.isArray(reply.sessions);
        if (!found && !response.ok && response.status !== 404) throw new Error(`HTTP ${response.status}`);
        part.finds = found;
        Object.assign(each, found ? { reply, error: null } : { old: true, error: null });
      })
      .catch(error => { each.error = gaveUp ? `no answer in ${seconds(hold)}` : String(error?.message || error || "no answer"); })
      .finally(() => { clearTimeout(timer); each.out = each.stop = null; });
  };
  const find = async (url, signal) => {
    const path = `${FIND}${url.search}`, words = (url.searchParams.get("q") || "").trim();
    // Without words it is a box that opens: what was found before is old, and a machine that had no such
    // search may have been upgraded.
    if (!words || searched.path !== path) searched = { path, found: new Map() };
    const mine = searched, each = () => [...mine.found.values()];
    for (const part of parts.values()) {
      if (words && !part.finds) mine.found.set(part.machine, { machine: part.machine, label: part.label, old: true });
      else {
        // Too old as these words were asked, and it has answered a search since.
        if (mine.found.get(part.machine)?.old) mine.found.delete(part.machine);
        look(part, mine, path);
      }
    }
    await new Promise(resolve => {
      let enough = false;
      const settle = () => { clearTimeout(soon); clearTimeout(last); signal?.removeEventListener("abort", givenUp); resolve(); };
      const see = () => { if (!each().some(one => one.out) || (enough && each().some(one => one.reply))) settle(); };
      const givenUp = () => { if (searched === mine) searched = { path: "", found: new Map() }; for (const one of each()) one.stop?.abort(); settle(); };
      const soon = setTimeout(() => { enough = true; see(); }, Math.min(FIND_WAIT, timeout)), last = setTimeout(settle, timeout);
      signal?.addEventListener("abort", givenUp, { once: true });
      for (const one of each()) one.out?.then(see);
      if (signal?.aborted) givenUp(); else see();
    });
    const replies = each().filter(one => one.reply);
    if (each().every(one => one.old)) return answer({ error: "no machine of this list searches conversations" }, 404);
    if (!replies.length) return answer({ error: "no machine has answered yet" }, 504);
    const sum = field => replies.reduce((all, { reply }) => all + (Number(reply[field]) || 0), 0);
    const lines = replies.flatMap(({ machine, reply }) => reply.sessions.map(line => ({ ...line, machine, id: tagged(machine, line.id) }))).sort((x, y) => (y.ts || 0) - (x.ts || 0));
    // The days covered are said only where every machine means the same ones.
    const days = new Set(replies.map(({ reply }) => reply.days)), missed = sum("missed");
    return answer({
      t: "find", ...(days.size === 1 ? { days: [...days][0] } : {}), sessions: lines.slice(0, FIND_ROWS),
      more: lines.length > FIND_ROWS || replies.some(({ reply }) => reply.more), read: sum("read"), of: sum("of"), ...(missed ? { missed } : {}),
      machines: each().map(({ machine, label, reply, old, error }) => ({ machine, label, state: error ? "failed" : reply ? "searched" : old ? "old" : "searching", error: error || null })),
    });
  };

  const route = async (path, init) => {
    let url;
    try { url = new URL(String(path), "http://merged.invalid"); } catch (_) { return answer({ error: "not a server path" }, 404); }
    if (url.pathname === SESSIONS) return sessions();
    if (url.pathname === IGNORE) return ignore(url.searchParams);
    if (url.pathname === FIND) return find(url, init?.signal);
    if (url.pathname === LAYOUT) return url.searchParams.has("source") ? answer({ error: "no other app's arrangement over several machines" }, 404) : answer({ sources: SOURCES.map(source => ({ source, available: false, reason: "Not over several machines" })) });
    return answer({ error: `the merged source answers the session list's routes alone, not ${url.pathname}` }, 404);
  };

  const locate = id => {
    const where = splitMachineId(id);
    const part = where && parts.get(where.machine);
    return part ? { machine: part.machine, label: part.label, handle: part.handle, id: where.id, row: part.rows.get(where.id) || null } : null;
  };
  const refused = name => () => { throw new Error(`the merged source answers the session list's routes alone; it has no ${name}`); };

  return Object.freeze({
    base: "",
    local: false,
    paired: false,
    version: null,
    mdrevVersion: () => "",
    mdrevMoved: () => {},
    url: refused("URL"),
    fetch: (path, init) => route(path, init),
    mdrevUrl: refused("mdrev"),
    mdrevFetch: refused("mdrev"),
    machines: () => [...parts.values()].map(state),
    locate,
    forView: (list, machine) => {
      if (!parts.has(machine)) throw new Error(`the merged source has no machine named ${machine}`);
      const listId = id => tagged(machine, id);
      return {
        listId,
        selectedId: () => { const where = splitMachineId(list.selected()); return where && where.machine === machine ? where.id : ""; },
        sessionRow: id => locate(listId(id))?.row || null,
        sessionWorkers: id => list.workers(listId(id)).map(row => locate(row.id)?.row).filter(Boolean),
      };
    },
  });
}
