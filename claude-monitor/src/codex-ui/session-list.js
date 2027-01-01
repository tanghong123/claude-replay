// The app shell's session list as ONE list (#s206). Pure, and importing only the shared grouping and
// the shared state table, so the contract test runs it under node. It is the app shell's alone: the
// classic page has no flat list, so it stays out of the shared modules every exported page inlines.
import { families, groupSessions } from "./shared/session-visibility.js";
import { displayState } from "./shared/state-labels.js";

/**
 * What a head of the list says of the sessions under it that wait on the person (#s940): `{ count,
 * text, label }`, or null when none does, so a head shows nothing at 0. `rows` are the rows the head
 * groups as the list shows them (under the filter and the hides, folded or not, behind "Show more" or
 * a fork's chip or not). Since #s1018 a row counts when it waits on the person (`waitsOnPerson`) and
 * the person has not seen that wait (`seen`, the list's own test: `waitSeen`, or the session open).
 * `text` is the count's words, `label` the longer words for a pointer.
 */
export function needsYou(rows = [], seen = () => false) {
  let count = 0;
  for (const row of rows) if (row && waitsOnPerson(row) && !seen(row)) count++;
  if (!count) return null;
  return { count, text: `${count} needs you`, label: `${count} ${count === 1 ? "session needs" : "sessions need"} you` };
}

/** #s1018 (the owner, on #s1016: "first options 1 and 2 are needed"): what lights a head is a wait on the
 *  person, a permission, a question or a plan's approval, or a turn that ended with a question. A
 *  failure, a stall or an exit mid-work keeps its red on its own row and lights no head; the Blocked
 *  filter still lists it. */
const WAITS_ON_PERSON = new Set(["permission", "question", "plan-approval", "ended-question"]);
export function waitsOnPerson(row) {
  const s = displayState(row);
  return s.state === "wait" || WAITS_ON_PERSON.has(s.reason);
}

/** #s1018: when the row's wait began, in its monitor's epoch seconds: the later of its `stateSince`,
 *  the moment its verdict was published, and its last activity. The verdict alone misses a new
 *  wait the tracker never saw begin: a turn that ended on a question, answered elsewhere, and a
 *  next turn that ended on another reads the same verdict, unpublished again, and only its last
 *  write is new (the #s1018 review). */
export function waitBegan(row) {
  const since = Date.parse(row?.stateSince || "") / 1000;
  return Math.max(Number.isFinite(since) ? since : 0, Number(row?.activityTs) || 0);
}

/** #s1018: whether the person has seen the row's wait, so it lights no head (its row keeps its dot):
 *  the list's reader opened it since the wait began (`read`, the list's read mark for it, in the
 *  same seconds), or herdr reads its pane as seen (`herdrSeen`: the turn's end looked at in herdr;
 *  the owner: "it would be great if we could auto-clear the flag without me having to open the session.
 *  I think herdr already does this"). A new wait begins later than either, and lights it again. */
export function waitSeen(row, read = 0) {
  const at = Number(read) || 0;
  const inHerdr = row?.herdrSeen === true && displayState(row).state !== "wait";
  return inHerdr || (at > 0 && at >= waitBegan(row));
}

/** The rows an arranged section or sub-head draws (#s387's nodes, `{ row, children }`), its nested
 *  ones included; an entry the monitor has no row for (`row: null`) has none. */
export function arrangedRows(nodes = []) {
  const out = [];
  const walk = list => { for (const node of list || []) { if (node.row) out.push(node.row); walk(node.children); } };
  walk(nodes);
  return out;
}

/**
 * The grouped index over several machines (#s541): `groupSessions` for each machine's groups (the
 * merged source names a group's machine in `machine`), each project id led by its machine where the
 * group's own key does not already name it, so two machines' desktop agents or same-named groups are
 * two projects, folded and opened apart, and their families are formed apart; then the machines'
 * agents as one. Each agent's projects are in the server's calm order across the machines (#s615,
 * the owner: "the sessions are not sorted by the last active time"; they were every project of the first
 * machine, then the second's): the machines' lists, each already in its server's order, merged by
 * [`calmOrder`], so a project busy a minute ago on one machine comes before one idle for a week on
 * another, and each machine's own projects keep their order (Group by machine shows each one's
 * unchanged). The agents follow their first projects. Without a `machine` on any group it is `build`
 * itself, so one monitor's list is what it always was. `build` is the grouping a host's `group` hook
 * was handed (native mode's); `now` is the clock in seconds.
 */
export function groupAcrossMachines(groups = [], build = groupSessions, now = Date.now() / 1000) {
  if (!groups.some(group => group.machine)) return build(groups);
  const byMachine = new Map();
  for (const group of groups) {
    const machine = group.machine || "";
    if (!byMachine.has(machine)) byMachine.set(machine, []);
    byMachine.get(machine).push(group);
  }
  // The server dates a group by its newest row of ANY agent (a folder where Claude and Codex both
  // work is one group), and orders its list by that; `build` splits a group by agent, so each project
  // is dated here by its whole group, found through its rows (#s615 review).
  const groupLatest = new Map();
  for (const group of groups) {
    let latest = 0;
    for (const row of group.rows || []) latest = Math.max(latest, Number(row?.activityTs) || 0);
    for (const row of group.rows || []) if (row && typeof row === "object") groupLatest.set(row, latest);
  }
  const agents = new Map();
  for (const [machine, own] of byMachine) for (const agent of build(own)) {
    if (!agents.has(agent.id)) agents.set(agent.id, { agent, lists: [] });
    agents.get(agent.id).lists.push(agent.projects.map(project => {
      const id = machine && !String(project.id).startsWith(`${machine}/`) ? `${machine}/${project.id}` : project.id;
      let latest = 0;
      for (const row of project.sessions || project.rows || []) latest = Math.max(latest, groupLatest.get(row) ?? (Number(row?.activityTs) || 0));
      return machine ? { ...project, id, machine, latest } : { ...project, latest };
    }));
  }
  return byFirstProject([...agents.values()].map(({ agent, lists }) => ({ ...agent, projects: mergeInOrder(lists, now) })), now);
}

/** A project's newest activity, as the server dates a group: its group's newest row's `activityTs`
 *  (s), which `groupAcrossMachines` stamps as `latest`; else its own rows'. */
function projectLatest(project) {
  if (Number.isFinite(project.latest)) return project.latest;
  let latest = 0;
  for (const row of project.sessions || project.rows || []) latest = Math.max(latest, Number(row.activityTs) || 0);
  return latest;
}

/**
 * The server's order for two projects (claude-monitor/src/index.rs, the groups' sort; owner,
 * 2026-08-08: rows must not hop with an agent's bursty writes), negative when `a` comes first: those
 * active in the last ten minutes (`CALM_SECS`) first, tied and by name; the rest newest first; then
 * the name and the directory (the name in lower case), as the server compares them.
 */
function calmOrder(a, b, now = Date.now() / 1000) {
  const latestA = projectLatest(a), latestB = projectLatest(b);
  const activeA = now - latestA < CALM_SECS, activeB = now - latestB < CALM_SECS;
  if (activeA !== activeB) return activeA ? -1 : 1;
  if (!activeA && latestA !== latestB) return latestB - latestA;
  const text = (x, y) => (x < y ? -1 : x > y ? 1 : 0);
  return text(String(a.name || "").toLowerCase(), String(b.name || "").toLowerCase()) || text(String(a.path || ""), String(b.path || ""));
}

/** `lists`, each in its own order, merged into one by [`calmOrder`]: each list keeps its order, and a
 *  tie goes to the earlier list (the machines' order). */
function mergeInOrder(lists, now) {
  const at = lists.map(() => 0);
  const out = [];
  for (;;) {
    let pick = -1;
    for (let i = 0; i < lists.length; i++) {
      if (at[i] < lists[i].length && (pick < 0 || calmOrder(lists[i][at[i]], lists[pick][at[pick]], now) < 0)) pick = i;
    }
    if (pick < 0) return out;
    out.push(lists[pick][at[pick]++]);
  }
}

/** Agents ordered by their first projects (a stable sort, so a tie keeps the order they came in). */
function byFirstProject(agents, now) {
  return agents.sort((a, b) => (a.projects.length && b.projects.length ? calmOrder(a.projects[0], b.projects[0], now) : b.projects.length - a.projects.length));
}

/**
 * The name a row and a head show for a machine (#s561, the owner: "show the host the agent is running
 * on (limit to the first dot component maybe)"): a host name's first label (`studio-mac.tail…ts.net`
 * shows `studio-mac`). Only a label shaped like a host name is cut: one with no dot, an address
 * written in numbers, and a name a person wrote (`Ada's Mac v1.2`) are shown whole. `labels`, the
 * list's other machines' labels, keeps two machines apart: where another would read the same once
 * cut (`mac.tail1.ts.net` beside `mac.tail2.ts.net`), the whole label is shown.
 */
export function machineShortLabel(label, labels = []) {
  const text = String(label ?? "").trim();
  if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+\.?$/i.test(text) || /^[\d.]+\.?$/.test(text)) return text;
  const short = text.slice(0, text.indexOf("."));
  // Host names ignore case, so `Mac.tail1.ts.net` beside `mac.tail2.ts.net` keeps both whole too.
  const cut = short.toLowerCase();
  const clash = labels.some(other => { const name = String(other ?? "").trim(); return name && name !== text && (name.toLowerCase() === cut || machineShortLabel(name).toLowerCase() === cut); });
  return clash ? text : short;
}

const clockTime = iso => { const at = iso ? new Date(iso) : null; return at && !Number.isNaN(at.getTime()) ? at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : ""; };
/**
 * Which language the list's line on agents with no session speaks (#s1059): Chinese for a browser
 * whose first language is Chinese, else English. Only that line follows the browser; the rest of the
 * page is English.
 */
export function noteLanguage(languages = []) {
  return /^zh\b/i.test(String(languages[0] || "")) ? "zh" : "en";
}

const NO_SESSION_WORDS = Object.freeze({
  en: names => `No sessions found for ${names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : names[0]}`,
  zh: names => `未找到 ${names.join("、")} 的会话`
});

/**
 * The line the list ends with (#s1059), naming each agent this monitor read and found no session
 * for, from the index's `emptyAgents` (agent ids), in `lang`; "" when every agent it read has a
 * session. `nameOf` names an agent by its id. An agent with nothing listed has no head of its own,
 * which otherwise reads the same as an agent the monitor does not read.
 */
export function emptyAgentsLine(ids, lang = "en", nameOf = id => id) {
  const names = (Array.isArray(ids) ? ids : []).filter(id => typeof id === "string" && id).map(nameOf);
  return names.length ? (NO_SESSION_WORDS[lang] || NO_SESSION_WORDS.en)(names) : "";
}

/** How a machine of a merged source answers, in words, or "" while it answers (#s541, #s561): the
 *  list puts it beside the machine's head and on its greyed rows, and ⌘K on that machine's rows
 *  (#s603). `entry` is one of the merged source's `machines`. */
export function machineNote(entry) {
  if (entry?.state === "stale") return `not answering${entry.since ? ` since ${clockTime(entry.since)}` : ""}${entry.error ? ` (${entry.error})` : ""}`;
  if (entry?.state === "failed") return `no answer${entry.error ? ` (${entry.error})` : ""}`;
  if (entry?.state === "waiting") return "waiting for its first answer";
  return "";
}

/**
 * The list arranged machine first (#s561, Group by machine): one section per machine of a merged
 * source, each holding that machine's own agents and their projects (`agents` is the grouped tree,
 * filtered or not, from `groupAcrossMachines`, whose projects name their `machine`). The sections are
 * in the order the merged source lists its `machines` (the host's order), each machine listed once,
 * a machine with no rows in view kept with no agents (its head still says how it answers), and a
 * machine the rows name that the list of machines does not is put after them. Each machine's projects
 * keep the order `groupAcrossMachines` merged them in, which is that machine's own (#s615), and its
 * agents follow their first projects there.
 */
export function machineSections(agents = [], machines = [], now = Date.now() / 1000) {
  const order = [];
  const seen = new Set();
  const add = entry => { if (entry?.machine && !seen.has(entry.machine)) { seen.add(entry.machine); order.push(entry); } };
  for (const entry of machines) add(entry);
  for (const agent of agents) for (const project of agent.projects || []) if (project.machine) add({ machine: project.machine, label: project.machine, state: "live", since: null, error: null });
  return order.map(entry => ({
    machine: entry,
    agents: byFirstProject(agents
      .map(agent => ({ ...agent, projects: (agent.projects || []).filter(project => project.machine === entry.machine) }))
      .filter(agent => agent.projects.length), now)
  }));
}

/**
 * One head per project across machines (#s738, the owner on the iOS app: "selected group by agents and
 * projects, but we did not combine agents working on the same project"): the tree `visibleTree` drew
 * from `groupAcrossMachines`, each agent's projects of one folder on several machines folded into one,
 * for the list NOT grouped by machine. A project folds with another of its agent where both are
 * folders (`kind` project) at the same `path`, the line each machine's server writes with its own
 * home as `~`, so `~/code/x` on two Macs is one project; a desktop agent's sessions, which have no
 * folder, stay per machine. The folded project sits where its first part did (the parts are in the
 * calm order across the machines, so that is the busiest), its rows the parts' merged in the server's
 * row order, each part's own order kept. It names no one machine (`machine` empty) but `machines`, and
 * keeps its `parts`, whose keys a hide is sent under; it is hidden only where every part is. Every
 * folder takes one id, a star, a slash and `project:<path>`, on one machine or several (a star is in no
 * machine's key), so
 * a head the reader folded stays folded as the filter or a hide takes a machine's part away. Ids,
 * families and side sessions stay each machine's: a family never spans machines. Without a `machine`
 * it changes nothing.
 */
export function oneHeadPerProject(agents = [], now = Date.now() / 1000) {
  return agents.map(agent => {
    const projects = agent.projects || [];
    if (!projects.some(foldable)) return agent;
    const out = [], parts = new Map();
    for (const project of projects) {
      if (!foldable(project)) { out.push(project); continue; }
      const id = foldId(project);
      if (parts.has(id)) { parts.get(id).push(project); continue; }
      parts.set(id, [project]); out.push(id);
    }
    return { ...agent, projects: out.map(item => (typeof item === "string" ? foldedProject(parts.get(item), now) : item)) };
  });
}

/**
 * The rows of a project as families (`families`), each machine's alone (#s738): rows of several
 * machines under one folder's head never join one family, which the QoderWork rule, a family by
 * title, would otherwise do. In the order their first rows come; a title family's key names its
 * machine wherever its rows have one, so opening one machine's opens no other's and a family the
 * reader opened stays open as another machine's rows come and go. Rows of no machine (one
 * monitor's) are `families` as it is.
 */
export function machineFamilies(rows = []) {
  if (!rows.some(row => row.machine)) return families(rows);
  const first = new Map(rows.map((row, i) => [row, i]));
  return [...new Set(rows.map(row => row.machine || ""))]
    .flatMap(machine => families(rows.filter(row => (row.machine || "") === machine)).map(fam => (machine && fam.key.startsWith("t:") ? { ...fam, key: `t:${machine}/${fam.key.slice(2)}` } : fam)))
    .sort((a, b) => first.get(a.members[0]) - first.get(b.members[0]));
}

/** A machine's folder, which several machines may hold (`oneHeadPerProject`). */
const foldable = project => !!(project.machine && project.kind === "project" && project.path);
const foldId = project => `*/${project.kind}:${project.path}`;

/** The machines' parts of one folder as one project (`oneHeadPerProject`): one machine's is itself
 *  under the folder's id. */
function foldedProject(parts, now) {
  const first = parts[0];
  if (parts.length === 1) return { ...first, id: foldId(first) };
  const merge = field => (parts.some(part => Array.isArray(part[field])) ? mergeRows(parts.map(part => part[field] || []), now) : undefined);
  const out = {
    ...first,
    id: foldId(first),
    machine: "",
    machines: [...new Set(parts.map(part => part.machine))],
    parts,
    ignoreKey: "",
    hidden: parts.every(part => part.hidden),
    latest: Math.max(...parts.map(projectLatest))
  };
  const sessions = merge("sessions"), rows = merge("rows");
  if (sessions) out.sessions = sessions;
  if (rows) out.rows = rows;
  return out;
}

/** The server's order for two rows of a group (claude-monitor/src/index.rs, the rows' sort), negative
 *  when `a` comes first: those active in the last ten minutes first, by name; the rest newest first;
 *  then the name and the id. */
function rowOrder(a, b, now) {
  const ta = Number(a.activityTs) || 0, tb = Number(b.activityTs) || 0;
  const activeA = now - ta < CALM_SECS, activeB = now - tb < CALM_SECS;
  if (activeA !== activeB) return activeA ? -1 : 1;
  if (!activeA && ta !== tb) return tb - ta;
  const text = (x, y) => (x < y ? -1 : x > y ? 1 : 0);
  return text(String(a.name || "").toLowerCase(), String(b.name || "").toLowerCase()) || text(String(a.id || ""), String(b.id || ""));
}

/** The parts' rows as one list in `rowOrder`, each part's own order kept, a tie going to the earlier
 *  part. */
function mergeRows(lists, now) {
  const at = lists.map(() => 0);
  const out = [];
  for (;;) {
    let pick = -1;
    for (let i = 0; i < lists.length; i++) {
      if (at[i] < lists[i].length && (pick < 0 || rowOrder(lists[i][at[i]], lists[pick][at[pick]], now) < 0)) pick = i;
    }
    if (pick < 0) return out;
    out.push(lists[pick][at[pick]++]);
  }
}

/** How long a session counts as active for the order of the tree by project: the server's
 *  `ACTIVE_WINDOW` (claude-monitor/src/index.rs, which a test holds to this), not the filter's hour.
 *  The one list by activity has no such window (`flatFamilies`). */
export const CALM_SECS = 10 * 60;

/** The age a family's row prints: its newest member's, as the server wrote it (`activity`). One
 *  place for the row and for the order of the one list, so the list goes by what it shows. */
export function shownAge(fam) {
  const ts = row => Number(row.activityTs) || 0;
  const newest = fam.members.reduce((a, b) => (ts(b) > ts(a) ? b : a), fam.rep);
  return String(newest.activity || fam.rep.activity || "");
}

const DAY_MINUTES = 24 * 60;
/** A printed age (`human_age` in claude-monitor/src/index.rs, whose table of ages a test holds to
 *  this) as minutes, the same number for the same words: a greater one is older, `Infinity` a row
 *  with no time, and `null` words this does not know. */
export function ageMinutes(text) {
  const age = String(text || "").trim();
  if (age === "just now") return 0;
  if (age === "yesterday") return DAY_MINUTES;
  if (age === "—") return Infinity;
  const [, days, hours, minutes] = /^(?:(\d+)d|(?:(\d+)h)? ?(?:(\d+)m)?)$/.exec(age) || [];
  if (days) return Number(days) * DAY_MINUTES;
  return hours || minutes ? Number(hours || 0) * 60 + Number(minutes || 0) : null;
}

/** A printed age as it reads `minutes` later, in the same words: for the rows of a machine that has
 *  stopped answering, which would otherwise say "just now" for as long as it is gone (#s1497). Words
 *  this does not know, and a row with no time, stay as they are. */
export function olderAge(text, minutes) {
  const from = ageMinutes(text);
  if (from === null || from === Infinity || !(minutes >= 1)) return text;
  const age = from + Math.floor(minutes), days = Math.floor(age / DAY_MINUTES);
  if (days) return days === 1 ? "yesterday" : `${days}d`;
  const hours = Math.floor(age / 60);
  return hours ? `${hours}h${age % 60 ? ` ${age % 60}m` : ""}` : `${age}m`;
}

/** The same steps from a time, for a host whose rows print no age, or print it in other words. */
function minutesSince(ts, now) {
  if (!ts) return Infinity;
  const minutes = Math.max(0, Math.floor((now - ts) / 60));
  return minutes < DAY_MINUTES ? minutes : Math.floor(minutes / DAY_MINUTES) * DAY_MINUTES;
}

/**
 * The tree flattened into one list (the owner: "organize the sessions simply by active time (not
 * by projects or agents)"): every family the tree would show, each carrying its `agent` and
 * `project`, BY RECENCY (the owner, 2027-01-01, agent-monitor-app#s495: "build by recency first. Only
 * use name to break a tie (e.g. both are “just now” or one minute old, etc)"). It replaces, for this
 * list alone, his ruling of 2026-08-08, by which every session active in the last ten minutes was
 * tied and stood by name: a whole screen of busy sessions then read as sorted by name. The tree by
 * project keeps that calm order.
 *
 * The list goes by the age each row PRINTS (`shownAge`), newest first, and the name settles only
 * rows that print the same age, whatever it is. Not by `activityTs` against this page's clock: the
 * server writes the age as it scans, each machine of a merged list by its own clock, so an order of
 * our own would now and then put a row that says 2m above one that says 1m, and would part two that
 * read the same. So the list moves only when an age it shows does. A stable key settles the rest,
 * so two polls of the same data give the same list. Families are formed within a project, as the
 * tree forms them, so a family is the same one in both views. `tree` is `visibleTree`'s output.
 */
export function flatFamilies(tree = [], now = Date.now() / 1000) {
  const out = [];
  for (const agent of tree) for (const project of agent.projects) {
    for (const family of machineFamilies(project.rows || [])) out.push({ ...family, agent, project });
  }
  const age = new Map(out.map(family => [family, ageMinutes(shownAge(family)) ?? minutesSince(family.latest, now)]));
  const name = family => String(family.rep.name || family.rep.id || "").toLowerCase();
  const key = family => `${family.agent.id}\u0000${family.project.id}\u0000${family.key}`;
  return out.sort((a, b) => {
    if (age.get(a) !== age.get(b)) return age.get(a) < age.get(b) ? -1 : 1;
    return name(a).localeCompare(name(b)) || (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0);
  });
}

/**
 * Claude desktop side sessions nested under their starter (#s340): a family whose representative
 * names a starter (`sideOf`, the server's, read from the Claude desktop app's own records) that is
 * a row of another family in `fams`, in the same project, moves under that family, into its `sides`
 * in the order given. The merged group takes the place of its earliest member, so a side session
 * that is active or waits on the person lifts its starter with it rather than sinking to the
 * starter's place (the review of #s340: behind "Show N more" otherwise). A side session whose
 * starter is not among `fams` (the session filter or a hide left it out) or is in another project
 * stays a family of its own, so it is never lost or shown away from its project; a starter named in
 * a loop nests nothing; a side session of a side session nests under that one.
 */
export function nestSideSessions(fams = []) {
  const owner = new Map();
  for (const fam of fams) for (const row of fam.members) owner.set(row.id, fam);
  const starterOf = fam => {
    const starter = fam.rep.sideOf && owner.get(fam.rep.sideOf);
    if (!starter || starter === fam) return null;
    if (starter.project && fam.project && starter.project.id !== fam.project.id) return null;
    return starter;
  };
  // A family nests only where its starters lead to a family that names none; a loop nests nothing.
  const nests = fam => {
    const seen = new Set([fam]);
    for (let at = starterOf(fam); at; at = starterOf(at)) {
      if (seen.has(at)) return false;
      seen.add(at);
    }
    return Boolean(starterOf(fam));
  };
  const out = fams.map(fam => ({ ...fam, sides: [] }));
  const copy = new Map(fams.map((fam, i) => [fam, out[i]]));
  const nested = new Set();
  fams.forEach((fam, i) => {
    if (!nests(fam)) return;
    copy.get(starterOf(fam)).sides.push(out[i]);
    nested.add(out[i]);
  });
  const place = new Map(out.map((fam, i) => [fam, i]));
  const earliest = fam => Math.min(place.get(fam), ...fam.sides.map(earliest));
  return out.filter(fam => !nested.has(fam)).sort((a, b) => earliest(a) - earliest(b));
}

/** Whether a family, its forks or a side session under it holds the row `id` (#s340). */
export function familyHolds(fam, id) {
  return fam.members.some(row => row.id === id) || (fam.sides || []).some(side => familyHolds(side, id));
}

/** What the list says before its first rows (#s939: the count follows it while a scan runs). */
export const SCANNING_TEXT = "Scanning sessions…";

/** The placeholder's words for a reply of `api/scan` (#s939): the count while a scan runs and has
 *  listed its stores, the plain words otherwise. */
export function scanCountText(reply) {
  const done = Number(reply?.done), total = Number(reply?.total);
  if (reply?.scanning !== true || !Number.isFinite(done) || !Number.isFinite(total) || total <= 0) return SCANNING_TEXT;
  return `${SCANNING_TEXT} ${Math.max(0, Math.min(done, total))} of ${total}`;
}

/**
 * Ask how far the scan behind the first session list has got, about once a `every` ms, until
 * stopped (#s939). `ask` makes the request (the list's handle, `api/scan`) and `show` is handed the
 * placeholder's words, only when they change. A reply other than 200, or a request that fails, stops
 * it for good, and puts the plain words back if it had shown a count: a host that does not serve the
 * route shows the placeholder as it always was. `wait` and `cancel` are the timer (the list's own, so
 * its unmount clears it). Returns `{ stop }`, after which nothing more is shown.
 */
export function watchScan({ ask, show, every = 1000, wait = setTimeout, cancel = clearTimeout }) {
  let stopped = false, timer = 0, shown = SCANNING_TEXT;
  const say = text => { if (stopped || text === shown) return; shown = text; show(text); };
  const end = () => { say(SCANNING_TEXT); stopped = true; cancel(timer); };
  const poll = async () => {
    timer = 0;
    if (stopped) return;
    let reply;
    try {
      const response = await ask();
      if (stopped) return;
      if (!response || !response.ok) { end(); return; }
      reply = await response.json();
    } catch (_) { if (!stopped) end(); return; }
    if (stopped) return;
    say(scanCountText(reply));
    timer = wait(poll, every);
  };
  poll();
  return { stop: () => { stopped = true; cancel(timer); } };
}

/** The apps whose session list the list can follow (#s387), as `api/layout` names them. */
export const ARRANGE_SOURCES = ["claude-app", "codex-app", "herdr"];

/**
 * Another app's session list over this monitor's rows (#s387, design/layout-sync.md): each section
 * of `layout` (the server's `api/layout` answer), its entries resolved to rows by id. The list
 * shows the SAME sessions the app shows (#s387: not only the layout, the same sessions), so the
 * session filter and the hides drop no entry, and an entry the monitor has no
 * row for is kept with the app's title (`row: null`), so nothing the app lists goes missing. Each
 * session appears once: the first entry naming it wins, and a repeat is dropped, its children with
 * it (they were placed under the first). `rowsById` maps a row id to its row. Returns the sections
 * that hold anything — each `{ id, label, collapsed, nodes, groups: [{ id, label, collapsed, nodes }] }`,
 * a node being `{ id, row, title, children }` — and `placed`, the ids shown. A group the app draws
 * even when empty (`keep`: a Codex project folder) is kept empty.
 */
export function arrangeSessions(layout, rowsById = new Map(), rowsByPane = new Map()) {
  const placed = new Set();
  const node = entry => {
    const id = String(entry?.id || "");
    // A Herdr pane's row is the one the monitor itself links to that pane, when it links one: the
    // id the pane's hook reported at the agent's start goes stale when the session moves (#s294).
    const row = (entry?.pane && rowsByPane.get(entry.pane)) || (id && rowsById.get(id)) || null;
    if (!id || placed.has(id) || (row && placed.has(row.id))) return null;
    // A headless worker lives in its starter's Agents pane, never in the list (#s53).
    if (row?.startedBy) return null;
    placed.add(id); if (row) placed.add(row.id);
    const children = (entry.children || []).map(node).filter(Boolean);
    return { id: row ? row.id : id, row, title: entry.title || null, children };
  };
  const nodes = entries => (entries || []).map(node).filter(Boolean);
  const sections = [];
  for (const section of layout?.sections || []) {
    const top = nodes(section.entries);
    const groups = (section.groups || [])
      .map(group => ({ id: String(group.id), label: String(group.label || ""), collapsed: !!group.collapsed, keep: !!group.keep, nodes: nodes(group.entries) }))
      .filter(group => group.nodes.length || group.keep);
    if (top.length || groups.length) sections.push({ id: String(section.id), label: String(section.label || ""), collapsed: !!section.collapsed, nodes: top, groups });
  }
  return { sections, placed };
}

/** The index's rows by id, and by the session id a row's id ends with (#s387): the monitor names a
 *  Codex row by its rollout (`rollout-<time>-<uuid>`), while Herdr's hooks may report the bare
 *  session id. A row's own id always wins over another's alias. */
export function rowLookup(rows = new Map()) {
  const lookup = new Map(rows);
  for (const [id, row] of rows) {
    const tail = /-([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i.exec(id);
    if (tail && !lookup.has(tail[1])) lookup.set(tail[1], row);
  }
  return lookup;
}

/** The index's rows by the Herdr pane the monitor links each to (#s387): `<server>|<pane id>`, as
 *  a Herdr layout entry names its pane; the default server is `default`. */
export function paneLookup(rows = new Map()) {
  const panes = new Map();
  for (const row of rows.values()) {
    if (row.term === "herdr" && row.target) panes.set(`${row.herdrSession || "default"}|${row.target}`, row);
  }
  return panes;
}

/** The choices of an arranged section's own menu (#s387), as the Claude app's
 *  section menu offers them: "app" keeps what the app gave. */
export const SECTION_GROUPS = ["app", "none", "project", "date", "state"];
export const SECTION_SORTS = ["app", "updated", "created", "name"];
export const DEFAULT_SECTION_VIEW = Object.freeze({ group: "app", sort: "app", descending: true });

/** A remembered view, with anything unknown put back to the default. */
export function sectionView(saved) {
  return {
    group: SECTION_GROUPS.includes(saved?.group) ? saved.group : "app",
    sort: SECTION_SORTS.includes(saved?.sort) ? saved.sort : "app",
    descending: saved?.descending !== false,
  };
}

/** Whether a view leaves the section as the app arranged it. */
export const isDefaultView = view => { const v = sectionView(view); return v.group === "app" && v.sort === "app"; };

/** The date heads the Date grouping draws, newest first, by the reader's local day. */
export const DATE_GROUPS = ["Today", "Yesterday", "Previous 7 days", "Previous 30 days", "Older", "No date"];
export function dateGroup(ts, now = Date.now() / 1000) {
  if (!ts) return "No date";
  const day = new Date(now * 1000); day.setHours(0, 0, 0, 0);
  const start = day.getTime() / 1000;
  if (ts >= start) return "Today";
  if (ts >= start - 86400) return "Yesterday";
  if (ts >= start - 7 * 86400) return "Previous 7 days";
  if (ts >= start - 30 * 86400) return "Previous 30 days";
  return "Older";
}
const STATE_GROUPS = [["active", "Active"], ["blocked", "Blocked"], ["idle", "Idle"], ["", "Not in this monitor's list"]];

/**
 * An arranged section in the reader's own order and grouping (#s387): the app
 * decides which sessions the section holds and under which sub-heads; the reader decides, per
 * section, how they are sorted (as the app gave them, last updated, date created or name, either
 * way) and grouped (the app's sub-heads, none, project, date or state). A session's nested ones
 * stay under it. `facts` reads a node: `updated`, `created` (seconds), `name`, `project` (a label)
 * and `state` ("active" | "blocked" | "idle", "" for a session the monitor has no row for), and
 * `now` (seconds). Ties keep the app's order, so a sort is stable across refreshes.
 */
export function viewSection(section, view, facts) {
  const v = sectionView(view);
  const order = nodes => {
    if (v.sort === "app") return nodes;
    const key = v.sort === "name" ? node => String(facts.name(node) || "").toLowerCase() : v.sort === "created" ? node => facts.created(node) || 0 : node => facts.updated(node) || 0;
    const sign = v.descending ? -1 : 1;
    return nodes.map((node, at) => [node, at, key(node)])
      .sort(([, i, x], [, j, y]) => (x < y ? -sign : x > y ? sign : 0) || i - j)
      .map(([node]) => node);
  };
  if (v.group === "app") return { ...section, nodes: order(section.nodes), groups: section.groups.map(group => ({ ...group, nodes: order(group.nodes) })) };
  const all = [...section.nodes, ...section.groups.flatMap(group => group.nodes)];
  if (v.group === "none") return { ...section, nodes: order(all), groups: [] };
  const labelOf = v.group === "project" ? node => facts.project(node) || "No project"
    : v.group === "date" ? node => dateGroup(facts.updated(node), facts.now)
    : node => (STATE_GROUPS.find(([key]) => key === (facts.state(node) || "")) || STATE_GROUPS[3])[1];
  const buckets = new Map();
  for (const node of all) { const label = labelOf(node); if (!buckets.has(label)) buckets.set(label, []); buckets.get(label).push(node); }
  const rank = v.group === "date" ? label => DATE_GROUPS.indexOf(label) : v.group === "state" ? label => STATE_GROUPS.findIndex(([, l]) => l === label) : null;
  const labels = [...buckets.keys()].sort((a, b) => rank ? rank(a) - rank(b) : a.localeCompare(b));
  return { ...section, nodes: [], groups: labels.map(label => ({ id: `${v.group}:${label}`, label, collapsed: false, keep: false, nodes: order(buckets.get(label)) })) };
}

/** #s1414: the entries of the hide list that nothing in the list stands for, from the index's
 *  `hiddenUnlisted`: a hidden project whose sessions are filed under another folder now, a hidden
 *  session whose transcript is gone, a hidden project that holds only headless workers, which the list
 *  draws no row for (#s53). An entry a hidden group or row of the list does carry is left out, since
 *  that row has the Restore: a list may hold rows the server's answer did not (the native Codex
 *  threads). One whose group or row is not marked hidden offers Hide there, so its entry stays. */
export function unlistedHides(entries, groups = []) {
  if (!Array.isArray(entries) || !entries.length) return [];
  const carried = new Set(groups.flatMap(group => {
    const rows = (group.rows || []).filter(row => !row.startedBy);
    return (rows.length ? [group, ...rows] : []).filter(carrier => carrier.hidden).map(carrier => carrier.ignoreKey);
  }));
  return entries.filter(entry => typeof entry?.ignoreKey === "string" && entry.ignoreKey && !carried.has(entry.ignoreKey));
}

/** What Include hidden opens, and counts: the hidden rows of the list, a headless worker being none, and
 *  the hides no row stands for (`unlistedHides`). Counted here, as the rows here may not be the server's. */
export function hiddenTotal(rows, unlisted) {
  let count = unlisted.length;
  for (const row of rows) if (row.hidden && !row.startedBy) count++;
  return count;
}
